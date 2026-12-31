//! O que a janela das Páginas faz, igual nos dois sistemas. A página aberta é um `Editor`
//! (texto) ou um `Quadro` com o seu `Gesto` (desenho), pintada por `desenho.rs`/
//! `quadro_desenho.rs` e gravada por `armazem.rs`. `Doc` é o conteúdo; `Estado` é o mouse e o
//! teclado em volta dele. Quem tem a janela (`janela.rs`, `janela_linux.rs`) entrega os eventos
//! e cumpre `sujo`, `pisca` e `gravar_em`.

use super::armazem;
use super::blocos_ui as bu;
use super::campo::Campo;
use super::cores::Pal;
use super::blocos::{TipoBloco, MENU};
use super::menu_blocos::{self, Acoes, Arrastando};
use super::desenho::*;
use super::modelo::{Editor, Mov, Pagina, Pos, Tipo};
use super::quadro::{caixa, e_extensao_de_imagem, nome_de_imagem_ok, para_texto, Figura, Forma, Quadro, MARCA, TEXTO_COLADO};
use super::quadro_desenho::{self, AcaoQuadro, Edicao, Ferramenta, VistaQuadro};
use super::quadro_gesto::{Cursor as CursorQuadro, Efeito, Gesto, Mods};
use crate::conexoes::modelo::novo_id;
use crate::render::{Rect, Renderer};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Teclas pelos códigos do Windows (o Linux traduz para eles).
const VOLTAR: u16 = 0x08;
const TAB: u16 = 0x09;
const ENTER: u16 = 0x0D;
const ESC: u16 = 0x1B;
const FIM: u16 = 0x23;
const INICIO: u16 = 0x24;
const ESQUERDA: u16 = 0x25;
const CIMA: u16 = 0x26;
const DIREITA: u16 = 0x27;
const BAIXO: u16 = 0x28;
const DELETE: u16 = 0x2E;

/// Grava este tanto depois da última edição.
const GRAVAR_MS: u32 = 800;
/// Depois de uma falha: tenta de novo sem encher o log.
const REPETIR_MS: u32 = 5000;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Comando {
    Mover(Mov, bool),
    /// Seta para cima/baixo, por linha visual.
    Vertical { desce: bool, shift: bool },
    Inicio(bool),
    Fim(bool),
    Enter,
    ApagarAtras,
    ApagarFrente,
    SelecionarTudo,
    Copiar,
    Recortar,
    Colar,
    Desfazer,
    Refazer,
    /// Tab (recua o bloco) e Shift+Tab (desrecua): `true` é o Shift.
    Recuar(bool),
}

/// WM_KEYDOWN → o que fazer. AltGr chega como Ctrl+Alt e é de quem digita: atalho
/// só com Ctrl sem Alt.
fn tecla(vk: u16, ctrl: bool, alt: bool, shift: bool) -> Option<Comando> {
    let atalho = ctrl && !alt;
    Some(match vk {
        ESQUERDA => Comando::Mover(if atalho { Mov::PalavraEsq } else { Mov::Esq }, shift),
        DIREITA => Comando::Mover(if atalho { Mov::PalavraDir } else { Mov::Dir }, shift),
        CIMA => Comando::Vertical { desce: false, shift },
        BAIXO => Comando::Vertical { desce: true, shift },
        INICIO => Comando::Inicio(shift),
        FIM => Comando::Fim(shift),
        ENTER if !ctrl => Comando::Enter,
        VOLTAR => Comando::ApagarAtras,
        DELETE => Comando::ApagarFrente,
        TAB if !ctrl && !alt => Comando::Recuar(shift),
        0x41 if atalho => Comando::SelecionarTudo, // A
        0x43 if atalho => Comando::Copiar,         // C
        0x58 if atalho => Comando::Recortar,       // X
        0x56 if atalho => Comando::Colar,          // V
        0x5A if atalho && shift => Comando::Refazer, // Shift+Z
        0x5A if atalho => Comando::Desfazer,       // Z
        0x59 if atalho => Comando::Refazer,        // Y
        _ => return None,
    })
}

/// O conteúdo da página aberta. O desenho nunca passa pelo `Editor`.
pub enum Aberta {
    Texto(Editor),
    Desenho { quadro: Quadro, vista: VistaQuadro, gesto: Gesto, titulo: Campo },
}

fn conteudo(dir: &Path, p: &Pagina) -> Aberta {
    match p.tipo {
        Tipo::Texto => Aberta::Texto(Editor::novo(p.clone())),
        Tipo::Desenho => Aberta::Desenho {
            quadro: Quadro::novo(p.formas.clone()),
            vista: {
                let mut vista = VistaQuadro::default();
                vista.pasta = armazem::pasta_imagens(dir, &p.id);
                vista
            },
            gesto: Gesto::default(),
            titulo: Campo::novo(p.titulo.clone(), false),
        },
    }
}

/// Um Texto solto sem nada escrito não existe: não vai para o arquivo.
fn gravaveis(quadro: &Quadro) -> Vec<Forma> {
    quadro.formas.iter().filter(|f| !(f.figura == Figura::Texto && f.texto.trim().is_empty())).cloned().collect()
}

pub struct Doc {
    dir: PathBuf,
    pub r: Renderer,
    /// A barra lateral; a página aberta vive em `aberta`.
    pub paginas: Vec<Pagina>,
    pub aberta: Aberta,
    pub v: Vista,
    /// O título do desenho está sendo editado: o teclado é dele.
    no_titulo: bool,
    /// A aberta ainda não tem arquivo (só ela pode: saindo vazia, some).
    nova: bool,
    suja: bool,
    /// A última gravação falhou (o log sai uma vez só).
    falhou: bool,
    /// Metade alta de um par UTF-16 esperando a baixa.
    alta: Option<u16>,
    /// `mostrar` abriu outra página: a janela limpa o que era da anterior (hover, áreas).
    trocou: bool,
    /// O último erro, para a janela mostrar.
    #[cfg_attr(windows, allow(dead_code))] // lá só vai para o log
    pub aviso: Option<String>,
}

fn pagina_nova() -> Pagina {
    Pagina { id: novo_id(), ..Default::default() }
}

/// O segundo clique em "Excluir de vez" só vale no mesmo item e em até 3 s do primeiro.
fn confirmado(pedido: Option<(usize, Instant)>, k: usize, agora: Instant) -> bool {
    pedido.is_some_and(|(i, t)| i == k && agora.duration_since(t) <= Duration::from_secs(3))
}

/// Aplica o destino que o desenho calculou.
fn ir(ed: &mut Editor, v: &mut Vista, (p, depois): (Pos, bool), selecionando: bool) {
    ed.ir_para(p, selecionando);
    v.fim_de_linha = depois;
}

impl Doc {
    pub fn novo(dir: PathBuf, r: Renderer) -> Doc {
        let mut paginas = armazem::listar(&dir);
        let nova = paginas.is_empty();
        if nova {
            paginas.push(pagina_nova());
        }
        let aberta = conteudo(&dir, &paginas[0]);
        Doc { dir, r, paginas, aberta, v: Vista::default(), no_titulo: false, nova, suja: false, falhou: false, alta: None, trocou: false, aviso: None }
    }

    fn falha(&mut self, m: String) {
        crate::log(&format!("paginas: {m}"));
        self.aviso = Some(m);
    }

    /// A tela do desenho: a janela menos a barra lateral.
    fn area(&self) -> Rect {
        let lado = LATERAL * self.r.scale;
        Rect::new(lado, 0.0, self.r.width as f32 - lado, self.r.height as f32)
    }

    /// O teclado escreve em alguma coisa: no texto, no título do desenho ou numa forma.
    pub fn tem_cursor(&self) -> bool {
        match &self.aberta {
            Aberta::Texto(_) => true,
            Aberta::Desenho { vista, .. } => self.no_titulo || vista.edicao.is_some(),
        }
    }

    pub fn edicao(&self) -> Option<&Edicao> {
        match &self.aberta {
            Aberta::Texto(_) => None,
            Aberta::Desenho { vista, .. } => vista.edicao.as_ref(),
        }
    }

    /// Começa a escrever dentro da forma `id`. Até `terminar_edicao` é um passo de desfazer só.
    fn editar(&mut self, id: u64) {
        self.terminar_edicao();
        let Aberta::Desenho { quadro, vista, gesto, .. } = &mut self.aberta else { return };
        // imagem não tem texto dentro
        let Some(f) = quadro.formas.iter().find(|f| f.id == id && f.figura != Figura::Imagem) else { return };
        let mut campo = Campo::novo(f.texto.clone(), true);
        campo.ir_para(usize::MAX, false);
        // forma recém-criada: o passo já está aberto e inclui a criação
        quadro.comecar();
        quadro.sel = vec![id];
        gesto.soltar_espaco();
        vista.edicao = Some(Edicao { id, campo, depois: false, x_desejado: None, aceso: true });
        (self.no_titulo, self.alta) = (false, None);
    }

    /// Fim da digitação: o Texto vazio some e o passo se fecha. `true` se havia edição.
    fn terminar_edicao(&mut self) -> bool {
        let Aberta::Desenho { quadro, vista, .. } = &mut self.aberta else { return false };
        let Some(e) = vista.edicao.take() else { return false };
        if quadro.formas.iter().any(|f| f.id == e.id && f.figura == Figura::Texto && f.texto.trim().is_empty()) {
            // por `apagar_sel`, que também solta as setas presas
            let mut sel = std::mem::replace(&mut quadro.sel, vec![e.id]);
            quadro.apagar_sel();
            sel.retain(|&x| x != e.id);
            quadro.sel = sel;
        }
        quadro.terminar();
        // escrever num membro de um grupo não deixa só ele selecionado
        quadro.completar_grupos();
        true
    }

    /// Leva o texto digitado para a forma. A caixa do Texto solto acompanha, presa pelo
    /// meio do topo, e as setas se religam.
    fn escreveu(&mut self) {
        let Aberta::Desenho { quadro, vista, .. } = &mut self.aberta else { return };
        let Some(e) = &vista.edicao else { return };
        let Some(f) = quadro.formas.iter_mut().find(|f| f.id == e.id) else { return };
        if f.texto == e.campo.texto() {
            return;
        }
        f.texto = e.campo.texto().into();
        if f.figura == Figura::Texto {
            let (w, h) = quadro_desenho::medir_texto(&mut self.r, e.campo.texto());
            // folga para o arredondamento do zoom não quebrar a última letra
            quadro.medir_texto_forma(e.id, w + 4.0, h);
        }
    }

    /// O (x, y) cai na forma em edição ou no texto dela.
    fn na_edicao(&mut self, x: f32, y: f32) -> bool {
        let (area, s) = (self.area(), self.r.scale);
        let Aberta::Desenho { quadro, vista, .. } = &self.aberta else { return false };
        let Some(e) = &vista.edicao else { return false };
        let Some(f) = quadro.formas.iter().find(|f| f.id == e.id) else { return false };
        // o mouse no referencial da forma (sem o giro)
        let lugar = quadro_desenho::lugar_texto(area, s, vista.camera, f);
        let (x, y) = lugar.ao_local((x, y));
        let (a, b) = caixa(f);
        let (a, b) = (quadro_desenho::para_tela(vista.camera, area, s, a), quadro_desenho::para_tela(vista.camera, area, s, b));
        if Rect::new(a.0, a.1, b.0 - a.0, b.1 - a.1).inflate(8.0 * s).contains(x, y) {
            return true;
        }
        // linhas que passam da forma
        let Some(t) = lugar.layout(&mut self.r, e.campo.texto()) else { return false };
        let o = lugar.origem(&t);
        Rect::new(o.0, o.1, lugar.largura, t.altura()).contains(x, y)
    }

    /// Cursor da forma no ponto (x, y) da janela.
    fn apontar_na_forma(&mut self, x: f32, y: f32, selecionando: bool) {
        let area = self.area();
        let Aberta::Desenho { quadro, vista, .. } = &mut self.aberta else { return };
        let camera = vista.camera;
        let Some(e) = &mut vista.edicao else { return };
        let Some((_, t, o)) = quadro_desenho::cursor_na_forma(&mut self.r, area, camera, quadro, e) else { return };
        let Some(f) = quadro.formas.iter().find(|f| f.id == e.id) else { return };
        let (x, y) = quadro_desenho::lugar_texto(area, self.r.scale, camera, f).ao_local((x, y));
        let (i, depois) = t.indice_em(x - o.0, y - o.1);
        e.campo.ir_para(i, selecionando);
        (e.depois, e.x_desejado) = (depois, None);
    }

    /// Onde está o cursor da forma em edição, na tela.
    fn cursor_na_forma(&mut self) -> Option<Rect> {
        let area = self.area();
        let Aberta::Desenho { quadro, vista, .. } = &self.aberta else { return None };
        let c = quadro_desenho::cursor_na_forma(&mut self.r, area, vista.camera, quadro, vista.edicao.as_ref()?)?.0;
        let f = quadro.formas.iter().find(|f| Some(f.id) == vista.edicao.as_ref().map(|e| e.id))?;
        // o cursor está no referencial do texto: o caret do sistema vai para onde ele aparece
        let (x, y) = quadro_desenho::lugar_texto(area, self.r.scale, vista.camera, f).na_tela((c.x, c.y));
        Some(Rect::new(x, y, c.w, c.h))
    }

    /// Teclas dentro de uma forma. `true` se o texto mudou.
    fn executar_na_forma(&mut self, c: Comando) -> bool {
        let area = self.area();
        let Aberta::Desenho { quadro, vista, .. } = &mut self.aberta else { return false };
        let camera = vista.camera;
        let Some(e) = &mut vista.edicao else { return false };
        let antes = e.campo.texto().to_string();
        let mut coluna = None;
        let mut depois = false;
        match c {
            Comando::Mover(m, shift) => e.campo.mover(m, shift),
            Comando::Vertical { desce: _, shift } | Comando::Inicio(shift) | Comando::Fim(shift) => {
                let Some((_, t, o)) = quadro_desenho::cursor_na_forma(&mut self.r, area, camera, quadro, e) else { return false };
                let atual = t.cursor(e.campo.cursor(), e.depois);
                let meio = atual.y + atual.h / 2.0;
                let (i, d) = match c {
                    Comando::Inicio(_) => t.indice_em(-1.0, meio),
                    Comando::Fim(_) => t.indice_em(1.0e6, meio),
                    _ => {
                        let desce = matches!(c, Comando::Vertical { desce: true, .. });
                        // a coluna é contada na tela, com o mesmo canto para todas as linhas
                        let x = *coluna.insert(e.x_desejado.unwrap_or(o.0 + atual.x)) - o.0;
                        let y = if desce { atual.y + atual.h + 1.0 } else { atual.y - 1.0 };
                        if y < 0.0 {
                            (0, false)
                        } else if y >= t.altura() {
                            (usize::MAX, false)
                        } else {
                            t.indice_em(x, y)
                        }
                    }
                };
                e.campo.ir_para(i, shift);
                depois = d;
            }
            Comando::SelecionarTudo => e.campo.selecionar_tudo(),
            Comando::Enter => e.campo.enter(),
            Comando::ApagarAtras => e.campo.apagar_atras(),
            Comando::ApagarFrente => e.campo.apagar_frente(),
            Comando::Desfazer => {
                e.campo.desfazer();
            }
            Comando::Refazer => {
                e.campo.refazer();
            }
            Comando::Copiar | Comando::Recortar | Comando::Colar | Comando::Recuar(_) => return false,
        }
        (e.depois, e.x_desejado) = (depois, coluna);
        let mudou = antes != e.campo.texto();
        if mudou {
            self.escreveu();
        }
        mudou
    }

    /// Copia o arquivo para a pasta da página e põe a imagem no meio da tela (um passo de desfazer).
    // shortcut: apagar a forma deixa a cópia na pasta (o desfazer precisa dela)
    pub fn inserir_imagem(&mut self, origem: &Path) -> Result<(), String> {
        self.terminar_edicao();
        let (area, s) = (self.area(), self.r.scale);
        let ext = origem.extension().and_then(|e| e.to_str()).filter(|e| e_extensao_de_imagem(e));
        // shortcut: o Linux não abre GIF (seria mais uma dependência); ligar "gif" no `image` se fizer falta
        let ext = ext.filter(|e| cfg!(windows) || !e.eq_ignore_ascii_case("gif"));
        let ext = ext.ok_or(crate::platform::por_sistema("Use um arquivo png, jpg, bmp ou gif.", "Use um arquivo png, jpg ou bmp."))?.to_ascii_lowercase();
        let Aberta::Desenho { quadro, vista, gesto, .. } = &mut self.aberta else { return Ok(()) };
        let nome = format!("{}.{ext}", novo_id());
        let destino = vista.pasta.join(&nome);
        let chave = quadro_desenho::chave_imagem(&destino);
        let (w, h) = self.r.add_arquivo(&chave, origem).ok_or("Não consegui abrir a imagem: arquivo corrompido, ou maior que 20 MB ou 40 megapixels.")?;
        if let Err(e) = std::fs::create_dir_all(&vista.pasta).and_then(|()| std::fs::copy(origem, &destino)) {
            self.r.remove_image(&chave);
            return Err(format!("Não consegui copiar a imagem ({e})."));
        }
        gesto.cancelar(quadro, vista);
        // no tamanho original, sem passar de 60% do que está à vista
        let zoom = vista.camera.zoom;
        let (w, h) = (w as f32, h as f32);
        let k = (0.6 * area.w / s / zoom / w).min(0.6 * area.h / s / zoom / h).min(1.0);
        let meio = quadro_desenho::para_mundo(vista.camera, area, s, (area.x + area.w / 2.0, area.y + area.h / 2.0));
        let (dx, dy) = (w * k / 2.0, h * k / 2.0);
        let pontos = vec![(meio.0 - dx, meio.1 - dy), (meio.0 + dx, meio.1 + dy)];
        quadro.comecar();
        let id = quadro.criar(&Forma { figura: Figura::Imagem, arquivo: nome, pontos, ..Default::default() });
        quadro.terminar();
        quadro.sel = vec![id];
        vista.ferramenta = Ferramenta::Selecionar;
        self.suja = true;
        Ok(())
    }

    /// O que vai para o PNG: a seleção ou, sem seleção, tudo.
    pub fn a_exportar(&self) -> Vec<Forma> {
        let Aberta::Desenho { quadro, .. } = &self.aberta else { return Vec::new() };
        let mut formas = gravaveis(quadro);
        if formas.iter().any(|f| quadro.sel.contains(&f.id)) {
            formas.retain(|f| quadro.sel.contains(&f.id));
        }
        formas
    }

    pub fn exportar(&self, destino: &Path) -> Result<(), String> {
        let pasta = armazem::pasta_imagens(&self.dir, &self.paginas[self.v.atual].id);
        quadro_desenho::exportar(self.a_exportar(), pasta, destino)
    }

    /// A aberta como vai para o arquivo.
    pub fn pagina_aberta(&self) -> Pagina {
        match &self.aberta {
            // o `pai` é o da lista: o desfazer guarda a página inteira e traria um antigo
            Aberta::Texto(ed) => Pagina { pai: self.paginas[self.v.atual].pai.clone(), ..ed.pagina.clone() },
            Aberta::Desenho { quadro, titulo, .. } => Pagina {
                id: self.paginas[self.v.atual].id.clone(),
                titulo: titulo.texto().into(),
                blocos: Vec::new(),
                tipo: Tipo::Desenho,
                formas: gravaveis(quadro),
                pai: self.paginas[self.v.atual].pai.clone(),
            },
        }
    }

    fn vazia(&self) -> bool {
        match &self.aberta {
            // um link de subpágina é conteúdo, mesmo sem texto
            Aberta::Texto(ed) => (0..ed.linhas()).all(|l| ed.texto(l).is_empty() && ed.tipo(l) != TipoBloco::Pagina),
            Aberta::Desenho { quadro, titulo, .. } => titulo.texto().is_empty() && gravaveis(quadro).is_empty(),
        }
    }

    /// Grava a aberta se estiver suja. `false`: não deu, e ela continua suja.
    fn salvar(&mut self) -> bool {
        // um gesto interrompido pode mudar formas sem ter avisado com `Editou`
        match &self.aberta {
            Aberta::Texto(_) => {}
            Aberta::Desenho { quadro, .. } => self.suja |= gravaveis(quadro) != self.paginas[self.v.atual].formas,
        }
        // página nova só vira arquivo quando tiver conteúdo
        if !self.suja || (self.nova && self.vazia()) {
            self.suja = false;
            return true;
        }
        self.paginas[self.v.atual] = self.pagina_aberta();
        if let Err(e) = armazem::salvar(&self.dir, &self.paginas[self.v.atual]) {
            if !self.falhou {
                self.falha(format!("não consegui gravar ({e}); vou tentar de novo"));
            }
            self.falhou = true;
            return false;
        }
        if self.nova {
            let ids: Vec<String> = self.paginas.iter().map(|p| p.id.clone()).collect();
            // sem o índice a página ainda abre (vai para o fim da lista): não segura a gravação
            if let Err(e) = armazem::salvar_indice(&self.dir, &ids) {
                crate::log(&format!("paginas: não consegui gravar o índice ({e})"));
            }
        }
        (self.nova, self.suja, self.falhou) = (false, false, false);
        true
    }

    fn mostrar(&mut self, i: usize) {
        self.aberta = conteudo(&self.dir, &self.paginas[i]);
        // as imagens da anterior saem da memória (e as que falharam são tentadas de novo)
        self.r.remove_prefix("pagimg:");
        self.v.atual = i;
        self.trocou = true;
        // a aberta nunca fica escondida dentro de uma página recolhida da barra
        for a in bu::ancestrais(&self.paginas, &self.paginas[i].id) {
            self.v.recolhidas.remove(&a);
        }
        self.v.menu = None;
        self.v.ui.acoes = None;
        self.v.rolagem = 0.0;
        self.v.fim_de_linha = false;
        self.v.x_desejado = None;
        self.no_titulo = false;
        self.alta = None;
    }

    // shortcut: sem gravar não troca de página (e o desfazer não sobrevive à troca)
    fn abrir_pagina(&mut self, mut i: usize) {
        self.terminar_edicao();
        if i == self.v.atual || i >= self.paginas.len() || !self.salvar() {
            return;
        }
        if self.nova {
            // saiu vazia: nunca teve arquivo, sai da lista
            self.paginas.remove(self.v.atual);
            i -= usize::from(i > self.v.atual);
            self.nova = false;
        }
        self.mostrar(i);
    }

    /// Grava a ordem da lista no `indice.json`.
    fn salvar_ordem(&self) {
        let ids: Vec<String> = self.paginas.iter().map(|p| p.id.clone()).collect();
        if let Err(e) = armazem::salvar_indice(&self.dir, &ids) {
            crate::log(&format!("paginas: não consegui gravar o índice ({e})"));
        }
    }

    /// Abre a página `i` e grava a que estiver aberta; devolve o índice dela. `None` se não deu:
    /// quem exclui ou duplica não pode seguir com o disco desatualizado.
    fn ir_para_pagina(&mut self, i: usize) -> Option<usize> {
        let id = self.paginas.get(i)?.id.clone();
        self.abrir_pagina(i);
        // `abrir_pagina` não grava quando `i` já é a aberta
        let ok = self.paginas[self.v.atual].id == id && self.salvar();
        if !ok {
            self.falha("a página não foi gravada; nada mais mudou".into());
        }
        ok.then_some(self.v.atual)
    }

    /// Duplica a página `i`: a cópia fica logo abaixo e é a que abre.
    fn duplicar(&mut self, i: usize) {
        let Some(i) = self.ir_para_pagina(i) else { return };
        // ainda sem arquivo (vazia): não há o que copiar
        if self.nova {
            return;
        }
        let orig = self.pagina_aberta();
        let titulo = if orig.titulo.is_empty() { String::new() } else { format!("{} (cópia)", orig.titulo) };
        match armazem::duplicar(&self.dir, &orig, titulo) {
            Ok(copia) => {
                self.paginas.insert(i + 1, copia);
                self.salvar_ordem();
                self.mostrar(i + 1);
            }
            Err(e) => self.falha(format!("não consegui duplicar ({e})")),
        }
    }

    /// Manda a página `i` e as subpáginas dela para a lixeira; abre a vizinha (ou uma vazia, se
    /// era a última). Apagar só o bloco `Página` não passa por aqui: a subpágina continua.
    fn excluir(&mut self, i: usize) {
        let Some(i) = self.ir_para_pagina(i) else { return };
        let id = self.paginas[i].id.clone();
        let filhas = bu::descendentes(&self.paginas, &id);
        if !self.nova {
            if let Err(e) = armazem::apagar(&self.dir, &id) {
                self.falha(format!("não consegui mandar para a lixeira ({e})"));
                return;
            }
        }
        // a que não foi para a lixeira continua na lista (e no disco)
        let mut fora: Vec<String> = vec![id];
        for f in filhas {
            match armazem::apagar(&self.dir, &f) {
                Ok(()) => fora.push(f),
                Err(e) => self.falha(format!("não consegui mandar a subpágina para a lixeira ({e})")),
            }
        }
        let vizinha = self.paginas[..i].iter().filter(|p| !fora.contains(&p.id)).count();
        self.paginas.retain(|p| !fora.contains(&p.id));
        // a apagada não pode ser regravada pelo timer
        (self.nova, self.suja, self.falhou) = (false, false, false);
        if self.paginas.is_empty() {
            self.paginas.push(pagina_nova());
            self.nova = true;
        }
        self.mostrar(vizinha.min(self.paginas.len() - 1));
    }

    /// Tira da lixeira, com as subpáginas que foram junto, e abre a página (no fim da lista).
    fn restaurar(&mut self, id: &str) {
        match armazem::restaurar_com_filhas(&self.dir, id) {
            Ok(novo) => {
                // a restaurada e as filhas entram no fim da lista, na ordem do índice
                let ja: Vec<String> = self.paginas.iter().map(|p| p.id.clone()).collect();
                let todas = armazem::listar(&self.dir);
                self.paginas.extend(todas.into_iter().filter(|p| !ja.contains(&p.id)));
                if let Some(i) = self.paginas.iter().position(|p| p.id == novo) {
                    self.abrir_pagina(i);
                }
            }
            Err(e) => self.falha(format!("não consegui restaurar ({e})")),
        }
    }

    /// Escolha de um tipo no menu de blocos (o `/` agora, o "+" da tarefa C depois): aplica o
    /// tipo e, sendo `Página`, cria a subpágina. `true` se o texto mudou.
    fn aplicar_bloco(&mut self, linha: usize, barra: usize, tipo: TipoBloco) -> bool {
        let Aberta::Texto(ed) = &mut self.aberta else { return false };
        ed.aplicar_menu(linha, barra, tipo);
        if tipo == TipoBloco::Pagina {
            self.criar_subpagina(linha);
        }
        true
    }

    /// Bloco `Página` recém-criado na `linha`: cria a subpágina (com `pai` = a aberta), grava as duas
    /// e abre a subpágina. `false` se não deu (o bloco fica sem destino).
    // shortcut: duplicar o bloco repete o id (as duas linhas abrem a mesma subpágina) e restaurar com
    // outro id (`livre`) não corrige `pai` nem o link; mexer só se alguém reclamar
    fn criar_subpagina(&mut self, linha: usize) -> bool {
        self.terminar_edicao();
        let Aberta::Texto(ed) = &mut self.aberta else { return false };
        if ed.tipo(linha) != TipoBloco::Pagina || !ed.dado(linha).is_empty() {
            return false;
        }
        let sub = Pagina { pai: Some(self.paginas[self.v.atual].id.clone()), ..pagina_nova() };
        // a subpágina existe em disco desde já: sair dela vazia não apaga o destino do link
        if let Err(e) = armazem::salvar(&self.dir, &sub) {
            self.falha(format!("não consegui criar a subpágina ({e})"));
            return false;
        }
        ed.definir_dado(linha, &sub.id);
        self.suja = true;
        if !self.salvar() {
            return false;
        }
        self.abrir_filha(sub);
        true
    }

    /// Põe na lista a subpágina já gravada, a abre e a deixa à vista na barra.
    fn abrir_filha(&mut self, sub: Pagina) {
        self.paginas.push(sub);
        self.salvar_ordem();
        self.abrir_pagina(self.paginas.len() - 1);
        // na barra ela aparece sob o pai, não no fim
        let linhas = bu::arvore(&self.paginas, &self.v.recolhidas);
        if let Some(k) = linhas.iter().position(|l| l.0 == self.v.atual) {
            self.v.rolagem_lista = rolagem_lista_ate(&self.r, self.v.rolagem_lista, k, linhas.len());
        }
    }

    /// "Adicionar subpágina" no menu da página `i`: cria a filha, com o link no fim da mãe, e a abre.
    fn adicionar_subpagina(&mut self, i: usize) {
        let Some(i) = self.ir_para_pagina(i) else { return };
        if !self.ter_arquivo(i) {
            return;
        }
        let mae = self.paginas[i].id.clone();
        let sub = Pagina { pai: Some(mae.clone()), ..pagina_nova() };
        if let Err(e) = armazem::salvar(&self.dir, &sub) {
            self.falha(format!("não consegui criar a subpágina ({e})"));
            return;
        }
        self.mudar_links(&mae, |ed| ed.ligar_pagina(&sub.id));
        self.abrir_filha(sub);
    }

    /// A página vazia recém-criada só existe na memória: com uma filha (ou um pai) ela precisa do arquivo.
    fn ter_arquivo(&mut self, i: usize) -> bool {
        if !self.nova || i != self.v.atual {
            return true;
        }
        if let Err(e) = armazem::salvar(&self.dir, &self.paginas[i]) {
            self.falha(format!("não consegui gravar ({e})"));
            return false;
        }
        self.nova = false;
        self.salvar_ordem();
        true
    }

    /// Muda os blocos da página de texto `id` e a grava, aberta ou não. Num desenho não há links.
    fn mudar_links(&mut self, id: &str, f: impl FnOnce(&mut Editor) -> bool) {
        let Some(i) = self.paginas.iter().position(|p| p.id == id && p.tipo == Tipo::Texto) else { return };
        if i == self.v.atual {
            let Aberta::Texto(ed) = &mut self.aberta else { return };
            if f(ed) {
                (self.v.menu, self.v.ui.acoes) = (None, None);
                self.editado();
                // falhando, continua suja e o timer tenta de novo
                self.salvar();
            }
            return;
        }
        let mut ed = Editor::novo(self.paginas[i].clone());
        if f(&mut ed) {
            match armazem::salvar(&self.dir, &ed.pagina) {
                Ok(()) => self.paginas[i] = ed.pagina,
                Err(e) => self.falha(format!("não consegui gravar o link da subpágina ({e})")),
            }
        }
    }

    /// Soltar a página `i` em `alvo` muda alguma coisa e não a põe dentro dela mesma ou de uma filha.
    fn pode_mover(&self, i: usize, alvo: Soltar) -> bool {
        let Some(p) = self.paginas.get(i) else { return false };
        match alvo {
            Soltar::Raiz => p.pai.is_some(),
            Soltar::Dentro(j) => self.paginas.get(j).is_some_and(|m| {
                m.id != p.id && p.pai.as_ref() != Some(&m.id) && !bu::descendentes(&self.paginas, &p.id).contains(&m.id)
            }),
        }
    }

    /// Põe a página `i` dentro de outra, ou na raiz. As subpáginas dela vão junto (apontam para ela).
    fn mover_pagina(&mut self, i: usize, alvo: Soltar) -> bool {
        self.terminar_edicao();
        if !self.pode_mover(i, alvo) || !self.salvar() || !self.ter_arquivo(i) {
            return false;
        }
        let mae = match alvo {
            Soltar::Raiz => None,
            Soltar::Dentro(j) if self.ter_arquivo(j) => Some(self.paginas[j].id.clone()),
            Soltar::Dentro(_) => return false,
        };
        // primeiro o `pai`, que é o que vale: falhando aqui, nada mudou
        // shortcut: se só a gravação do link da mãe falhar, avisa e o link fica desatualizado; refazer no timer se acontecer
        let nova = Pagina { pai: mae.clone(), ..self.paginas[i].clone() };
        if let Err(e) = armazem::salvar(&self.dir, &nova) {
            self.falha(format!("não consegui mover a página ({e})"));
            return false;
        }
        let antiga = std::mem::replace(&mut self.paginas[i], nova).pai;
        let id = self.paginas[i].id.clone();
        if let Some(m) = &mae {
            self.mudar_links(m, |ed| ed.ligar_pagina(&id));
            self.v.recolhidas.remove(m);
        }
        if let Some(a) = antiga {
            self.mudar_links(&a, |ed| ed.desligar_pagina(&id));
        }
        true
    }

    /// Clique na seta de um `Alternar`: abre ou fecha, e o cursor que ficou escondido sobe para ele.
    fn alternar(&mut self, linha: usize) {
        let Aberta::Texto(ed) = &mut self.aberta else { return };
        ed.alternar_aberto(linha);
        let p = bu::tirar_do_escondido(ed, ed.cursor, false);
        if p != ed.cursor {
            ed.ir_para(p, false);
        }
        self.editado();
        self.seguir();
    }

    pub fn nova_pagina(&mut self, tipo: Tipo) {
        self.terminar_edicao();
        if self.nova && self.vazia() {
            let atual = &mut self.paginas[self.v.atual];
            if atual.tipo != tipo {
                // a vazia muda de tipo em vez de ganhar companhia
                *atual = Pagina { id: std::mem::take(&mut atual.id), tipo, pai: atual.pai.take(), ..Default::default() };
                self.suja = false;
                self.mostrar(self.v.atual);
            } else if let Aberta::Texto(ed) = &mut self.aberta {
                ed.ir_para(Pos { linha: 0, car: 0 }, false);
            }
            return;
        }
        if !self.salvar() {
            return;
        }
        self.paginas.push(Pagina { tipo, ..pagina_nova() });
        self.nova = true;
        self.mostrar(self.paginas.len() - 1);
        self.v.rolagem_lista = rolagem_lista_max(&self.r, self.v.linhas_barra(&self.paginas));
    }

    fn editado(&mut self) {
        self.suja = true;
        self.v.x_desejado = None;
        self.v.fim_de_linha = false;
    }

    /// A rolagem acompanha o cursor.
    fn seguir(&mut self) {
        if let Aberta::Texto(ed) = &mut self.aberta {
            // o cursor nunca fica numa linha escondida (apagar e desfazer podem levá-lo para lá)
            let p = bu::tirar_do_escondido(ed, ed.cursor, false);
            if p != ed.cursor {
                ed.ir_para(p, ed.selecao().is_some());
            }
            // todo movimento e edição passam por aqui: o menu `/` fecha se o cursor saiu do trecho
            self.v.atualizar_menu(ed);
            self.v.rolagem = rolar_para_cursor(&mut self.r, ed, &mut self.v);
        }
    }

    /// Escolhe um item do menu `/` (o marcado, sem `i`) e o fecha. `true` se o texto mudou.
    fn escolher_menu(&mut self, i: Option<usize>) -> bool {
        let (Aberta::Texto(ed), Some(m)) = (&self.aberta, self.v.menu) else { return false };
        let itens = self.v.menu_itens(ed).unwrap_or_default();
        self.v.menu = None;
        let Some(&tipo) = itens.get(i.unwrap_or(m.sel)) else { return false };
        self.aplicar_bloco(m.linha, m.barra, tipo);
        self.editado();
        self.seguir();
        true
    }

    /// Fecha o menu de blocos sem escolher nada. `true` se o texto mudou (o "+" deixa uma `/` no bloco).
    fn fechar_menu(&mut self) -> bool {
        let Aberta::Texto(ed) = &mut self.aberta else { return false };
        let editou = menu_blocos::fechar(ed, &mut self.v);
        if editou {
            self.editado();
        }
        editou
    }

    /// "Virar em" do menu da alça: troca o tipo do bloco.
    fn virar(&mut self, linha: usize, tipo: TipoBloco) {
        let Aberta::Texto(ed) = &mut self.aberta else { return };
        ed.definir_tipo(linha, tipo);
        if tipo == TipoBloco::Pagina {
            self.criar_subpagina(linha);
        }
        self.editado();
        self.seguir();
    }

    /// Passa um evento ao gesto do desenho; nas páginas de texto, nada acontece.
    fn no_desenho(&mut self, f: impl FnOnce(&mut Gesto, &mut Quadro, &mut VistaQuadro, Rect, f32) -> Efeito) -> Efeito {
        let (area, s) = (self.area(), self.r.scale);
        let efeito = match &mut self.aberta {
            Aberta::Texto(_) => Efeito::Nada,
            Aberta::Desenho { quadro, vista, gesto, .. } => f(gesto, quadro, vista, area, s),
        };
        if efeito == Efeito::Editou {
            self.suja = true;
        }
        efeito
    }

    /// Texto no cursor. `true` se havia onde escrever.
    fn inserir(&mut self, s: &str) -> bool {
        // o menu da alça guarda o número da linha: digitar ou colar muda os índices
        self.v.ui.acoes = None;
        match &mut self.aberta {
            Aberta::Texto(ed) => {
                ed.inserir(s);
                if s == "/" {
                    self.v.abrir_menu(ed);
                }
            }
            Aberta::Desenho { titulo, .. } if self.no_titulo => titulo.inserir(s),
            Aberta::Desenho { vista, .. } => {
                let Some(e) = &mut vista.edicao else { return false };
                e.campo.inserir(s);
                (e.depois, e.x_desejado) = (false, None);
                self.escreveu();
            }
        }
        self.editado();
        self.seguir();
        true
    }

    /// WM_CHAR (uma unidade UTF-16). `true` se o texto mudou.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn digitar(&mut self, u: u16) -> bool {
        let alta = self.alta.take();
        let c = match u {
            0xD800..=0xDBFF => {
                self.alta = Some(u);
                None
            }
            0xDC00..=0xDFFF => alta.and_then(|h| char::decode_utf16([h, u]).next()?.ok()),
            _ => char::from_u32(u.into()),
        };
        c.is_some_and(|c| self.letra(c))
    }

    /// Uma letra digitada. `true` se o texto mudou.
    pub fn letra(&mut self, c: char) -> bool {
        // Enter, Backspace, Tab, Esc e Ctrl+letra chegam aqui como controle: são de `teclar`
        !c.is_control() && self.inserir(c.encode_utf8(&mut [0; 4]))
    }

    pub fn texto_selecionado(&self) -> String {
        match &self.aberta {
            Aberta::Texto(ed) => ed.texto_selecionado(),
            Aberta::Desenho { titulo, .. } if self.no_titulo => titulo.texto_selecionado(),
            Aberta::Desenho { quadro, vista, .. } => match &vista.edicao {
                Some(e) => e.campo.texto_selecionado(),
                None => para_texto(&quadro.copia_sel()).unwrap_or_default(),
            },
        }
    }

    /// Imagem colada de outra página: o arquivo vem junto para a pasta desta.
    fn trazer_imagens(&mut self) {
        let Aberta::Desenho { quadro, vista, .. } = &self.aberta else { return };
        let mut erro = None;
        for f in &quadro.formas {
            let destino = vista.pasta.join(&f.arquivo);
            if f.figura != Figura::Imagem || !nome_de_imagem_ok(&f.arquivo) || destino.exists() {
                continue;
            }
            // o nome é único: serve a primeira página que o tiver
            let paginas = std::fs::read_dir(&self.dir).into_iter().flatten().flatten().map(|e| e.path());
            let Some(origem) = paginas.filter(|p| p.extension().is_some_and(|e| e == "imagens")).map(|p| p.join(&f.arquivo)).find(|p| p.is_file()) else { continue };
            if let Err(e) = std::fs::create_dir_all(&vista.pasta).and_then(|()| std::fs::copy(origem, destino)) {
                erro = Some(format!("não consegui copiar a imagem colada ({e})"));
            }
        }
        if let Some(m) = erro {
            self.falha(m);
        }
    }

    /// Ctrl+V. Escrevendo, o texto vai para o cursor; no desenho, vira formas. `true` se mudou.
    pub fn colar(&mut self, t: &str) -> bool {
        if self.tem_cursor() {
            if let Aberta::Texto(ed) = &mut self.aberta {
                ed.colando = true;
            }
            let r = self.inserir(t);
            if let Aberta::Texto(ed) = &mut self.aberta {
                ed.colando = false;
            }
            return r;
        }
        let mut t = t.replace('\r', "");
        let mut medida = (0.0, 0.0);
        if !t.trim_start().starts_with(MARCA) {
            // shortcut: texto enorme é cortado (o layout dele travaria); página de texto se precisar
            if let Some((i, _)) = t.char_indices().nth(TEXTO_COLADO) {
                t.truncate(i);
            }
            t.truncate(t.trim_end().len());
            let (w, h) = quadro_desenho::medir_texto(&mut self.r, &t);
            medida = (w + 4.0, h);
        }
        let mudou = self.no_desenho(|g, q, v, area, s| g.colar(q, v, &t, medida, area, s)) == Efeito::Editou;
        self.trazer_imagens();
        mudou
    }

    /// Teclas, menos a área de transferência (que é da janela). `true` se o texto mudou.
    pub fn executar(&mut self, c: Comando) -> bool {
        if self.edicao().is_some() {
            let mudou = self.executar_na_forma(c);
            if mudou {
                self.editado();
            }
            return mudou;
        }
        // sem cursor, só chega aqui o recorte de formas: o mesmo passo do Delete
        if !self.tem_cursor() {
            return c == Comando::ApagarAtras && self.no_desenho(|g, q, v, _, _| g.tecla(q, v, DELETE, Mods::default(), false)) == Efeito::Editou;
        }
        let editou = match &mut self.aberta {
            Aberta::Texto(ed) => {
                let (r, v) = (&mut self.r, &mut self.v);
                match c {
                    Comando::Mover(m, shift) => {
                        ed.mover(m, shift);
                        // de uma linha para a outra a seta pula os filhos de um alternar fechado
                        let p = bu::tirar_do_escondido(ed, ed.cursor, matches!(m, Mov::Dir | Mov::PalavraDir));
                        if p != ed.cursor {
                            ed.ir_para(p, shift);
                        }
                        v.x_desejado = None;
                        v.fim_de_linha = false;
                        false
                    }
                    Comando::Recuar(volta) => {
                        let l = ed.cursor.linha;
                        if volta { ed.desrecuar(l) } else { ed.recuar(l) }
                    }
                    Comando::Vertical { desce, shift } => {
                        let p = cima_baixo(r, ed, v, desce);
                        ir(ed, v, p, shift);
                        false
                    }
                    Comando::Inicio(shift) => {
                        let p = inicio_linha(r, ed, v);
                        ir(ed, v, p, shift);
                        false
                    }
                    Comando::Fim(shift) => {
                        let p = fim_linha(r, ed, v);
                        ir(ed, v, p, shift);
                        false
                    }
                    Comando::SelecionarTudo => {
                        ed.selecionar_tudo();
                        v.x_desejado = None;
                        v.fim_de_linha = false;
                        false
                    }
                    Comando::Enter => {
                        ed.enter();
                        true
                    }
                    Comando::ApagarAtras => {
                        ed.apagar_atras();
                        true
                    }
                    Comando::ApagarFrente => {
                        ed.apagar_frente();
                        true
                    }
                    Comando::Desfazer => ed.desfazer(),
                    Comando::Refazer => ed.refazer(),
                    Comando::Copiar | Comando::Recortar | Comando::Colar => return false,
                }
            }
            Aberta::Desenho { titulo, .. } => {
                if !self.no_titulo {
                    return false;
                }
                match c {
                    Comando::Recuar(_) => false,
                    Comando::Mover(m, shift) => {
                        titulo.mover(m, shift);
                        false
                    }
                    // uma linha só
                    Comando::Vertical { .. } => false,
                    Comando::Inicio(shift) => {
                        titulo.ir_para(0, shift);
                        false
                    }
                    Comando::Fim(shift) => {
                        titulo.ir_para(usize::MAX, shift);
                        false
                    }
                    Comando::SelecionarTudo => {
                        titulo.selecionar_tudo();
                        false
                    }
                    // sai do título (nunca `Campo::enter`)
                    Comando::Enter => {
                        self.no_titulo = false;
                        false
                    }
                    Comando::ApagarAtras => {
                        titulo.apagar_atras();
                        true
                    }
                    Comando::ApagarFrente => {
                        titulo.apagar_frente();
                        true
                    }
                    Comando::Desfazer => titulo.desfazer(),
                    Comando::Refazer => titulo.refazer(),
                    Comando::Copiar | Comando::Recortar | Comando::Colar => return false,
                }
            }
        };
        if editou {
            self.editado();
        }
        self.seguir();
        editou
    }

    /// Roda do mouse em (x, y); `passos` positivo = para cima.
    pub fn rodar_roda(&mut self, x: f32, y: f32, passos: f32, m: Mods) -> Efeito {
        let s = self.r.scale;
        let d = passos * 90.0 * s;
        if x < LATERAL * s {
            let max = rolagem_lista_max(&self.r, self.v.linhas_barra(&self.paginas));
            self.v.rolagem_lista = (self.v.rolagem_lista - d).clamp(0.0, max);
            return Efeito::Redesenhar;
        }
        // a roda sobre o menu de blocos rola a lista dele
        if let (Some(rc), Aberta::Texto(ed), true) = (self.v.ui.area_menu, &self.aberta, self.v.menu.is_some()) {
            if rc.contains(x, y) {
                let n = self.v.menu_itens(ed).map_or(0, |i| i.len());
                self.v.ui.rolar(passos, n);
                return Efeito::Redesenhar;
            }
        }
        match &mut self.aberta {
            Aberta::Texto(ed) => {
                self.v.ui.acoes = None;
                let max = rolagem_max(&mut self.r, ed, &mut self.v);
                self.v.rolagem = (self.v.rolagem - d).clamp(0.0, max);
                Efeito::Redesenhar
            }
            Aberta::Desenho { .. } => self.no_desenho(|g, q, v, area, s| g.roda(q, v, (x, y), passos, area, s, m)),
        }
    }
}

/// Onde fica o título do desenho: à esquerda da barra de ferramentas; sem espaço ali,
/// embaixo à direita (o zoom ocupa a esquerda).
// shortcut: em janela estreita o título comprido fica apertado; linha própria se incomodar
fn rect_titulo(area: Rect, s: f32, hits: &[(Rect, AcaoQuadro)]) -> Option<Rect> {
    let (barra, _) = *hits.iter().find(|h| h.1 == AcaoQuadro::Painel)?;
    let vao = barra.x - area.x - 32.0 * s;
    if vao >= 100.0 * s {
        return Some(Rect::new(area.x + 16.0 * s, barra.y, vao, barra.h));
    }
    let largura = (area.w - 300.0 * s).max(0.0);
    Some(Rect::new(area.x + area.w - largura - 12.0 * s, area.y + area.h - 46.0 * s, largura, 34.0 * s))
}

/// O que está sob o mouse.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Alvo {
    Lado(Acao),
    Titulo,
    Quadro(AcaoQuadro),
}

#[derive(Clone, Copy)]
struct Arrasto {
    /// Último ponto visto.
    px: (f32, f32),
    /// Arrasto do botão do meio: a ferramenta a devolver ao soltar.
    meio: Option<Ferramenta>,
    /// Começou dentro do texto de uma forma: arrastar seleciona.
    texto: bool,
    /// Apertou a alça do bloco (linha): arrastar reordena, soltar sem mexer abre as ações.
    alca: Option<(usize, (f32, f32))>,
    /// Apertou uma página da barra lateral: arrastar a põe dentro de outra, soltar sem mexer a abre.
    pagina: Option<(usize, (f32, f32))>,
}

/// O que a janela faz depois de um clique, já fora do empréstimo.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Clique {
    Nada,
    Capturar,
    Menu,
    Exportar,
    Imagem,
}

pub struct Estado {
    pub pal: Pal,
    pub d: Doc,
    /// Áreas da barra lateral e da página de texto: vale a última que contém o ponto.
    hits: Vec<(Rect, Acao)>,
    /// Áreas do desenho: vale a PRIMEIRA que contém o ponto.
    hits_quadro: Vec<(Rect, AcaoQuadro)>,
    titulo: Option<Rect>,
    hover: Option<Acao>,
    /// Botão apertado na página.
    arrasto: Option<Arrasto>,
    pub foco: bool,
    /// Precisa redesenhar.
    pub sujo: bool,
    /// `Some(true)`: recomeçar a piscada do cursor; `Some(false)`: parar.
    pub pisca: Option<bool>,
    /// `Some(Some(ms))`: chamar `gravar` daqui a `ms`; `Some(None)`: não precisa mais.
    pub gravar_em: Option<Option<u32>>,
}

impl Estado {
    pub fn novo(mut d: Doc, pal: Pal) -> Estado {
        d.r.set_font(&pal.fonte);
        Estado { pal, d, hits: Vec::new(), hits_quadro: Vec::new(), titulo: None, hover: None, arrasto: None, foco: false, sujo: true, pisca: None, gravar_em: None }
    }

    /// O tema da ilha mudou com a janela aberta.
    pub fn mudar_tema(&mut self, pal: Pal) {
        if pal == self.pal {
            return;
        }
        if pal.fonte != self.pal.fonte {
            self.d.r.set_font(&pal.fonte);
            self.d.v.esquecer_textos();
        }
        self.pal = pal;
        self.sujo = true;
    }

    fn invalidar(&mut self) {
        self.sujo = true;
    }

    /// Desenha a janela. Devolve onde está o cursor de texto.
    pub fn desenhar(&mut self) -> Option<Rect> {
        let area = self.d.area();
        let d = &mut self.d;
        self.hits_quadro.clear();
        self.titulo = None;
        let cursor = match &mut d.aberta {
            Aberta::Texto(ed) => {
                self.hits = desenhar(&mut d.r, &self.pal, &d.paginas, ed, &mut d.v, self.hover);
                let fim = d.v.fim_de_linha;
                Some(rect_cursor(&mut d.r, ed, &mut d.v, ed.cursor, fim))
            }
            Aberta::Desenho { quadro, vista, titulo, .. } => {
                if let Some(e) = &mut vista.edicao {
                    e.aceso = d.v.cursor_visivel;
                }
                d.r.begin();
                self.hits.clear();
                barra(&mut d.r, &self.pal, &d.paginas, titulo.texto(), &mut d.v, self.hover, &mut self.hits);
                self.hits_quadro = quadro_desenho::desenhar(&mut d.r, &self.pal, area, quadro, vista);
                self.titulo = rect_titulo(area, d.r.scale, &self.hits_quadro);
                let c = self.titulo.map(|rc| titulo_desenho(&mut d.r, rc, titulo, &self.pal, d.no_titulo, d.v.cursor_visivel));
                sobrepor(&mut d.r, &self.pal, &d.v, self.hover, &mut self.hits);
                c.filter(|_| d.no_titulo)
            }
        };
        cursor.or_else(|| self.d.cursor_na_forma())
    }

    pub fn alvo_em(&self, x: f32, y: f32) -> Option<Alvo> {
        if let Some((_, a)) = self.hits.iter().rev().find(|(r, _)| r.contains(x, y)) {
            return Some(Alvo::Lado(*a));
        }
        if self.titulo.is_some_and(|r| r.contains(x, y)) {
            return Some(Alvo::Titulo);
        }
        self.hits_quadro.iter().find(|(r, _)| r.contains(x, y)).map(|(_, a)| Alvo::Quadro(*a))
    }

    /// As áreas do desenho anterior não valem para a página que acabou de abrir.
    fn trocou_de_pagina(&mut self) {
        self.hover = None;
        self.hits_quadro.clear();
        self.titulo = None;
    }

    /// Acende o cursor e recomeça a piscada (só com foco e onde escrever).
    fn acender(&mut self) {
        self.d.v.cursor_visivel = self.foco;
        self.pisca = Some(self.foco && self.d.tem_cursor());
    }

    /// Hora de o cursor acender ou apagar.
    pub fn piscar(&mut self) {
        self.d.v.cursor_visivel = !self.d.v.cursor_visivel;
        self.invalidar();
    }

    pub fn focar(&mut self, foco: bool) {
        self.foco = foco;
        if foco {
            self.acender();
            self.invalidar();
        } else {
            // apaga o cursor e para a piscada (sem foco)
            self.cancelar();
            self.gravar();
        }
    }

    /// O mouse saiu da janela.
    pub fn sair(&mut self) {
        let mut mudou = self.hover.take().is_some() | self.d.v.ui.sobre.take().is_some();
        if let Aberta::Desenho { vista, .. } = &mut self.d.aberta {
            mudou |= vista.hover.take().is_some();
        }
        if mudou {
            self.invalidar();
        }
    }

    pub fn roda(&mut self, x: f32, y: f32, passos: f32, m: Mods) {
        let e = self.d.rodar_roda(x, y, passos, m);
        self.efeito(e);
    }

    /// Escolheu o tipo no menu do "+ Nova página".
    pub fn criar_pagina(&mut self, tipo: Tipo) {
        self.gravar();
        self.d.nova_pagina(tipo);
        self.trocou_de_pagina();
        self.mudou(false);
    }

    /// Antes de fechar: `false` se não deu para gravar.
    pub fn encerrar(&mut self) -> bool {
        self.terminar_edicao();
        self.gravar()
    }

    /// O id da página aberta (um diálogo pode voltar depois de ela ter sido trocada).
    pub fn id(&self) -> &str {
        &self.d.paginas[self.d.v.atual].id
    }

    /// Depois de uma tecla ou clique.
    pub fn mudou(&mut self, editou: bool) {
        // o menu de blocos pode ter aberto uma subpágina
        if std::mem::take(&mut self.d.trocou) {
            self.trocou_de_pagina();
        }
        if editou {
            self.gravar_em = Some(Some(GRAVAR_MS));
        }
        self.acender();
        self.invalidar();
    }

    fn efeito(&mut self, e: Efeito) {
        match e {
            Efeito::Nada => {}
            Efeito::Redesenhar => self.invalidar(),
            Efeito::Editou => self.mudou(true),
            Efeito::EditarTexto(id) => {
                self.d.editar(id);
                // arma a gravação; quem diz se há o que gravar é `salvar`
                self.mudou(true);
            }
        }
    }

    fn terminar_edicao(&mut self) {
        if self.d.terminar_edicao() {
            self.mudou(true);
        }
    }

    pub fn gravar(&mut self) -> bool {
        let ok = self.d.salvar();
        self.gravar_em = Some((!ok).then_some(REPETIR_MS));
        ok
    }

    /// Botão esquerdo apertado.
    pub fn apertar(&mut self, x: f32, y: f32, m: Mods, duplo: bool) -> Clique {
        // o outro botão está arrastando
        if self.arrasto.is_some() {
            return Clique::Nada;
        }
        let alvo = self.alvo_em(x, y);
        // clique fora do menu `/` o fecha
        if !matches!(alvo, Some(Alvo::Lado(Acao::Menu(_) | Acao::Nada))) && self.d.fechar_menu() {
            self.mudou(true);
        }
        // o menu de ações da alça também fecha com um clique fora dele
        let tinha_acoes = self.d.v.ui.acoes.is_some();
        if !matches!(alvo, Some(Alvo::Lado(Acao::AcaoBloco(_) | Acao::Virar(_) | Acao::Nada))) {
            self.d.v.ui.acoes = None;
        }
        // o mesmo para o menu da página e a lixeira (o clique segue para o que estava embaixo)
        let lixeira_aberta = self.d.v.lixeira.is_some();
        if !matches!(alvo, Some(Alvo::Lado(Acao::Opcao(_) | Acao::Restaurar(_) | Acao::DeVez(_) | Acao::Nada))) {
            (self.d.v.menu_pag, self.d.v.lixeira, self.d.v.confirmar) = (None, None, None);
        }
        let mut arrasto = Arrasto { px: (x, y), meio: None, texto: false, alca: None, pagina: None };
        // dentro do texto o clique move o cursor; fora, encerra antes de chegar a qualquer outro
        if matches!(alvo, Some(Alvo::Quadro(AcaoQuadro::Quadro))) && self.d.na_edicao(x, y) {
            self.d.apontar_na_forma(x, y, m.shift);
            arrasto.texto = true;
            self.arrasto = Some(arrasto);
            self.mudou(false);
            return Clique::Capturar;
        }
        self.terminar_edicao();
        let Some(alvo) = alvo else { return Clique::Nada };
        match alvo {
            Alvo::Lado(Acao::Texto) => {
                let Aberta::Texto(ed) = &mut self.d.aberta else { return Clique::Nada };
                let p = pos_em(&mut self.d.r, ed, &mut self.d.v, x, y);
                // sem rolar aqui: a página fugiria de baixo do mouse e viraria seleção
                ir(ed, &mut self.d.v, p, m.shift);
                self.arrasto = Some(arrasto);
            }
            // abre ao soltar: até lá pode virar arrasto
            Alvo::Lado(Acao::Pagina(i)) => self.arrasto = Some(Arrasto { pagina: Some((i, (x, y))), ..arrasto }),
            Alvo::Lado(Acao::Subpagina(i)) => {
                self.gravar();
                self.d.abrir_pagina(i);
                self.trocou_de_pagina();
            }
            Alvo::Lado(Acao::Recolher(i)) => {
                if let Some(id) = self.d.paginas.get(i).map(|p| p.id.clone()) {
                    if !self.d.v.recolhidas.remove(&id) {
                        self.d.v.recolhidas.insert(id);
                    }
                }
            }
            Alvo::Lado(Acao::Nova) => return Clique::Menu,
            Alvo::Lado(Acao::Mais(i)) => self.d.v.menu_pag = Some((i, x, y)),
            Alvo::Lado(Acao::Lixeira) => {
                self.d.v.lixeira = (!lixeira_aberta).then(|| armazem::listar_lixeira(&self.d.dir));
            }
            Alvo::Lado(Acao::Nada) => self.d.v.confirmar = None,
            Alvo::Lado(Acao::Opcao(k)) => {
                if let Some((i, ..)) = self.d.v.menu_pag.take() {
                    self.gravar();
                    match k {
                        0 => self.d.duplicar(i),
                        2 => self.d.adicionar_subpagina(i),
                        _ => self.d.excluir(i),
                    }
                    self.trocou_de_pagina();
                }
            }
            Alvo::Lado(Acao::Restaurar(k)) => {
                let id = self.d.v.lixeira.as_ref().and_then(|l| l.get(k)).map(|p| p.id.clone());
                (self.d.v.lixeira, self.d.v.confirmar) = (None, None);
                if let Some(id) = id {
                    self.gravar();
                    self.d.restaurar(&id);
                    self.trocou_de_pagina();
                }
            }
            Alvo::Lado(Acao::DeVez(k)) => {
                // o primeiro clique só pede confirmação
                if confirmado(self.d.v.confirmar, k, Instant::now()) {
                    let mut erro = None;
                    if let Some(p) = self.d.v.lixeira.as_ref().and_then(|l| l.get(k)) {
                        if let Err(e) = armazem::esvaziar_item(&self.d.dir, &p.id) {
                            erro = Some(format!("não consegui excluir de vez ({e})"));
                        }
                    }
                    if let Some(m) = erro {
                        self.d.falha(m);
                    }
                    self.d.v.lixeira = Some(armazem::listar_lixeira(&self.d.dir));
                    self.d.v.confirmar = None;
                } else {
                    self.d.v.confirmar = Some((k, Instant::now()));
                }
            }
            // a seta do alternar não move o cursor
            Alvo::Lado(Acao::Alternar(l)) => {
                self.d.alternar(l);
                self.mudou(true);
                return Clique::Nada;
            }
            // a caixa não move o cursor
            Alvo::Lado(Acao::Marcar(l)) => {
                if let Aberta::Texto(ed) = &mut self.d.aberta {
                    ed.alternar_marcado(l);
                }
                self.d.editado();
                self.mudou(true);
                return Clique::Nada;
            }
            Alvo::Lado(Acao::Menu(k)) => {
                let editou = self.d.escolher_menu(Some(k));
                self.mudou(editou);
                return Clique::Nada;
            }
            Alvo::Lado(Acao::Inserir(l)) => {
                let Aberta::Texto(ed) = &mut self.d.aberta else { return Clique::Nada };
                let editou = menu_blocos::abrir_pelo_mais(ed, &mut self.d.v, l);
                if editou {
                    self.d.editado();
                    self.d.seguir();
                }
                self.mudou(editou);
                return Clique::Nada;
            }
            Alvo::Lado(Acao::Alca(l)) => {
                // com o menu aberto, apertar a alça só o fecha
                if tinha_acoes {
                    self.mudou(false);
                    return Clique::Nada;
                }
                self.arrasto = Some(Arrasto { alca: Some((l, (x, y))), ..arrasto });
            }
            Alvo::Lado(Acao::AcaoBloco(k)) => {
                let Some(a) = self.d.v.ui.acoes else { return Clique::Nada };
                if k == 2 {
                    self.d.v.ui.acoes = Some(Acoes { virar: !a.virar, ..a });
                    self.mudou(false);
                    return Clique::Nada;
                }
                self.d.v.ui.acoes = None;
                if let Aberta::Texto(ed) = &mut self.d.aberta {
                    if k == 0 {
                        ed.duplicar_bloco(a.linha);
                    } else {
                        ed.apagar_bloco(a.linha);
                    }
                }
                self.d.editado();
                self.d.seguir();
                self.mudou(true);
                return Clique::Nada;
            }
            Alvo::Lado(Acao::Virar(k)) => {
                if let (Some(a), Some(&t)) = (self.d.v.ui.acoes.take(), MENU.get(k)) {
                    self.d.virar(a.linha, t);
                }
                self.mudou(true);
                return Clique::Nada;
            }
            Alvo::Titulo => {
                // solta o que o gesto segurava (espaço): o KEYUP agora é do título
                self.d.no_desenho(|g, q, v, _, _| {
                    g.cancelar(q, v);
                    Efeito::Nada
                });
                if let (Some(rc), Aberta::Desenho { titulo, .. }) = (self.titulo, &mut self.d.aberta) {
                    let i = titulo_car_em(&mut self.d.r, rc, titulo, self.d.no_titulo, x);
                    titulo.ir_para(i, m.shift);
                    self.d.no_titulo = true;
                }
            }
            // abrem diálogos do sistema: só fora do empréstimo
            Alvo::Quadro(AcaoQuadro::Exportar) => return Clique::Exportar,
            Alvo::Quadro(AcaoQuadro::Imagem) => return Clique::Imagem,
            Alvo::Quadro(a) => {
                self.d.no_titulo = false;
                let e = self.d.no_desenho(|g, q, v, area, s| g.apertar(q, v, a, (x, y), area, s, m, duplo));
                // abriu um texto: o botão solto não é mais do gesto
                if !matches!(e, Efeito::EditarTexto(_)) {
                    self.arrasto = Some(arrasto);
                }
                self.efeito(e);
            }
        }
        self.mudou(false);
        if self.arrasto.is_some() {
            Clique::Capturar
        } else {
            Clique::Nada
        }
    }

    /// Botão direito: menu da página sobre um item da barra lateral.
    pub fn menu_da_pagina(&mut self, x: f32, y: f32) {
        if self.arrasto.is_some() {
            return;
        }
        let i = match self.alvo_em(x, y) {
            Some(Alvo::Lado(Acao::Pagina(i) | Acao::Mais(i))) => Some(i),
            _ => None,
        };
        (self.d.v.menu_pag, self.d.v.lixeira, self.d.v.confirmar) = (i.map(|i| (i, x, y)), None, None);
        self.mudou(false);
    }

    /// O texto do bloco sob o ponto e o char mais perto dele.
    #[cfg_attr(windows, allow(dead_code))]
    pub fn texto_em(&mut self, x: f32, y: f32) -> Option<(String, usize)> {
        let (Some(Alvo::Lado(Acao::Texto)), Aberta::Texto(ed)) = (self.alvo_em(x, y), &self.d.aberta) else { return None };
        let p = pos_em(&mut self.d.r, ed, &mut self.d.v, x, y).0;
        Some((ed.texto(p.linha).into(), p.car))
    }

    /// Botão do meio no desenho: arrasta a tela, com a mão emprestada. `true`: capturar.
    pub fn apertar_meio(&mut self, x: f32, y: f32, m: Mods) -> bool {
        if self.arrasto.is_some() {
            return false;
        }
        self.terminar_edicao();
        if x < LATERAL * self.d.r.scale {
            return false;
        }
        let mut antes = None;
        let e = self.d.no_desenho(|g, q, v, area, s| {
            antes = Some(std::mem::replace(&mut v.ferramenta, Ferramenta::Mao));
            g.apertar(q, v, AcaoQuadro::Quadro, (x, y), area, s, m, false)
        });
        if antes.is_none() {
            return false;
        }
        self.arrasto = Some(Arrasto { px: (x, y), meio: antes, texto: false, alca: None, pagina: None });
        self.efeito(e);
        self.invalidar();
        true
    }

    /// Botão solto. `false`: quem arrasta é o outro botão, e a captura continua.
    pub fn soltar(&mut self, meio: bool, x: f32, y: f32, m: Mods) -> bool {
        let Some(a) = self.arrasto else { return true };
        if a.meio.is_some() != meio {
            return false;
        }
        self.arrasto = None;
        if let Some((l, _)) = a.alca {
            self.soltar_alca(l, x, y);
            return true;
        }
        if let Some((i, _)) = a.pagina {
            match self.d.v.arrasto_pag.take() {
                None => {
                    self.gravar();
                    self.d.abrir_pagina(i);
                    self.trocou_de_pagina();
                }
                Some(_) => {
                    if let Some(alvo) = self.soltaria(i, x, y) {
                        self.d.mover_pagina(i, alvo);
                        // o que não deu para gravar fica para o timer
                        self.gravar();
                    }
                }
            }
            self.mudou(false);
            return true;
        }
        let e = self.d.no_desenho(|g, q, v, area, s| {
            let e = g.soltar(q, v, (x, y), area, s, m);
            if let Some(f) = a.meio {
                v.ferramenta = f;
            }
            e
        });
        self.efeito(e);
        if meio {
            self.invalidar();
        }
        true
    }

    /// Onde a página `i` cairia, solta em (x, y).
    fn soltaria(&self, i: usize, x: f32, y: f32) -> Option<Soltar> {
        let alvo = match self.alvo_em(x, y) {
            Some(Alvo::Lado(Acao::Pagina(j) | Acao::Recolher(j) | Acao::Mais(j))) => Soltar::Dentro(j),
            // o vazio da lista ou o "Tirar de dentro", que toma o lugar do "+ Nova página"
            Some(Alvo::Lado(Acao::Nova)) => Soltar::Raiz,
            None if (0.0..LATERAL * self.d.r.scale).contains(&x) && y >= 0.0 && y < self.d.r.height as f32 => Soltar::Raiz,
            _ => return None,
        };
        self.d.pode_mover(i, alvo).then_some(alvo)
    }

    /// Soltou a alça: sem ter arrastado abre o menu de ações; arrastando, move o bloco para o vão.
    fn soltar_alca(&mut self, l: usize, x: f32, y: f32) {
        let mut editou = false;
        match self.d.v.ui.arrastando.take() {
            None => self.d.v.ui.acoes = Some(Acoes { linha: l, x: x + 6.0, y, virar: false }),
            Some(ar) => {
                if let Aberta::Texto(ed) = &mut self.d.aberta {
                    editou = menu_blocos::destino(ed, l, ar.vao).is_some_and(|d| ed.mover_bloco(l, d));
                }
            }
        }
        if editou {
            // sem `seguir`: o cursor pode estar longe e a página não deve pular
            self.d.editado();
        }
        self.mudou(editou);
    }

    /// Perdeu o foco ou a captura: fecha o arrasto e o gesto.
    pub fn cancelar(&mut self) {
        self.d.fechar_menu();
        (self.d.v.ui.arrastando, self.d.v.arrasto_pag) = (None, None);
        self.d.terminar_edicao();
        let meio = self.arrasto.take().and_then(|a| a.meio);
        self.d.no_desenho(|g, q, v, _, _| {
            g.cancelar(q, v);
            if let Some(f) = meio {
                v.ferramenta = f;
            }
            Efeito::Nada
        });
        // o gesto pode ter deixado formas por gravar; sem mudança, `salvar` não faz nada
        self.mudou(true);
    }

    pub fn mexer(&mut self, x: f32, y: f32, m: Mods) {
        if let Some(a) = self.arrasto {
            if a.px != (x, y) {
                self.arrasto = Some(Arrasto { px: (x, y), ..a });
                if let Some((l, (x0, y0))) = a.alca {
                    // shortcut: sem rolagem automática perto da borda; adicionar se arrastar longe incomodar
                    let longe = (x - x0).hypot(y - y0) > 5.0 * self.d.r.scale;
                    if let (Aberta::Texto(ed), true) = (&self.d.aberta, longe || self.d.v.ui.arrastando.is_some()) {
                        let vao = menu_blocos::vao_sob(&mut self.d.r, ed, &mut self.d.v, y);
                        self.d.v.ui.arrastando = Some(Arrastando { linha: l, vao });
                        self.invalidar();
                    }
                } else if let Some((i, (x0, y0))) = a.pagina {
                    // shortcut: a lista só rola pela roda durante o arrasto; rolar na borda se incomodar
                    if self.d.v.arrasto_pag.is_some() || (x - x0).hypot(y - y0) > 5.0 * self.d.r.scale {
                        let titulo = match (self.d.v.arrasto_pag.take(), &self.d.aberta) {
                            (Some(d), _) => d.titulo,
                            (None, Aberta::Texto(ed)) if i == self.d.v.atual => ed.texto(0).into(),
                            (None, Aberta::Desenho { titulo, .. }) if i == self.d.v.atual => titulo.texto().into(),
                            _ => self.d.paginas[i].titulo.clone(),
                        };
                        self.d.v.arrasto_pag = Some(ArrastoPagina { i, titulo, alvo: self.soltaria(i, x, y), x, y });
                        self.hover = None;
                        self.invalidar();
                    }
                } else if a.texto {
                    self.d.apontar_na_forma(x, y, true);
                    self.mudou(false);
                } else if let Aberta::Texto(ed) = &mut self.d.aberta {
                    let p = pos_em(&mut self.d.r, ed, &mut self.d.v, x, y);
                    ir(ed, &mut self.d.v, p, true);
                    // shortcut: só rola enquanto o mouse mexe; timer de rolagem se fizer falta
                    self.d.seguir();
                    self.mudou(false);
                } else {
                    let e = self.d.no_desenho(|g, q, v, area, s| g.mexer(q, v, (x, y), area, s, m));
                    self.efeito(e);
                }
            }
            return;
        }
        let (lado, quadro) = match self.alvo_em(x, y) {
            Some(Alvo::Lado(a)) => (Some(a), None),
            Some(Alvo::Quadro(a)) => (None, Some(a)),
            Some(Alvo::Titulo) | None => (None, None),
        };
        let mut mudou = lado != self.hover;
        self.hover = lado;
        let s = self.d.r.scale;
        let sobre = match &self.d.aberta {
            Aberta::Texto(ed) if x >= LATERAL * s => menu_blocos::sobre(&mut self.d.r, ed, &mut self.d.v, x, y),
            _ => None,
        };
        mudou |= std::mem::replace(&mut self.d.v.ui.sobre, sobre) != sobre;
        // "Virar em" abre com o mouse em cima; os outros itens do menu o fecham
        if let (Some(Acao::AcaoBloco(k)), Some(a)) = (lado, self.d.v.ui.acoes.as_mut()) {
            if a.virar != (k == 2) {
                a.virar = k == 2;
                mudou = true;
            }
        }
        if let Aberta::Desenho { vista, .. } = &mut self.d.aberta {
            mudou |= vista.hover != quadro;
            vista.hover = quadro;
        }
        if mudou {
            self.invalidar();
        }
        if x >= LATERAL * self.d.r.scale {
            let e = self.d.no_desenho(|g, q, v, area, s| g.mexer(q, v, (x, y), area, s, m));
            self.efeito(e);
        }
    }

    /// O cursor do mouse em (x, y).
    pub fn cursor(&mut self, x: f32, y: f32) -> CursorQuadro {
        if self.arrasto.is_some_and(|a| a.pagina.is_some()) {
            return if self.d.v.arrasto_pag.is_some() { CursorQuadro::Mao } else { CursorQuadro::Seta };
        }
        let texto = self.arrasto.map_or_else(|| matches!(self.alvo_em(x, y), Some(Alvo::Quadro(AcaoQuadro::Quadro))) && self.d.na_edicao(x, y), |a| a.texto);
        if texto {
            return CursorQuadro::Texto;
        }
        match &self.d.aberta {
            Aberta::Texto(_) => {
                // mão sobre o "+", a alça e o menu de ações
                if self.arrasto.is_some_and(|a| a.alca.is_some()) || (self.arrasto.is_none() && matches!(self.alvo_em(x, y), Some(Alvo::Lado(Acao::Alternar(_) | Acao::Subpagina(_) | Acao::Inserir(_) | Acao::Alca(_) | Acao::AcaoBloco(_) | Acao::Virar(_))))) {
                    return CursorQuadro::Mao;
                }
                // sobre a caixa de tarefa e o menu `/`: seta
                if self.arrasto.is_none() && matches!(self.alvo_em(x, y), Some(Alvo::Lado(Acao::Marcar(_) | Acao::Menu(_) | Acao::Opcao(_) | Acao::Restaurar(_) | Acao::DeVez(_) | Acao::Nada))) {
                    CursorQuadro::Seta
                } else if self.arrasto.is_some() || x >= LATERAL * self.d.r.scale {
                    CursorQuadro::Texto
                } else {
                    CursorQuadro::Seta
                }
            }
            Aberta::Desenho { vista, gesto, .. } => {
                if self.arrasto.is_none() {
                    match self.alvo_em(x, y) {
                        Some(Alvo::Lado(_)) => return CursorQuadro::Seta,
                        Some(Alvo::Titulo) => return CursorQuadro::Texto,
                        Some(Alvo::Quadro(_)) | None => {}
                    }
                }
                gesto.cursor(vista, vista.hover)
            }
        }
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn arrastando(&self) -> bool {
        self.arrasto.is_some()
    }

    /// Um bloco (pela alça) ou uma página da barra lateral está na mão.
    pub fn arrastando_item(&self) -> bool {
        self.arrasto.is_some_and(|a| a.alca.is_some() || a.pagina.is_some())
    }

    /// WM_KEYDOWN/WM_KEYUP. `Some`: um comando de texto, para rodar fora do empréstimo.
    /// Com cursor ativo o gesto não vê tecla: letra de atalho é só letra.
    pub fn teclar(&mut self, vk: u16, m: Mods, solta: bool) -> Option<Comando> {
        // com a alça ou uma página na mão o teclado não edita (a soltura moveria outro bloco); Esc desiste
        if self.arrastando_item() {
            if vk == ESC && !solta {
                // a captura sai no botão solto (aqui dentro o WM_CAPTURECHANGED se perderia)
                (self.arrasto, self.d.v.ui.arrastando, self.d.v.arrasto_pag) = (None, None, None);
                self.mudou(false);
            }
            return None;
        }
        // Esc fecha o menu da página e a lixeira
        if vk == ESC && (self.d.v.menu_pag.is_some() || self.d.v.lixeira.is_some() || self.d.v.ui.acoes.is_some()) {
            if !solta {
                (self.d.v.menu_pag, self.d.v.lixeira, self.d.v.confirmar) = (None, None, None);
                self.d.v.ui.acoes = None;
                self.mudou(false);
            }
            return None;
        }
        // qualquer outra tecla também fecha o menu da alça (a linha dele pode mudar)
        // Shift, Ctrl e Alt sozinhos não mudam nada
        if !solta && !matches!(vk, 0x10..=0x12) && self.d.v.ui.acoes.take().is_some() {
            self.invalidar();
        }
        if self.d.tem_cursor() {
            if solta {
                return None;
            }
            // Ctrl+D duplica o bloco do cursor; Ctrl+Shift+Cima/Baixo o move
            if let (Some(a), Aberta::Texto(ed)) = (menu_blocos::atalho(vk, m.ctrl, m.alt, m.shift), &mut self.d.aberta) {
                let editou = menu_blocos::aplicar_atalho(ed, a);
                if editou {
                    self.d.editado();
                    self.d.seguir();
                }
                self.mudou(editou);
                return None;
            }
            if vk == ESC && self.d.edicao().is_some() {
                self.terminar_edicao();
                return None;
            }
            if vk == ESC && self.d.no_titulo {
                self.d.no_titulo = false;
                self.mudou(false);
                return None;
            }
            // com o menu `/` aberto, estas teclas são dele
            if self.d.v.menu.is_some() && !m.ctrl && !m.alt {
                if let CIMA | BAIXO | ENTER | ESC = vk {
                    let mut editou = false;
                    match vk {
                        CIMA | BAIXO => {
                            if let Aberta::Texto(ed) = &self.d.aberta {
                                self.d.v.mover_menu(ed, vk == BAIXO);
                            }
                        }
                        ENTER => editou = self.d.escolher_menu(None),
                        _ => editou = self.d.fechar_menu(),
                    }
                    self.mudou(editou);
                    return None;
                }
            }
            return tecla(vk, m.ctrl, m.alt, m.shift);
        }
        // as formas também passam pela área de transferência, que é de `comando`
        if let Some(c @ (Comando::Copiar | Comando::Recortar | Comando::Colar)) = tecla(vk, m.ctrl, m.alt, m.shift).filter(|_| !solta) {
            return Some(c);
        }
        let e = self.d.no_desenho(|g, q, v, _, _| g.tecla(q, v, vk, m, solta));
        self.efeito(e);
        None
    }
}
/// O título como nome de arquivo.
pub fn nome_png(titulo: &str) -> String {
    let limpo: String = titulo.chars().filter(|c| !c.is_control() && !r#"\/:*?"<>|"#.contains(*c)).take(60).collect();
    let limpo = limpo.trim().trim_end_matches('.');
    format!("{}.png", if limpo.is_empty() { "desenho" } else { limpo })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paginas::quadro::Forma;

    fn renderer() -> Renderer {
        crate::paginas::com();
        Renderer::new(LARGURA as i32, ALTURA as i32, 1.0, "Segoe UI Variable Text").unwrap()
    }

    struct Tmp(PathBuf);

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn tmp() -> Tmp {
        Tmp(std::env::temp_dir().join(format!("ilhota-paginas-janela-{}", novo_id())))
    }

    fn escrever(d: &mut Doc, s: &str) {
        for u in s.encode_utf16() {
            d.digitar(u);
        }
    }

    impl Doc {
        fn ed(&self) -> &Editor {
            match &self.aberta {
                Aberta::Texto(ed) => ed,
                Aberta::Desenho { .. } => panic!("é um desenho"),
            }
        }
    }

    /// Como o gesto faria: uma forma nova no desenho aberto.
    fn riscar(d: &mut Doc) {
        let e = d.no_desenho(|_, q, _, _, _| {
            q.criar(&Forma { pontos: vec![(0.0, 0.0), (10.0, 10.0)], ..Default::default() });
            Efeito::Editou
        });
        assert_eq!(e, Efeito::Editou);
    }

    fn formas(d: &Doc) -> usize {
        d.pagina_aberta().formas.len()
    }

    #[test]
    fn desenho_grava_e_reabre() {
        let t = tmp();
        let mut d = Doc::novo(t.0.clone(), renderer());
        // a de texto, nova e vazia, vira desenho
        let id = d.paginas[0].id.clone();
        d.nova_pagina(Tipo::Desenho);
        assert_eq!((d.paginas.len(), d.paginas[0].tipo, &d.paginas[0].id), (1, Tipo::Desenho, &id));
        // vazio não vira arquivo; sem o título ativo, digitar não faz nada
        assert!(!d.digitar(b'r' as u16) && !d.executar(Comando::ApagarAtras));
        assert!(d.salvar() && !t.0.exists());
        d.nova_pagina(Tipo::Desenho);
        assert_eq!(d.paginas.len(), 1);

        // sem título mas com formas é gravado, mesmo sem ninguém ter avisado da mudança
        riscar(&mut d);
        d.suja = false;
        assert!(!d.vazia() && d.salvar());
        let lida = armazem::listar(&t.0).remove(0);
        assert_eq!((lida.tipo, lida.titulo.as_str(), lida.formas.len(), lida.blocos.len()), (Tipo::Desenho, "", 1, 0));

        // Enter sai do título sem escrever nada nele
        d.no_titulo = true;
        escrever(&mut d, "Mapa");
        d.executar(Comando::Enter);
        assert!(!d.no_titulo && !d.digitar(b'x' as u16));
        assert!(d.salvar());
        let d2 = Doc::novo(t.0.clone(), renderer());
        assert_eq!((d2.paginas[0].titulo.as_str(), formas(&d2)), ("Mapa", 1));
    }

    /// Duplo clique no vazio da tela, como na janela.
    fn duplo_clique(d: &mut Doc, px: (f32, f32)) -> u64 {
        let e = d.no_desenho(|g, q, v, area, s| g.apertar(q, v, AcaoQuadro::Quadro, (area.x + px.0, area.y + px.1), area, s, Mods::default(), true));
        let Efeito::EditarTexto(id) = e else { panic!("{e:?}") };
        d.editar(id);
        id
    }

    fn quadro(d: &mut Doc) -> &mut Quadro {
        match &mut d.aberta {
            Aberta::Desenho { quadro, .. } => quadro,
            Aberta::Texto(_) => panic!("é um texto"),
        }
    }

    #[test]
    fn texto_na_forma_e_um_passo_e_vazio_nao_deixa_rastro() {
        let t = tmp();
        let mut d = Doc::novo(t.0.clone(), renderer());
        d.nova_pagina(Tipo::Desenho);
        duplo_clique(&mut d, (300.0, 300.0));
        // o timer pode gravar no meio: o Texto ainda vazio não conta
        assert!(d.tem_cursor() && d.salvar() && !d.suja && !t.0.exists());
        assert!(d.terminar_edicao() && !d.tem_cursor());
        assert!(quadro(&mut d).formas.is_empty() && !quadro(&mut d).desfazer() && !d.suja);

        let id = duplo_clique(&mut d, (300.0, 300.0));
        escrever(&mut d, "oi");
        d.executar(Comando::Enter);
        escrever(&mut d, "você");
        d.executar(Comando::Vertical { desce: false, shift: false });
        d.executar(Comando::Inicio(false));
        escrever(&mut d, "> ");
        d.executar(Comando::Fim(true));
        assert_eq!(d.texto_selecionado(), "oi");
        d.terminar_edicao();
        assert_eq!(quadro(&mut d).formas[0].texto, "> oi\nvocê");
        // reabrir e sair sem digitar não gasta passo
        d.editar(id);
        d.terminar_edicao();
        assert!(quadro(&mut d).desfazer());
        assert!(quadro(&mut d).formas.is_empty() && !quadro(&mut d).desfazer());
        assert!(quadro(&mut d).refazer() && d.salvar());
        // apagar tudo tira o Texto; trocar de página encerra sozinho
        d.editar(id);
        d.executar(Comando::SelecionarTudo);
        d.executar(Comando::ApagarAtras);
        d.nova_pagina(Tipo::Texto);
        assert!(armazem::listar(&t.0)[0].formas.is_empty());
    }

    #[test]
    fn caixa_do_texto_acompanha_e_a_seta_se_religa() {
        let t = tmp();
        let mut d = Doc::novo(t.0.clone(), renderer());
        d.nova_pagina(Tipo::Desenho);
        let curto = quadro_desenho::medir_texto(&mut d.r, "a");
        let longo = quadro_desenho::medir_texto(&mut d.r, "uma frase bem comprida que não quebra em lugar nenhum, mesmo larga");
        let duas = quadro_desenho::medir_texto(&mut d.r, "a\na");
        assert!(longo.0 > curto.0 * 10.0 && (longo.1 - curto.1).abs() < 0.5 && duas.1 > curto.1 * 1.5, "{curto:?} {longo:?} {duas:?}");

        let id = duplo_clique(&mut d, (300.0, 300.0));
        let topo = caixa(&quadro(&mut d).formas[0]).0 .1;
        let q = quadro(&mut d);
        let seta = q.criar(&Forma { figura: Figura::Seta, pontos: vec![(700.0, 300.0), (400.0, 300.0)], liga_b: Some(id), ..Default::default() });
        escrever(&mut d, "oi");
        let (a, b) = caixa(&quadro(&mut d).formas[0]);
        let ponta = quadro(&mut d).formas.iter().find(|f| f.id == seta).unwrap().pontos[1];
        assert!(b.0 - a.0 < 60.0 && a.1 == topo && ((a.0 + b.0) / 2.0 - 300.0).abs() < 0.01, "{a:?} {b:?}");
        assert!(ponta.0 > b.0 && ponta.0 < b.0 + 8.0, "{ponta:?}");
        escrever(&mut d, " mais comprido");
        assert!(quadro(&mut d).formas.iter().find(|f| f.id == seta).unwrap().pontos[1].0 > ponta.0 + 20.0);
    }

    #[test]
    fn copiar_recortar_e_colar_formas() {
        let t = tmp();
        let mut d = Doc::novo(t.0.clone(), renderer());
        d.nova_pagina(Tipo::Desenho);
        assert!(d.texto_selecionado().is_empty());
        riscar(&mut d);
        let q = quadro(&mut d);
        q.sel = vec![q.formas[0].id];
        let copia = d.texto_selecionado();
        assert!(copia.starts_with(MARCA));
        // o recorte é a cópia seguida de apagar
        assert!(d.executar(Comando::ApagarAtras) && quadro(&mut d).formas.is_empty());
        assert!(d.colar(&copia) && d.suja);
        assert_eq!(quadro(&mut d).formas.len(), 1);
        assert!(d.colar("duas\r\nlinhas\r\n"));
        let f = quadro(&mut d).formas[1].clone();
        assert_eq!((f.figura, f.texto.as_str()), (Figura::Texto, "duas\nlinhas"));
        assert!(f.pontos[1].1 - f.pontos[0].1 > 30.0);
        assert!(!d.colar("ilhota-formas:lixo"));
        assert!(d.colar(&"é".repeat(TEXTO_COLADO + 50)));
        assert_eq!(quadro(&mut d).formas[2].texto.chars().count(), TEXTO_COLADO);
        // escrevendo numa forma, colar e copiar são do texto
        let id = quadro(&mut d).formas[0].id;
        d.editar(id);
        assert!(d.colar(&copia));
        assert_eq!(quadro(&mut d).formas[0].texto, copia);
        d.executar(Comando::SelecionarTudo);
        assert_eq!(d.texto_selecionado(), copia);
        assert_eq!(quadro(&mut d).formas.len(), 3);
    }

    #[test]
    fn imagem_e_copiada_gravada_so_pelo_nome_e_exportada() {
        let t = tmp();
        let fora = t.0.join("fora");
        std::fs::create_dir_all(&fora).unwrap();
        // um PNG 40x20 de verdade
        let origem = fora.join("Foto Minha.PNG");
        // o `renderer()` inicia o COM neste teste
        drop(renderer());
        let mut r = Renderer::new(40, 20, 1.0, "Segoe UI").unwrap();
        r.begin();
        r.round_rect(Rect::new(0.0, 0.0, 40.0, 20.0), 0.0, [1.0, 0.0, 0.0, 1.0]);
        r.save_png(origem.to_str().unwrap()).unwrap();
        let ruim = fora.join("ruim.jpg");
        std::fs::write(&ruim, "não é imagem").unwrap();

        let dir = t.0.join("paginas");
        let mut d = Doc::novo(dir.clone(), renderer());
        d.nova_pagina(Tipo::Desenho);
        assert!(d.inserir_imagem(&ruim).is_err() && d.inserir_imagem(&fora.join("nao-existe.png")).is_err());
        assert!(d.inserir_imagem(&fora.join("x.txt")).is_err());
        assert_eq!((formas(&d), d.suja), (0, false));
        d.inserir_imagem(&origem).unwrap();
        assert!(d.salvar());

        let id = d.paginas[d.v.atual].id.clone();
        let f = d.paginas[d.v.atual].formas[0].clone();
        assert!(crate::paginas::quadro::nome_de_imagem_ok(&f.arquivo) && f.arquivo.ends_with(".png"), "{}", f.arquivo);
        let copia = armazem::pasta_imagens(&dir, &id).join(&f.arquivo);
        assert_eq!(std::fs::read(&copia).unwrap(), std::fs::read(&origem).unwrap());
        let json = std::fs::read_to_string(dir.join(format!("{id}.json"))).unwrap();
        assert!(!json.contains("Foto") && !json.contains("fora") && json.len() < 1000, "{json}");
        // tamanho original e proporção
        let (a, b) = crate::paginas::quadro::caixa(&f);
        assert_eq!((b.0 - a.0, b.1 - a.1), (40.0, 20.0));
        // reabre; um passo de desfazer
        assert_eq!(armazem::listar(&dir)[0].formas, [f]);
        assert!(quadro(&mut d).desfazer());
        assert_eq!(formas(&d), 0);
        assert!(quadro(&mut d).refazer());

        // exporta a seleção: 40x20 + margem de 24 + espessura 2, em 2x
        let png = fora.join("saida.png");
        d.exportar(&png).unwrap();
        let bytes = std::fs::read(&png).unwrap();
        let lado = |i: usize| u32::from_be_bytes(bytes[i..i + 4].try_into().unwrap());
        assert_eq!((lado(16), lado(20)), (184, 144));
        assert!(!fora.join("saida.png.tmp").exists());
        // com o arquivo sumido, exportar ainda funciona (sai o aviso no lugar)
        std::fs::remove_file(&copia).unwrap();
        d.exportar(&png).unwrap();
        assert_eq!(nome_png(" a/b: c?. "), "ab c.png");
        assert_eq!(nome_png("??"), "desenho.png");
    }

    #[test]
    fn imagem_colada_em_outra_pagina_leva_o_arquivo() {
        let t = tmp();
        std::fs::create_dir_all(&t.0).unwrap();
        let origem = t.0.join("a.png");
        // o `renderer()` inicia o COM neste teste
        drop(renderer());
        let mut r = Renderer::new(8, 8, 1.0, "Segoe UI").unwrap();
        r.begin();
        r.save_png(origem.to_str().unwrap()).unwrap();
        let mut d = Doc::novo(t.0.join("paginas"), renderer());
        d.nova_pagina(Tipo::Desenho);
        d.inserir_imagem(&origem).unwrap();
        let copia = d.texto_selecionado();
        assert!(d.salvar());
        d.nova_pagina(Tipo::Desenho);
        assert!(d.colar(&copia));
        let nome = quadro(&mut d).formas[0].arquivo.clone();
        assert!(armazem::pasta_imagens(&d.dir, &d.paginas[d.v.atual].id).join(nome).is_file());
    }

    #[test]
    fn troca_entre_texto_e_desenho() {
        let t = tmp();
        let mut d = Doc::novo(t.0.clone(), renderer());
        escrever(&mut d, "texto");
        d.nova_pagina(Tipo::Desenho);
        riscar(&mut d);
        d.abrir_pagina(0);
        assert_eq!((d.ed().texto(0), d.paginas.len()), ("texto", 2));
        d.abrir_pagina(1);
        assert_eq!(formas(&d), 1);
        // a nova vazia muda de tipo nos dois sentidos e, abandonada, some
        d.nova_pagina(Tipo::Desenho);
        d.nova_pagina(Tipo::Texto);
        assert_eq!((d.paginas.len(), d.paginas[2].tipo), (3, Tipo::Texto));
        d.nova_pagina(Tipo::Desenho);
        d.abrir_pagina(0);
        assert_eq!(d.paginas.len(), 2);
        let tipos: Vec<Tipo> = armazem::listar(&t.0).iter().map(|p| p.tipo).collect();
        assert_eq!(tipos, [Tipo::Texto, Tipo::Desenho]);
    }

    #[test]
    fn excluir_duplicar_e_restaurar() {
        let t = tmp();
        let mut d = Doc::novo(t.0.clone(), renderer());
        escrever(&mut d, "um");
        d.nova_pagina(Tipo::Desenho);
        riscar(&mut d);
        d.nova_pagina(Tipo::Texto);
        escrever(&mut d, "tres");
        assert!(d.salvar());
        // duplicar abre a cópia logo abaixo
        d.duplicar(1);
        assert_eq!((d.paginas.len(), d.v.atual, d.paginas[2].tipo), (4, 2, Tipo::Desenho));
        assert_eq!(formas(&d), 1);
        assert_eq!(armazem::listar(&t.0).len(), 4);
        // excluir a aberta vai para a lixeira e abre a vizinha; não volta a ser gravada
        let apagada = d.paginas[2].id.clone();
        d.excluir(2);
        assert_eq!((d.paginas.len(), d.v.atual), (3, 2));
        assert!(d.salvar());
        assert_eq!(armazem::listar(&t.0).len(), 3);
        d.excluir(0);
        assert_eq!((d.paginas.len(), d.v.atual, formas(&d)), (2, 0, 1));
        assert_eq!(armazem::listar_lixeira(&t.0).len(), 2);
        // restaurar abre a página de volta
        d.restaurar(&apagada);
        assert_eq!((d.paginas.len(), d.paginas[d.v.atual].id.as_str()), (3, apagada.as_str()));
        assert_eq!(armazem::listar_lixeira(&t.0).len(), 1);
        // apagar todas deixa uma nova vazia
        while d.paginas.len() > 1 {
            d.excluir(0);
        }
        d.excluir(0);
        assert!(d.nova && d.vazia() && d.paginas.len() == 1);
        assert!(armazem::listar(&t.0).is_empty());
        assert_eq!(armazem::listar_lixeira(&t.0).len(), 4);
    }

    #[test]
    fn titulo_nao_cobre_a_barra_de_ferramentas() {
        for s in [1.0, 1.5] {
            for w in [400.0, 860.0, 1600.0] {
                let area = Rect::new(240.0 * s, 0.0, w * s, 700.0 * s);
                let barra = Rect::new(area.x + (area.w - 495.0 * s) / 2.0, 12.0 * s, 495.0 * s, 46.0 * s);
                let r = rect_titulo(area, s, &[(barra, AcaoQuadro::Painel)]).unwrap();
                assert!(r.w > 0.0 && r.x >= area.x && r.x + r.w <= area.x + area.w, "{r:?}");
                assert!(r.x + r.w <= barra.x || r.y >= barra.y + barra.h, "{r:?}");
            }
        }
    }

    #[test]
    fn altgr_nao_e_atalho() {
        // AltGr+Q chega como Ctrl+Alt
        assert_eq!(tecla(b'Q' as u16, true, true, false), None);
        assert_eq!(tecla(b'Z' as u16, true, true, false), None);
        assert_eq!(tecla(b'Z' as u16, true, false, false), Some(Comando::Desfazer));
        assert_eq!(tecla(b'Z' as u16, false, false, false), None);
        assert_eq!(tecla(b'Z' as u16, true, false, true), Some(Comando::Refazer));
        assert_eq!(tecla(b'Z' as u16, true, true, true), None);
        assert_eq!(tecla(ESQUERDA, true, false, true), Some(Comando::Mover(Mov::PalavraEsq, true)));
        assert_eq!(tecla(ENTER, false, false, false), Some(Comando::Enter));
        assert_eq!(tecla(ENTER, true, false, false), None);
        assert_eq!(tecla(ESC, false, false, false), None);
    }

    #[test]
    fn pagina_nova_so_vira_arquivo_com_texto() {
        let t = tmp();
        let mut d = Doc::novo(t.0.clone(), renderer());
        // controles não entram nem sujam, e Enter/apagar em página vazia não criam arquivo
        for u in [0x08, 0x0D, 0x0A, 0x09, 0x1B, 0x16, 0x7F] {
            assert!(!d.digitar(u));
        }
        d.executar(Comando::ApagarAtras);
        assert!(d.salvar() && !t.0.exists());
        d.nova_pagina(Tipo::Texto);
        assert_eq!(d.paginas.len(), 1);

        // emoji em duas metades; a metade solta é ignorada
        escrever(&mut d, "ação 😀");
        assert!(!d.digitar(0xDE00));
        d.executar(Comando::Enter);
        escrever(&mut d, "corpo");
        assert!(d.salvar() && !d.suja);
        assert_eq!(armazem::listar(&t.0), vec![d.ed().pagina.clone()]);

        // outra nova, abandonada vazia, some da lista e não vira arquivo
        d.nova_pagina(Tipo::Texto);
        assert_eq!((d.paginas.len(), d.v.atual), (2, 1));
        d.abrir_pagina(0);
        assert_eq!((d.paginas.len(), d.v.atual, d.ed().texto(0)), (1, 0, "ação 😀"));
        d.abrir_pagina(7);

        // com texto, entra no índice depois da primeira e reabre
        d.nova_pagina(Tipo::Texto);
        escrever(&mut d, "dois");
        d.abrir_pagina(0);
        let d2 = Doc::novo(t.0.clone(), renderer());
        let titulos: Vec<&str> = d2.paginas.iter().map(|p| p.titulo.as_str()).collect();
        assert_eq!(titulos, ["ação 😀", "dois"]);
        assert_eq!(d2.ed().texto(1), "corpo");
        assert!(!d2.nova);
    }

    #[test]
    fn falha_ao_gravar_mantem_suja_e_nao_troca_de_pagina() {
        let t = tmp();
        // um arquivo no lugar da pasta: gravar falha
        std::fs::write(&t.0, "x").unwrap();
        let mut d = Doc::novo(t.0.clone(), renderer());
        escrever(&mut d, "não perder");
        assert!(!d.salvar() && d.suja);
        d.nova_pagina(Tipo::Texto);
        assert_eq!((d.paginas.len(), d.ed().texto(0)), (1, "não perder"));
        std::fs::remove_file(&t.0).unwrap();
        assert!(d.salvar() && !d.suja);
        assert_eq!(armazem::listar(&t.0)[0].titulo, "não perder");
    }

    /// Cursor no começo do bloco `linha` da aberta.
    fn ir_a(d: &mut Doc, linha: usize) {
        let Aberta::Texto(ed) = &mut d.aberta else { panic!("é um desenho") };
        ed.ir_para(Pos { linha, car: 0 }, false);
    }

    /// Digita `/pag` e escolhe o item, como no menu.
    fn escolher_pagina(d: &mut Doc) {
        escrever(d, "/pag");
        assert_eq!(d.v.menu_itens(d.ed()), Some(vec![TipoBloco::Pagina]));
        assert!(d.escolher_menu(None));
    }

    #[test]
    fn subpagina_cria_aninha_exclui_junto_e_restaura() {
        let t = tmp();
        let mut d = Doc::novo(t.0.clone(), renderer());
        let raiz = d.paginas[0].id.clone();
        ir_a(&mut d, 1);
        // uma página só com o link não é "vazia": grava a raiz e abre a subpágina
        escolher_pagina(&mut d);
        assert!(d.trocou && d.paginas.len() == 2 && d.v.atual == 1 && !d.nova);
        let sub = d.paginas[1].id.clone();
        assert_eq!(d.paginas[1].pai.as_deref(), Some(raiz.as_str()));
        assert_eq!(armazem::listar(&t.0).len(), 2);
        // dentro dela, outra
        escrever(&mut d, "filha");
        ir_a(&mut d, 1);
        escolher_pagina(&mut d);
        assert_eq!((d.paginas.len(), d.v.atual), (3, 2));
        assert_eq!(d.paginas[2].pai.as_deref(), Some(sub.as_str()));
        d.abrir_pagina(0);
        assert_eq!((d.ed().tipo(1), d.ed().dado(1)), (TipoBloco::Pagina, sub.as_str()));
        // a barra mostra as três aninhadas, e a aberta nunca fica escondida
        let linhas = bu::arvore(&d.paginas, &d.v.recolhidas);
        assert_eq!(linhas, [(0, 0, true), (1, 1, true), (2, 2, false)]);
        d.v.recolhidas.insert(raiz.clone());
        d.abrir_pagina(2);
        assert!(d.v.recolhidas.is_empty());
        // apagar só o bloco não apaga a subpágina
        d.abrir_pagina(0);
        let Aberta::Texto(ed) = &mut d.aberta else { unreachable!() };
        ed.apagar_bloco(1);
        d.suja = true;
        assert!(d.salvar());
        assert_eq!(armazem::listar(&t.0).len(), 3);
        // excluir a raiz leva as duas subpáginas para a lixeira
        d.excluir(0);
        assert!(d.nova && d.paginas.len() == 1);
        assert!(armazem::listar(&t.0).is_empty());
        assert_eq!(armazem::listar_lixeira(&t.0).len(), 3);
        // restaurar traz tudo de volta, aninhado
        d.restaurar(&raiz);
        assert_eq!(d.paginas.len(), 3);
        assert_eq!(armazem::listar(&t.0).len(), 3);
        assert!(armazem::listar_lixeira(&t.0).is_empty());
        let linhas = bu::arvore(&d.paginas, &d.v.recolhidas);
        assert_eq!(linhas.iter().map(|l| l.1).collect::<Vec<_>>(), [0, 1, 2]);
    }

    /// Quatro páginas gravadas: a (texto), b dentro de a, c dentro de b, d (desenho).
    fn familia(t: &Tmp) -> Doc {
        let link = |id: &str| crate::paginas::modelo::Bloco { tipo: TipoBloco::Pagina, dado: id.into(), ..Default::default() };
        let texto = |s: &str| crate::paginas::modelo::Bloco { texto: s.into(), ..Default::default() };
        let pg = |id: &str, pai: Option<&str>, blocos| Pagina { id: id.into(), titulo: id.into(), pai: pai.map(Into::into), blocos, ..Default::default() };
        let filho = crate::paginas::modelo::Bloco { nivel: 1, ..texto("recuado") };
        for p in [
            pg("a", None, vec![texto("antes"), link("b"), filho, texto("depois")]),
            pg("b", Some("a"), vec![link("c")]),
            pg("c", Some("b"), vec![texto("fim")]),
            Pagina { tipo: Tipo::Desenho, ..pg("d", None, Vec::new()) },
        ] {
            armazem::salvar(&t.0, &p).unwrap();
        }
        armazem::salvar_indice(&t.0, &["a", "b", "c", "d"].map(String::from)).unwrap();
        Doc::novo(t.0.clone(), renderer())
    }

    /// (id, pai, links, textos) do que está no disco.
    fn no_disco(t: &Tmp, id: &str) -> (Option<String>, Vec<String>, Vec<String>) {
        let p = armazem::listar(&t.0).into_iter().find(|p| p.id == id).unwrap();
        let links = p.blocos.iter().filter(|b| b.tipo == TipoBloco::Pagina).map(|b| b.dado.clone()).collect();
        (p.pai, links, p.blocos.iter().filter(|b| !b.texto.is_empty()).map(|b| b.texto.clone()).collect())
    }

    #[test]
    fn mover_pagina_leva_filhas_links_e_grava() {
        let t = tmp();
        let mut d = familia(&t);
        // ciclos, ela mesma e o lugar onde já está
        for (i, alvo) in [(0, Soltar::Dentro(0)), (0, Soltar::Dentro(1)), (0, Soltar::Dentro(2)), (1, Soltar::Dentro(0)), (0, Soltar::Raiz), (0, Soltar::Dentro(9)), (9, Soltar::Raiz)] {
            assert!(!d.mover_pagina(i, alvo), "{i} {alvo:?}");
        }
        // b (com c) sai de a, que está aberta: o link some, o resto do texto fica
        ir_a(&mut d, 4);
        assert!(d.mover_pagina(1, Soltar::Raiz));
        assert_eq!(no_disco(&t, "a"), (None, vec![], vec!["antes".into(), "recuado".into(), "depois".into()]));
        assert_eq!((d.ed().cursor.linha, d.ed().texto(3)), (3, "depois"));
        assert_eq!(no_disco(&t, "b").0, None);
        assert_eq!(bu::arvore(&d.paginas, &d.v.recolhidas).iter().map(|l| (l.0, l.1)).collect::<Vec<_>>(), [(0, 0), (1, 0), (2, 1), (3, 0)]);
        // o Ctrl+Z desfaz o texto da mãe, mas não traz o link de volta
        escrever(&mut d, "y");
        d.executar(Comando::Desfazer);
        d.executar(Comando::Desfazer);
        d.suja = true;
        assert!(d.salvar());
        assert_eq!(no_disco(&t, "a"), (None, vec![], vec!["antes".into(), "recuado".into(), "depois".into()]));
        // de volta: um link só, no fim
        assert!(d.mover_pagina(1, Soltar::Dentro(0)));
        assert_eq!(no_disco(&t, "a").1, ["b"]);
        assert_eq!(no_disco(&t, "b"), (Some("a".into()), vec!["c".into()], vec![]));
        // a aberta muda de lugar e um desfazer dela não traz o pai antigo de volta
        d.abrir_pagina(2);
        ir_a(&mut d, 1);
        escrever(&mut d, "x");
        assert!(d.mover_pagina(2, Soltar::Dentro(0)));
        d.executar(Comando::Desfazer);
        d.suja = true;
        assert!(d.salvar());
        assert_eq!(no_disco(&t, "c"), (Some("a".into()), vec![], vec!["fim".into()]));
        assert_eq!((no_disco(&t, "a").1, no_disco(&t, "b").1), (vec!["b".into(), "c".into()], vec![]));
        // desenho como mãe: sem link, só o pai
        assert!(d.mover_pagina(1, Soltar::Dentro(3)));
        assert_eq!((no_disco(&t, "b").0.as_deref(), no_disco(&t, "a").1), (Some("d"), vec!["c".to_string()]));
        // relido do disco, está tudo igual
        assert_eq!(armazem::listar(&t.0).iter().map(|p| p.pai.clone()).collect::<Vec<_>>(), d.paginas.iter().map(|p| p.pai.clone()).collect::<Vec<_>>());
    }

    #[test]
    fn mover_e_adicionar_com_a_pagina_ainda_sem_arquivo_ou_sem_gravar() {
        let t = tmp();
        let mut d = familia(&t);
        // uma vazia recém-criada passa a existir quando ganha um pai ou uma filha
        d.nova_pagina(Tipo::Desenho);
        assert!(d.nova && d.mover_pagina(0, Soltar::Dentro(4)) && !d.nova);
        d.abrir_pagina(0);
        assert_eq!((d.paginas.len(), armazem::listar(&t.0).len()), (5, 5));
        // adicionar pelo menu: link na mãe, filha aberta e gravada
        d.adicionar_subpagina(1);
        let sub = d.paginas[5].id.clone();
        assert_eq!((d.v.atual, no_disco(&t, &sub).0.as_deref()), (5, Some("b")));
        assert_eq!(no_disco(&t, "b").1, ["c".to_string(), sub]);
        // o disco recusa: nada muda na lista
        let trava = t.0.join("c.json.tmp");
        std::fs::create_dir(&trava).unwrap();
        assert!(!d.mover_pagina(2, Soltar::Raiz));
        assert_eq!((d.paginas[2].pai.as_deref(), no_disco(&t, "b").1.len()), (Some("b"), 2));
        std::fs::remove_dir(&trava).unwrap();
    }

    #[test]
    fn arrastar_na_barra_move_e_clique_simples_abre() {
        let t = tmp();
        let mut e = Estado::novo(familia(&t), Pal::papel());
        let m = Mods::default();
        let meio = |e: &mut Estado, a: Acao| {
            e.desenhar();
            e.d.r.end_pixels();
            let rc = e.hits.iter().find(|h| h.1 == a).unwrap().0;
            (rc.x + rc.w / 2.0, rc.y + rc.h / 2.0)
        };
        // clique com a mão tremendo um pouco: só abre, e só ao soltar
        let (x, y) = meio(&mut e, Acao::Pagina(1));
        assert_eq!(e.apertar(x, y, m, false), Clique::Capturar);
        e.mexer(x + 2.0, y + 2.0, m);
        assert!(e.d.v.atual == 0 && e.d.v.arrasto_pag.is_none());
        assert!(e.soltar(false, x + 2.0, y + 2.0, m));
        assert_eq!((e.d.v.atual, e.d.paginas[1].pai.as_deref()), (1, Some("a")));
        // c para dentro do desenho, com o alvo realçado; a página aberta não muda
        let ((x, y), (x2, y2)) = (meio(&mut e, Acao::Pagina(2)), meio(&mut e, Acao::Pagina(3)));
        e.apertar(x, y, m, false);
        e.mexer(x2, y2, m);
        assert_eq!(e.d.v.arrasto_pag.as_ref().unwrap().alvo, Some(Soltar::Dentro(3)));
        e.soltar(false, x2, y2, m);
        assert_eq!((e.d.v.atual, e.d.paginas[2].pai.as_deref()), (1, Some("d")));
        // Esc desiste; soltar no vazio da lista ou no "Tirar de dentro" volta para a raiz
        let ((x, y), nova) = (meio(&mut e, Acao::Pagina(2)), meio(&mut e, Acao::Nova));
        for (fim, esc, pai) in [(nova, true, Some("d")), ((600.0, 300.0), false, Some("d")), ((100.0, 400.0), false, None)] {
            e.apertar(x, y, m, false);
            e.mexer(fim.0, fim.1, m);
            if esc {
                e.teclar(ESC, m, false);
            }
            e.soltar(false, fim.0, fim.1, m);
            assert_eq!((e.d.paginas[2].pai.as_deref(), e.d.v.arrasto_pag.is_some()), (pai, false), "{fim:?}");
        }
        let (x, y) = meio(&mut e, Acao::Pagina(1));
        e.apertar(x, y, m, false);
        e.mexer(nova.0, nova.1, m);
        e.soltar(false, nova.0, nova.1, m);
        assert_eq!(e.d.paginas[1].pai, None);
    }

    #[test]
    fn tab_recua_shift_tab_desrecua_e_desfazer_volta_um_passo() {
        let t = tmp();
        let mut d = Doc::novo(t.0.clone(), renderer());
        ir_a(&mut d, 1);
        escrever(&mut d, "a");
        d.executar(Comando::Enter);
        escrever(&mut d, "b");
        assert_eq!(tecla(TAB, false, false, false), Some(Comando::Recuar(false)));
        assert_eq!(tecla(TAB, false, false, true), Some(Comando::Recuar(true)));
        assert!(d.executar(Comando::Recuar(false)));
        assert_eq!(d.ed().nivel(2), 1);
        // o primeiro bloco e o que já está no máximo não recuam
        assert!(!d.executar(Comando::Recuar(false)));
        assert!(d.executar(Comando::Recuar(true)));
        assert_eq!(d.ed().nivel(2), 0);
        assert!(!d.executar(Comando::Recuar(true)));
        d.executar(Comando::Recuar(false));
        d.executar(Comando::Desfazer);
        assert_eq!((d.ed().nivel(2), d.ed().texto(2)), (0, "b"));
    }

    #[test]
    fn alternar_fechado_esconde_filhos_do_cursor_e_das_setas() {
        let t = tmp();
        let mut d = Doc::novo(t.0.clone(), renderer());
        let Aberta::Texto(ed) = &mut d.aberta else { unreachable!() };
        ed.ir_para(Pos { linha: 1, car: 0 }, false);
        ed.inserir("pai\nfilho\nirmão");
        ed.definir_tipo(1, TipoBloco::Alternar);
        ed.ir_para(Pos { linha: 2, car: 0 }, false);
        assert!(ed.recuar(2));
        ed.alternar_aberto(1); // abre
        ed.ir_para(Pos { linha: 2, car: 2 }, false);
        // fechar com o cursor no filho leva o cursor para o alternar
        d.alternar(1);
        assert!(!d.ed().aberto(1));
        assert_eq!(d.ed().cursor, Pos { linha: 1, car: 3 });
        assert_eq!(bu::visiveis(d.ed()), [true, true, false, true]);
        // seta para a direita no fim do alternar pula o filho; para a esquerda volta
        d.executar(Comando::Mover(Mov::Dir, false));
        assert_eq!(d.ed().cursor, Pos { linha: 3, car: 0 });
        d.executar(Comando::Mover(Mov::Esq, false));
        assert_eq!(d.ed().cursor, Pos { linha: 1, car: 3 });
        // para baixo também (pela vista)
        d.executar(Comando::Vertical { desce: true, shift: false });
        assert_eq!(d.ed().cursor.linha, 3);
        d.executar(Comando::Vertical { desce: false, shift: false });
        assert_eq!(d.ed().cursor.linha, 1);
        // clique na página não cai na linha escondida
        let Aberta::Texto(ed) = &d.aberta else { unreachable!() };
        let c = rect_cursor(&mut d.r, ed, &mut d.v, Pos { linha: 3, car: 0 }, false);
        let (x, y) = (c.x + 4.0, c.y + c.h / 2.0);
        assert_eq!(pos_em(&mut d.r, ed, &mut d.v, x, y).0.linha, 3);
    }

    #[test]
    fn menu_da_alca_fecha_ao_digitar_e_ao_trocar_de_pagina() {
        let t = tmp();
        let mut d = Doc::novo(t.0.clone(), renderer());
        let menu = Some(Acoes { linha: 1, x: 0.0, y: 0.0, virar: false });
        d.v.ui.acoes = menu;
        escrever(&mut d, "x");
        assert!(d.v.ui.acoes.is_none());
        d.v.ui.acoes = menu;
        d.mostrar(0);
        assert!(d.v.ui.acoes.is_none());
    }

    #[test]
    fn excluir_e_duplicar_param_se_a_gravacao_falhar() {
        let t = tmp();
        let mut d = Doc::novo(t.0.clone(), renderer());
        escrever(&mut d, "um");
        assert!(d.salvar());
        escrever(&mut d, " dois");
        // uma pasta no lugar do `.tmp`: a gravação falha, mas o json ainda poderia ser movido
        let tmp_json = t.0.join(format!("{}.json.tmp", d.paginas[0].id));
        std::fs::create_dir(&tmp_json).unwrap();
        d.excluir(0);
        d.duplicar(0);
        assert!(d.suja && d.paginas.len() == 1 && armazem::listar_lixeira(&t.0).is_empty());
        std::fs::remove_dir(&tmp_json).unwrap();
        d.excluir(0);
        assert_eq!(armazem::listar_lixeira(&t.0)[0].titulo, "um dois");
    }

    #[test]
    fn excluir_de_vez_so_confirma_em_ate_3s() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        assert!(confirmado(Some((1, t0)), 1, t0 + s(3)));
        assert!(!confirmado(Some((1, t0)), 1, t0 + s(4)));
        assert!(!confirmado(Some((1, t0)), 2, t0));
        assert!(!confirmado(None, 1, t0));
    }

    /// Arquivos como o Windows os grava: abrir, mexer, desfazer e salvar não muda um byte, em
    /// nenhum dos dois sistemas (a pasta pode ser sincronizada entre eles).
    #[test]
    fn formato_do_arquivo_e_o_mesmo_nos_dois_sistemas() {
        let texto = r#"{
  "id": "a",
  "titulo": "Ação 👍",
  "blocos": [
    {
      "texto": "corpo é \\ \"aspas\""
    },
    {
      "texto": "feito",
      "tipo": "Tarefa",
      "marcado": true,
      "nivel": 1
    },
    {
      "texto": "chamada",
      "tipo": "Chamada",
      "dado": "💡"
    }
  ],
  "tipo": "Texto"
}"#;
        let desenho = r#"{
  "id": "b",
  "titulo": "Mapa",
  "blocos": [],
  "tipo": "Desenho",
  "formas": [
    {
      "id": 1,
      "figura": "Nota",
      "pontos": [
        [
          208.3,
          160.0
        ],
        [
          368.0,
          240.75
        ]
      ],
      "cor": 1973790,
      "fundo": null,
      "espessura": 2.0,
      "texto": "Início",
      "rabisco": true,
      "arredondado": true,
      "traco": "Continuo",
      "opacidade": 1.0,
      "liga_a": null,
      "liga_b": null,
      "angulo": 0.1
    }
  ],
  "pai": "a"
}"#;
        let t = tmp();
        std::fs::create_dir_all(&t.0).unwrap();
        std::fs::write(t.0.join("a.json"), texto).unwrap();
        std::fs::write(t.0.join("b.json"), desenho).unwrap();
        let mut d = Doc::novo(t.0.clone(), renderer());
        for (i, arq, antes) in [(0, "a.json", texto), (1, "b.json", desenho)] {
            d.abrir_pagina(i);
            d.no_titulo = i == 1;
            escrever(&mut d, "x");
            assert!(d.salvar() && std::fs::read_to_string(t.0.join(arq)).unwrap() != antes);
            assert!(d.executar(Comando::Desfazer) && d.salvar());
            assert_eq!(std::fs::read_to_string(t.0.join(arq)).unwrap(), antes);
        }
    }
}
