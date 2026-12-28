//! Mouse e teclado da página de desenho, sem Win32.

use super::quadro::{caixa, de_texto, girar, Caixa, Figura, Forma, Ponto, Quadro, MARCA};
use super::quadro_desenho::{para_mundo, AcaoQuadro, Ferramenta, VistaQuadro, FERRAMENTAS};
use crate::render::Rect;

/// Tolerância do clique, em pixels lógicos de tela (dividir pelo zoom dá o mundo).
const CLIQUE: f32 = 6.0;
/// A que distância uma ponta de seta se prende, em pixels lógicos.
const PRENDER: f32 = 10.0;
/// Menos que isto, em pixels lógicos, é clique e não arrasto.
const ARRASTO: f32 = 3.0;
/// Quanto um passo da roda desloca a tela.
const RODA: f32 = 60.0;
const PASSO_ZOOM: f32 = 1.2;
/// Passo do giro com Shift.
const PASSO_GIRO: f32 = std::f32::consts::PI / 12.0;
const NOTA: Ponto = (160.0, 120.0);
const TEXTO: Ponto = (200.0, 30.0);

#[derive(Clone, Copy, Default)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Efeito {
    Nada,
    Redesenhar,
    Editou,
    EditarTexto(u64),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cursor {
    Seta,
    Cruz,
    Mao,
    MaoFechada,
    Mover,
    Ns,
    Lo,
    NeSo,
    NoSe,
    /// A barra de escrever.
    Texto,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Modo {
    #[default]
    Nada,
    Criar { id: u64, a: Ponto },
    Caneta { id: u64 },
    Mover { ultimo: Ponto },
    Alca { n: u8, caixa: Caixa, ini: Ponto },
    Ponta { id: u64, qual: u8 },
    /// `ini`: rumo do mouse no aperto; `base`: giro que a forma já tinha.
    Girar { centro: Ponto, ini: f32, base: f32 },
    Laco { a: Ponto },
    Borracha,
    Pan,
}

/// O gesto em andamento (arrasto, pan, laço).
#[derive(Default)]
pub struct Gesto {
    modo: Modo,
    /// Laço com Shift: o que já estava selecionado.
    marcadas: Vec<u64>,
    px0: Ponto,
    ultimo_px: Ponto,
    /// O mouse já saiu do lugar o bastante para não ser um clique.
    andou: bool,
    /// O arrasto já devolveu `Editou`.
    sujo: bool,
    espaco: bool,
    /// Sem arrasto: há o que mover sob o mouse.
    sob_forma: bool,
}

fn distancia(a: Ponto, b: Ponto) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// Dentro da moldura da seleção (a linha sozinha não tem moldura).
fn na_selecao(q: &Quadro, p: Ponto) -> bool {
    if let [id] = q.sel[..] {
        if q.formas.iter().any(|f| f.id == id && matches!(f.figura, Figura::Linha | Figura::Seta)) {
            return false;
        }
    }
    q.caixa_sel().is_some_and(|(a, b)| {
        let p = girar(p, ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0), -q.angulo_sel());
        p.0 >= a.0 && p.0 <= b.0 && p.1 >= a.1 && p.1 <= b.1
    })
}

fn rumo(de: Ponto, ate: Ponto) -> f32 {
    (ate.1 - de.1).atan2(ate.0 - de.0)
}

fn pontos_de(q: &Quadro, id: u64) -> usize {
    q.formas.iter().find(|f| f.id == id).map_or(0, |f| f.pontos.len())
}

/// Uma ação de um clique só: um passo de desfazer.
fn passo(q: &mut Quadro, op: impl FnOnce(&mut Quadro)) -> Efeito {
    let antes = q.formas.clone();
    q.comecar();
    op(q);
    q.terminar();
    if q.formas == antes {
        Efeito::Redesenhar
    } else {
        Efeito::Editou
    }
}

/// Muda o estilo das próximas formas e das selecionadas.
fn estilo(q: &mut Quadro, v: &mut VistaQuadro, mudar: impl Fn(&mut Forma)) -> Efeito {
    mudar(&mut v.estilo);
    passo(q, |q| q.formas.iter_mut().filter(|f| q.sel.contains(&f.id)).for_each(&mudar))
}

fn historico(mudou: bool) -> Efeito {
    if mudou {
        Efeito::Editou
    } else {
        Efeito::Nada
    }
}

fn escolher(q: &mut Quadro, v: &mut VistaQuadro, f: Ferramenta) -> Efeito {
    v.ferramenta = f;
    if f != Ferramenta::Selecionar {
        q.sel.clear();
    }
    Efeito::Redesenhar
}

/// Depois de criar: sem travar, volta a selecionar com a forma nova marcada.
fn voltar(q: &mut Quadro, v: &mut VistaQuadro, id: u64) {
    if !v.travada {
        v.ferramenta = Ferramenta::Selecionar;
        q.sel = vec![id];
    }
}

fn zoom_no_meio(v: &mut VistaQuadro, area: Rect, s: f32, fator: f32) -> Efeito {
    v.camera.zoom_em((area.w / 2.0 / s, area.h / 2.0 / s), fator);
    Efeito::Redesenhar
}

/// A alça `n` gira junto com a forma: cada 45 graus empurra o cursor uma alça adiante.
fn cursor_da_alca(n: u8, giro: f32) -> Cursor {
    let passos = (giro / (std::f32::consts::PI / 4.0)).round() as i32;
    match (n as i32 + passos).rem_euclid(8) % 4 {
        0 => Cursor::NoSe,
        1 => Cursor::Ns,
        2 => Cursor::NeSo,
        _ => Cursor::Lo,
    }
}

impl Gesto {
    #[allow(clippy::too_many_arguments)]
    pub fn apertar(&mut self, q: &mut Quadro, v: &mut VistaQuadro, a: AcaoQuadro, px: Ponto, area: Rect, s: f32, m: Mods, duplo: bool) -> Efeito {
        // um soltar perdido não deixa o gesto anterior aberto
        self.fechar(q, v);
        (self.px0, self.ultimo_px, self.andou, self.sujo) = (px, px, false, false);
        let na_tela = matches!(a, AcaoQuadro::Alca(_) | AcaoQuadro::Girar | AcaoQuadro::Ponta(_) | AcaoQuadro::Quadro);
        if na_tela {
            v.hover = None;
            if self.espaco || v.ferramenta == Ferramenta::Mao {
                self.modo = Modo::Pan;
                return Efeito::Redesenhar;
            }
        }
        let p = para_mundo(v.camera, area, s, px);
        match a {
            AcaoQuadro::Travar => {
                v.travada = !v.travada;
                Efeito::Redesenhar
            }
            AcaoQuadro::Ferramenta(f) => escolher(q, v, f),
            AcaoQuadro::Cor(c) => estilo(q, v, |f| f.cor = c),
            AcaoQuadro::Fundo(c) => estilo(q, v, |f| f.fundo = c),
            AcaoQuadro::Espessura(e) => estilo(q, v, |f| f.espessura = e),
            AcaoQuadro::Traco(t) => estilo(q, v, |f| f.traco = t),
            AcaoQuadro::Rabisco(b) => estilo(q, v, |f| f.rabisco = b),
            AcaoQuadro::Cantos(b) => estilo(q, v, |f| f.arredondado = b),
            AcaoQuadro::Opacidade(o) => estilo(q, v, |f| f.opacidade = o),
            AcaoQuadro::Subir(tudo) => passo(q, |q| q.subir(tudo)),
            AcaoQuadro::Descer(tudo) => passo(q, |q| q.descer(tudo)),
            AcaoQuadro::ZoomMenos => zoom_no_meio(v, area, s, 1.0 / PASSO_ZOOM),
            AcaoQuadro::ZoomZero => zoom_no_meio(v, area, s, 1.0 / v.camera.zoom),
            AcaoQuadro::ZoomMais => zoom_no_meio(v, area, s, PASSO_ZOOM),
            AcaoQuadro::Desfazer => historico(q.desfazer()),
            AcaoQuadro::Refazer => historico(q.refazer()),
            AcaoQuadro::Alca(n) => {
                let Some(caixa) = q.caixa_sel() else { return Efeito::Nada };
                q.comecar();
                self.modo = Modo::Alca { n, caixa, ini: p };
                Efeito::Redesenhar
            }
            AcaoQuadro::Girar => {
                let Some((a, b)) = q.caixa_sel() else { return Efeito::Nada };
                let centro = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
                let base = q.angulo_sel();
                q.comecar();
                self.modo = Modo::Girar { centro, ini: rumo(centro, p), base };
                Efeito::Redesenhar
            }
            AcaoQuadro::Ponta(qual) => {
                let [id] = q.sel[..] else { return Efeito::Nada };
                q.comecar();
                self.modo = Modo::Ponta { id, qual };
                Efeito::Redesenhar
            }
            AcaoQuadro::Painel => Efeito::Nada,
            AcaoQuadro::Duplicar => passo(q, Quadro::duplicar_sel),
            AcaoQuadro::Agrupar => passo(q, Quadro::agrupar),
            AcaoQuadro::Desagrupar => passo(q, Quadro::desagrupar),
            AcaoQuadro::Alinhar(modo) => passo(q, |q| q.alinhar(modo)),
            AcaoQuadro::Exportar | AcaoQuadro::Imagem => Efeito::Nada,
            AcaoQuadro::Quadro => self.no_quadro(q, v, p, area, s, m, duplo),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn no_quadro(&mut self, q: &mut Quadro, v: &mut VistaQuadro, p: Ponto, area: Rect, s: f32, m: Mods, duplo: bool) -> Efeito {
        let figura = match v.ferramenta {
            Ferramenta::Mao => {
                self.modo = Modo::Pan;
                return Efeito::Redesenhar;
            }
            Ferramenta::Selecionar => return self.selecionar(q, v, p, m, duplo),
            Ferramenta::Borracha => {
                q.comecar();
                self.modo = Modo::Borracha;
                let efeito = self.apagar(q, v, self.px0, area, s);
                self.sujo = efeito == Efeito::Editou;
                return if self.sujo { efeito } else { Efeito::Redesenhar };
            }
            Ferramenta::Retangulo => Figura::Retangulo,
            Ferramenta::Losango => Figura::Losango,
            Ferramenta::Elipse => Figura::Elipse,
            Ferramenta::Seta => Figura::Seta,
            Ferramenta::Linha => Figura::Linha,
            Ferramenta::Caneta => Figura::Caneta,
            Ferramenta::Texto => Figura::Texto,
            Ferramenta::Nota => Figura::Nota,
        };
        // a ferramenta Texto sobre uma forma de caixa escreve nela, sem criar outra
        if figura == Figura::Texto {
            if let Some(id) = q.sobre(p, CLIQUE / v.camera.zoom) {
                voltar(q, v, id);
                q.sel = vec![id];
                return if q.e_imagem(id) { Efeito::Redesenhar } else { Efeito::EditarTexto(id) };
            }
        }
        q.comecar();
        q.sel.clear();
        let pontos = if figura == Figura::Caneta { vec![p] } else { vec![p, p] };
        let id = q.criar(&Forma { figura, pontos, ..v.estilo.clone() });
        self.modo = if figura == Figura::Caneta { Modo::Caneta { id } } else { Modo::Criar { id, a: p } };
        Efeito::Redesenhar
    }

    fn selecionar(&mut self, q: &mut Quadro, v: &mut VistaQuadro, p: Ponto, m: Mods, duplo: bool) -> Efeito {
        let tol = CLIQUE / v.camera.zoom;
        if duplo && !m.shift {
            if let Some(id) = q.sobre(p, tol).filter(|&id| !q.e_imagem(id)) {
                q.sel = vec![id];
                return Efeito::EditarTexto(id);
            }
            if q.em(p, tol).is_none() {
                let (a, b) = ((p.0 - TEXTO.0 / 2.0, p.1 - TEXTO.1 / 2.0), (p.0 + TEXTO.0 / 2.0, p.1 + TEXTO.1 / 2.0));
                // o passo fica aberto: quem edita o texto é que fecha (criar e escrever é um só)
                q.comecar();
                let id = q.criar(&Forma { figura: Figura::Texto, pontos: vec![a, b], ..v.estilo.clone() });
                q.sel = vec![id];
                return Efeito::EditarTexto(id);
            }
        }
        match q.em(p, tol) {
            Some(id) if m.shift && q.sel.contains(&id) => {
                let grupo = q.membros(id);
                q.sel.retain(|x| !grupo.contains(x));
                return Efeito::Redesenhar;
            }
            Some(id) if m.shift => {
                q.sel.push(id);
                q.completar_grupos();
            }
            Some(id) => {
                if !q.sel.contains(&id) {
                    q.sel = vec![id];
                }
                q.completar_grupos();
            }
            None if !m.shift && na_selecao(q, p) => {}
            None => {
                self.marcadas = if m.shift { q.sel.clone() } else { Vec::new() };
                q.sel.clone_from(&self.marcadas);
                v.laco = Some((p, p));
                self.modo = Modo::Laco { a: p };
                return Efeito::Redesenhar;
            }
        }
        q.comecar();
        self.modo = Modo::Mover { ultimo: p };
        Efeito::Redesenhar
    }

    /// Apaga tudo que o mouse cruzou desde `ultimo_px` (`de_px`) até aqui.
    fn apagar(&mut self, q: &mut Quadro, v: &VistaQuadro, de_px: Ponto, area: Rect, s: f32) -> Efeito {
        let tol = CLIQUE / v.camera.zoom;
        let (a, b) = (para_mundo(v.camera, area, s, de_px), para_mundo(v.camera, area, s, self.ultimo_px));
        let n = ((distancia(a, b) / tol).ceil() as usize).clamp(1, 512);
        let antes = q.formas.len();
        for i in 0..=n {
            let t = i as f32 / n as f32;
            let p = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            while let Some(id) = q.em(p, tol) {
                // por `apagar_sel`, que também solta as setas presas
                let mut sel = std::mem::replace(&mut q.sel, vec![id]);
                q.apagar_sel();
                sel.retain(|&x| x != id);
                q.sel = sel;
            }
        }
        if q.formas.len() == antes {
            Efeito::Nada
        } else {
            Efeito::Editou
        }
    }

    pub fn mexer(&mut self, q: &mut Quadro, v: &mut VistaQuadro, px: Ponto, area: Rect, s: f32, m: Mods) -> Efeito {
        let p = para_mundo(v.camera, area, s, px);
        let de_px = std::mem::replace(&mut self.ultimo_px, px);
        self.andou |= distancia(px, self.px0) > ARRASTO * s;
        let efeito = match self.modo {
            Modo::Nada => {
                self.sob_forma = q.em(p, CLIQUE / v.camera.zoom).is_some() || na_selecao(q, p);
                Efeito::Nada
            }
            Modo::Criar { id, a } if self.andou => {
                q.esticar(id, a, p, m.shift);
                Efeito::Editou
            }
            Modo::Caneta { id } => {
                let antes = pontos_de(q, id);
                q.acrescentar_ponto(id, p);
                if pontos_de(q, id) == antes {
                    Efeito::Nada
                } else {
                    Efeito::Editou
                }
            }
            Modo::Mover { ultimo } if self.andou && p != ultimo => {
                q.mover_sel(p.0 - ultimo.0, p.1 - ultimo.1);
                self.modo = Modo::Mover { ultimo: p };
                Efeito::Editou
            }
            Modo::Alca { n, caixa, ini } if self.andou => {
                // Shift mantém a proporção só pelos cantos (as alças pares)
                q.arrastar_alca(n, caixa, (p.0 - ini.0, p.1 - ini.1), m.shift && n % 2 == 0);
                Efeito::Editou
            }
            Modo::Girar { centro, ini, base } if self.andou => {
                let mut angulo = rumo(centro, p) - ini;
                if m.shift {
                    // forma sozinha: trava o giro final; várias (base 0): o do arrasto
                    angulo = ((base + angulo) / PASSO_GIRO).round() * PASSO_GIRO - base;
                }
                q.girar_sel(centro, angulo);
                Efeito::Editou
            }
            Modo::Ponta { id, qual } if self.andou => {
                q.mover_ponta(id, qual, p, m.shift);
                Efeito::Editou
            }
            Modo::Laco { a } => {
                q.marcar_area(a, p);
                for &id in &self.marcadas {
                    if !q.sel.contains(&id) {
                        q.sel.push(id);
                    }
                }
                v.laco = Some((a, p));
                Efeito::Redesenhar
            }
            Modo::Borracha => self.apagar(q, v, de_px, area, s),
            Modo::Pan => {
                let k = s * v.camera.zoom;
                v.camera.origem.0 -= (px.0 - de_px.0) / k;
                v.camera.origem.1 -= (px.1 - de_px.1) / k;
                Efeito::Redesenhar
            }
            Modo::Criar { .. } | Modo::Mover { .. } | Modo::Alca { .. } | Modo::Ponta { .. } | Modo::Girar { .. } => Efeito::Nada,
        };
        self.sujo |= efeito == Efeito::Editou;
        efeito
    }

    pub fn soltar(&mut self, q: &mut Quadro, v: &mut VistaQuadro, px: Ponto, area: Rect, s: f32, m: Mods) -> Efeito {
        if self.modo == Modo::Nada {
            return Efeito::Nada;
        }
        self.mexer(q, v, px, area, s, m);
        let mut efeito = if self.sujo { Efeito::Editou } else { Efeito::Redesenhar };
        match std::mem::take(&mut self.modo) {
            Modo::Criar { id, a } => efeito = self.fim_da_criacao(q, v, id, a, s),
            Modo::Caneta { id } => {
                if pontos_de(q, id) < 2 {
                    q.formas.retain(|f| f.id != id);
                }
            }
            Modo::Ponta { id, .. } if self.andou => q.ligar_tol(id, PRENDER / v.camera.zoom),
            Modo::Laco { .. } => v.laco = None,
            Modo::Nada | Modo::Mover { .. } | Modo::Alca { .. } | Modo::Ponta { .. } | Modo::Girar { .. } | Modo::Borracha | Modo::Pan => {}
        }
        // quem abre o texto deixa o passo aberto até o fim da digitação
        if !matches!(efeito, Efeito::EditarTexto(_)) {
            q.terminar();
        }
        efeito
    }

    fn fim_da_criacao(&mut self, q: &mut Quadro, v: &mut VistaQuadro, id: u64, a: Ponto, s: f32) -> Efeito {
        let zoom = v.camera.zoom;
        let Some(f) = q.formas.iter().find(|f| f.id == id) else { return Efeito::Redesenhar };
        let figura = f.figura;
        let (min, max) = caixa(f);
        let escrita = matches!(figura, Figura::Texto | Figura::Nota);
        if escrita {
            if (max.0 - min.0) * zoom < ARRASTO || (max.1 - min.1) * zoom < ARRASTO {
                let (w, h) = if figura == Figura::Nota { NOTA } else { TEXTO };
                q.esticar(id, (a.0 - w / 2.0, a.1 - h / 2.0), (a.0 + w / 2.0, a.1 + h / 2.0), false);
            }
        } else if distancia(self.ultimo_px, self.px0) <= ARRASTO * s {
            q.formas.retain(|f| f.id != id);
            return if self.sujo { Efeito::Editou } else { Efeito::Redesenhar };
        }
        if matches!(figura, Figura::Linha | Figura::Seta) {
            q.ligar_tol(id, PRENDER / zoom);
        }
        voltar(q, v, id);
        if escrita {
            Efeito::EditarTexto(id)
        } else {
            Efeito::Editou
        }
    }

    /// Ctrl+V: as formas copiadas, ou um Texto com `texto` (que mede `medida` no mundo), sob
    /// o mouse se ele está no desenho, senão no meio da tela.
    #[allow(clippy::too_many_arguments)]
    pub fn colar(&mut self, q: &mut Quadro, v: &mut VistaQuadro, texto: &str, medida: Ponto, area: Rect, s: f32) -> Efeito {
        if self.modo != Modo::Nada {
            return Efeito::Nada;
        }
        let formas = if texto.trim_start().starts_with(MARCA) {
            de_texto(texto)
        } else {
            (!texto.trim().is_empty()).then(|| vec![Forma { figura: Figura::Texto, pontos: vec![(0.0, 0.0), medida], texto: texto.into(), ..v.estilo.clone() }])
        };
        let Some(formas) = formas else { return Efeito::Nada };
        let px = if v.hover == Some(AcaoQuadro::Quadro) { self.ultimo_px } else { (area.x + area.w / 2.0, area.y + area.h / 2.0) };
        let alvo = para_mundo(v.camera, area, s, px);
        v.ferramenta = Ferramenta::Selecionar;
        passo(q, |q| {
            let mut junto = Quadro::novo(formas);
            junto.sel = junto.formas.iter().map(|f| f.id).collect();
            let (a, b) = junto.caixa_sel().unwrap_or_default();
            q.inserir(junto.formas, (alvo.0 - (a.0 + b.0) / 2.0, alvo.1 - (a.1 + b.1) / 2.0));
        })
    }

    /// `solta`: WM_KEYUP.
    pub fn tecla(&mut self, q: &mut Quadro, v: &mut VistaQuadro, vk: u16, m: Mods, solta: bool) -> Efeito {
        const VOLTAR: u16 = 0x08;
        const ESC: u16 = 0x1B;
        const ESPACO: u16 = 0x20;
        const ESQUERDA: u16 = 0x25;
        const CIMA: u16 = 0x26;
        const DIREITA: u16 = 0x27;
        const BAIXO: u16 = 0x28;
        const DELETE: u16 = 0x2E;
        const A: u16 = b'A' as u16;
        const D: u16 = b'D' as u16;
        const G: u16 = b'G' as u16;
        const Q: u16 = b'Q' as u16;
        const Y: u16 = b'Y' as u16;
        const Z: u16 = b'Z' as u16;

        if vk == ESPACO {
            let mudou = self.espaco == solta;
            self.espaco = !solta;
            return if mudou { Efeito::Redesenhar } else { Efeito::Nada };
        }
        if solta {
            // a seta segurada vale um passo só; no meio de um arrasto o passo é dele
            if (ESQUERDA..=BAIXO).contains(&vk) && self.modo == Modo::Nada {
                q.terminar();
            }
            return Efeito::Nada;
        }
        if vk == ESC {
            let editou = self.modo != Modo::Nada && self.sujo;
            self.fechar(q, v);
            v.ferramenta = Ferramenta::Selecionar;
            q.sel.clear();
            return if editou { Efeito::Editou } else { Efeito::Redesenhar };
        }
        if self.modo != Modo::Nada {
            return Efeito::Nada;
        }
        if m.ctrl || m.alt {
            // ctrl+alt é o AltGr: não é atalho
            return match vk {
                _ if m.alt => Efeito::Nada,
                Z if !m.shift => historico(q.desfazer()),
                Z | Y => historico(q.refazer()),
                A => {
                    v.ferramenta = Ferramenta::Selecionar;
                    q.sel = q.formas.iter().map(|f| f.id).collect();
                    Efeito::Redesenhar
                }
                D => passo(q, Quadro::duplicar_sel),
                G if m.shift => passo(q, Quadro::desagrupar),
                G => passo(q, Quadro::agrupar),
                _ => Efeito::Nada,
            };
        }
        match vk {
            DELETE | VOLTAR => passo(q, Quadro::apagar_sel),
            ESQUERDA | CIMA | DIREITA | BAIXO => {
                if q.sel.is_empty() {
                    return Efeito::Nada;
                }
                let d = if m.shift { 10.0 } else { 1.0 } / v.camera.zoom;
                let (dx, dy) = match vk {
                    ESQUERDA => (-d, 0.0),
                    CIMA => (0.0, -d),
                    DIREITA => (d, 0.0),
                    _ => (0.0, d),
                };
                q.comecar();
                q.mover_sel(dx, dy);
                Efeito::Editou
            }
            Q => {
                v.travada = !v.travada;
                Efeito::Redesenhar
            }
            _ => match FERRAMENTAS.iter().find(|(_, letra, numero)| vk == *letra as u16 || numero.is_some_and(|n| vk == n as u16)) {
                Some(&(f, ..)) => escolher(q, v, f),
                None => Efeito::Nada,
            },
        }
    }

    /// `passos` positivo = para cima.
    #[allow(clippy::too_many_arguments)]
    pub fn roda(&mut self, _q: &mut Quadro, v: &mut VistaQuadro, px: Ponto, passos: f32, area: Rect, s: f32, m: Mods) -> Efeito {
        if !passos.is_finite() || passos == 0.0 {
            return Efeito::Nada;
        }
        if m.ctrl {
            v.camera.zoom_em(((px.0 - area.x) / s, (px.1 - area.y) / s), PASSO_ZOOM.powf(passos));
        } else {
            let d = passos * RODA / v.camera.zoom;
            if m.shift {
                v.camera.origem.0 -= d;
            } else {
                v.camera.origem.1 -= d;
            }
        }
        Efeito::Redesenhar
    }

    /// Quem passa a digitar não manda mais o KEYUP do espaço para cá.
    pub fn soltar_espaco(&mut self) {
        self.espaco = false;
    }

    /// Perdeu o foco ou a captura: fecha o gesto.
    pub fn cancelar(&mut self, q: &mut Quadro, v: &mut VistaQuadro) {
        self.fechar(q, v);
        // o KEYUP do espaço não chega sem o foco
        self.espaco = false;
    }

    /// Encerra o arrasto onde está; o que ainda não passou de um clique some.
    fn fechar(&mut self, q: &mut Quadro, v: &mut VistaQuadro) {
        match std::mem::take(&mut self.modo) {
            // um Texto interrompido no meio do arrasto não deixa uma caixa vazia invisível
            Modo::Criar { id, .. } if !self.andou || q.formas.iter().any(|f| f.id == id && f.figura == Figura::Texto) => q.formas.retain(|f| f.id != id),
            Modo::Caneta { id } if pontos_de(q, id) < 2 => q.formas.retain(|f| f.id != id),
            _ => {}
        }
        q.terminar();
        v.laco = None;
    }

    pub fn cursor(&self, v: &VistaQuadro, sob: Option<AcaoQuadro>) -> Cursor {
        match self.modo {
            Modo::Pan | Modo::Girar { .. } => Cursor::MaoFechada,
            Modo::Mover { .. } | Modo::Ponta { .. } => Cursor::Mover,
            Modo::Alca { n, .. } => cursor_da_alca(n, v.giro_sel),
            Modo::Criar { .. } | Modo::Caneta { .. } | Modo::Borracha => Cursor::Cruz,
            Modo::Laco { .. } => Cursor::Seta,
            Modo::Nada => {
                let mao = self.espaco || v.ferramenta == Ferramenta::Mao;
                match sob {
                    Some(AcaoQuadro::Alca(_) | AcaoQuadro::Ponta(_) | AcaoQuadro::Quadro) if mao => Cursor::Mao,
                    Some(AcaoQuadro::Girar) => Cursor::Mao,
                    Some(AcaoQuadro::Alca(n)) => cursor_da_alca(n, v.giro_sel),
                    Some(AcaoQuadro::Ponta(_)) => Cursor::Mover,
                    Some(AcaoQuadro::Quadro) if v.ferramenta != Ferramenta::Selecionar => Cursor::Cruz,
                    Some(AcaoQuadro::Quadro) if self.sob_forma => Cursor::Mover,
                    Some(
                        AcaoQuadro::Quadro
                        | AcaoQuadro::Travar
                        | AcaoQuadro::Ferramenta(_)
                        | AcaoQuadro::Cor(_)
                        | AcaoQuadro::Fundo(_)
                        | AcaoQuadro::Espessura(_)
                        | AcaoQuadro::Traco(_)
                        | AcaoQuadro::Rabisco(_)
                        | AcaoQuadro::Cantos(_)
                        | AcaoQuadro::Opacidade(_)
                        | AcaoQuadro::Subir(_)
                        | AcaoQuadro::Descer(_)
                        | AcaoQuadro::ZoomMenos
                        | AcaoQuadro::ZoomZero
                        | AcaoQuadro::ZoomMais
                        | AcaoQuadro::Desfazer
                        | AcaoQuadro::Refazer
                        | AcaoQuadro::Painel
                        | AcaoQuadro::Duplicar
                        | AcaoQuadro::Agrupar
                        | AcaoQuadro::Desagrupar
                        | AcaoQuadro::Alinhar(_)
                        | AcaoQuadro::Exportar
                        | AcaoQuadro::Imagem,
                    )
                    | None => Cursor::Seta,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paginas::quadro::Traco;

    const NADA: Mods = Mods { shift: false, ctrl: false, alt: false };
    const SHIFT: Mods = Mods { shift: true, ctrl: false, alt: false };
    const CTRL: Mods = Mods { shift: false, ctrl: true, alt: false };

    /// Escala 1, área na origem e zoom 1: pixel = mundo.
    struct T {
        g: Gesto,
        q: Quadro,
        v: VistaQuadro,
        area: Rect,
        s: f32,
    }

    impl T {
        fn novo() -> T {
            T { g: Gesto::default(), q: Quadro::novo(Vec::new()), v: VistaQuadro::default(), area: Rect::new(0.0, 0.0, 1000.0, 800.0), s: 1.0 }
        }

        fn acao(&mut self, a: AcaoQuadro, px: Ponto, m: Mods, duplo: bool) -> Efeito {
            self.g.apertar(&mut self.q, &mut self.v, a, px, self.area, self.s, m, duplo)
        }

        fn apertar(&mut self, px: Ponto, m: Mods) -> Efeito {
            self.acao(AcaoQuadro::Quadro, px, m, false)
        }

        fn mexer(&mut self, px: Ponto, m: Mods) -> Efeito {
            self.g.mexer(&mut self.q, &mut self.v, px, self.area, self.s, m)
        }

        fn soltar(&mut self, px: Ponto, m: Mods) -> Efeito {
            self.g.soltar(&mut self.q, &mut self.v, px, self.area, self.s, m)
        }

        fn arrastar(&mut self, de: Ponto, ate: Ponto, m: Mods) -> Efeito {
            self.apertar(de, m);
            self.mexer(ate, m);
            self.soltar(ate, m)
        }

        fn com(&mut self, f: Ferramenta, de: Ponto, ate: Ponto) -> Efeito {
            self.v.ferramenta = f;
            self.arrastar(de, ate, NADA)
        }

        fn tecla(&mut self, vk: u16, m: Mods) -> Efeito {
            self.g.tecla(&mut self.q, &mut self.v, vk, m, false)
        }

        fn soltar_tecla(&mut self, vk: u16) -> Efeito {
            self.g.tecla(&mut self.q, &mut self.v, vk, NADA, true)
        }

        fn pontos(&self, i: usize) -> Vec<Ponto> {
            self.q.formas[i].pontos.clone()
        }

        /// Duas formas, em (0,0)-(100,100) e (200,0)-(300,100), com histórico limpo.
        fn com_duas() -> T {
            let mut t = T::novo();
            for x in [0.0, 200.0] {
                let f = Forma { pontos: vec![(x, 0.0), (x + 100.0, 100.0)], ..Default::default() };
                t.q.criar(&f);
            }
            t
        }

        fn passos(&mut self) -> usize {
            let mut n = 0;
            while self.q.desfazer() {
                n += 1;
            }
            n
        }
    }

    #[test]
    fn criar_arrastando_volta_para_selecionar_salvo_travada() {
        let mut t = T::novo();
        t.v.estilo.cor = 0xE03131;
        assert_eq!(t.com(Ferramenta::Retangulo, (10.0, 10.0), (60.0, 40.0)), Efeito::Editou);
        assert_eq!(t.pontos(0), [(10.0, 10.0), (60.0, 40.0)]);
        assert_eq!((t.q.formas[0].figura, t.q.formas[0].cor), (Figura::Retangulo, 0xE03131));
        assert_eq!((t.v.ferramenta, t.q.sel.len()), (Ferramenta::Selecionar, 1));
        t.v.ferramenta = Ferramenta::Elipse;
        t.arrastar((100.0, 100.0), (140.0, 110.0), SHIFT);
        assert_eq!(t.pontos(1), [(100.0, 100.0), (140.0, 140.0)]);
        t.v.travada = true;
        t.com(Ferramenta::Losango, (200.0, 0.0), (250.0, 50.0));
        assert_eq!(t.v.ferramenta, Ferramenta::Losango);
        assert!(t.q.sel.is_empty());
        assert_eq!(t.passos(), 3);
    }

    #[test]
    fn clique_sem_arrasto_descarta_mas_nota_e_texto_nascem_prontos() {
        let mut t = T::novo();
        for f in [Ferramenta::Retangulo, Ferramenta::Losango, Ferramenta::Elipse, Ferramenta::Seta, Ferramenta::Linha, Ferramenta::Caneta] {
            assert_eq!(t.com(f, (10.0, 10.0), (11.0, 10.0)), Efeito::Redesenhar, "{f:?}");
            assert!(t.q.formas.is_empty() && t.v.ferramenta == f, "{f:?}");
        }
        assert_eq!(t.passos(), 0);
        let e = t.com(Ferramenta::Nota, (300.0, 300.0), (300.0, 300.0));
        assert_eq!(e, Efeito::EditarTexto(t.q.formas[0].id));
        assert_eq!(t.pontos(0), [(220.0, 240.0), (380.0, 360.0)]);
        assert_eq!(t.v.ferramenta, Ferramenta::Selecionar);
        let e = t.com(Ferramenta::Texto, (500.0, 500.0), (500.0, 500.0));
        assert_eq!(e, Efeito::EditarTexto(t.q.formas[1].id));
        assert_eq!(t.pontos(1), [(400.0, 485.0), (600.0, 515.0)]);
        // arrastada, a nota fica do tamanho do arrasto e também abre o texto
        let e = t.com(Ferramenta::Nota, (0.0, 0.0), (50.0, 70.0));
        assert_eq!(e, Efeito::EditarTexto(t.q.formas[2].id));
        assert_eq!(t.pontos(2), [(0.0, 0.0), (50.0, 70.0)]);
        assert_eq!(t.passos(), 3);
    }

    #[test]
    fn caneta_e_setas_que_se_prendem_no_soltar() {
        let mut t = T::com_duas();
        t.v.ferramenta = Ferramenta::Caneta;
        t.apertar((10.0, 200.0), NADA);
        assert_eq!(t.mexer((11.0, 200.0), NADA), Efeito::Nada);
        assert_eq!(t.mexer((20.0, 210.0), NADA), Efeito::Editou);
        assert_eq!(t.soltar((30.0, 200.0), NADA), Efeito::Editou);
        assert_eq!(t.pontos(2), [(10.0, 200.0), (20.0, 210.0), (30.0, 200.0)]);
        assert!(t.v.ferramenta == Ferramenta::Caneta && t.q.sel.is_empty(), "a caneta continua");
        t.com(Ferramenta::Seta, (50.0, 50.0), (250.0, 50.0));
        let s = &t.q.formas[3];
        assert_eq!((s.liga_a, s.liga_b), (Some(t.q.formas[0].id), Some(t.q.formas[1].id)));
        assert_eq!(s.pontos, [(104.0, 50.0), (196.0, 50.0)]);
        assert_eq!(t.passos(), 2);
    }

    #[test]
    fn selecionar_com_clique_shift_e_laco() {
        let mut t = T::com_duas();
        let (a, b) = (t.q.formas[0].id, t.q.formas[1].id);
        t.arrastar((0.0, 50.0), (0.0, 50.0), NADA);
        assert_eq!(t.q.sel, [a]);
        t.arrastar((200.0, 50.0), (200.0, 50.0), SHIFT);
        assert_eq!(t.q.sel, [a, b]);
        t.arrastar((0.0, 50.0), (0.0, 50.0), SHIFT);
        assert_eq!(t.q.sel, [b]);
        t.arrastar((500.0, 500.0), (500.0, 500.0), NADA);
        assert!(t.q.sel.is_empty());
        t.apertar((-10.0, -10.0), NADA);
        assert_eq!(t.mexer((310.0, 110.0), NADA), Efeito::Redesenhar);
        assert_eq!(t.v.laco, Some(((-10.0, -10.0), (310.0, 110.0))));
        t.soltar((310.0, 110.0), NADA);
        assert_eq!((t.v.laco, t.q.sel.clone()), (None, vec![a, b]));
        // laço com Shift soma
        t.q.sel = vec![b];
        t.arrastar((-10.0, -10.0), (110.0, 110.0), SHIFT);
        assert_eq!(t.q.sel, [a, b]);
        assert_eq!(t.passos(), 0);
    }

    #[test]
    fn mover_e_um_passo_e_clique_nao_gasta_historico() {
        let mut t = T::com_duas();
        t.apertar((0.0, 50.0), NADA);
        assert_eq!(t.mexer((1.0, 50.0), NADA), Efeito::Nada, "tremida não move");
        assert_eq!(t.mexer((10.0, 60.0), NADA), Efeito::Editou);
        assert_eq!(t.g.cursor(&t.v, Some(AcaoQuadro::Quadro)), Cursor::Mover);
        assert_eq!(t.soltar((20.0, 70.0), NADA), Efeito::Editou);
        assert_eq!(t.pontos(0), [(20.0, 20.0), (120.0, 120.0)]);
        // por dentro da moldura da seleção também arrasta
        t.arrastar((70.0, 70.0), (80.0, 70.0), NADA);
        assert_eq!(t.pontos(0)[0], (30.0, 20.0));
        assert_eq!(t.passos(), 2);
    }

    #[test]
    fn alcas_e_pontas() {
        let mut t = T::com_duas();
        t.q.sel = vec![t.q.formas[0].id];
        t.acao(AcaoQuadro::Alca(4), (106.0, 106.0), NADA, false);
        assert_eq!(t.g.cursor(&t.v, None), Cursor::NoSe);
        t.mexer((156.0, 126.0), NADA);
        assert_eq!(t.soltar((156.0, 126.0), NADA), Efeito::Editou);
        assert_eq!(t.pontos(0), [(0.0, 0.0), (150.0, 120.0)]);
        // Shift no canto mantém a proporção; no lado, não atrapalha
        t.acao(AcaoQuadro::Alca(3), (150.0, 60.0), SHIFT, false);
        t.soltar((120.0, 90.0), SHIFT);
        assert_eq!(t.pontos(0), [(0.0, 0.0), (120.0, 120.0)]);
        t.acao(AcaoQuadro::Alca(4), (120.0, 120.0), SHIFT, false);
        t.soltar((240.0, 130.0), SHIFT);
        assert_eq!(t.pontos(0), [(0.0, 0.0), (240.0, 240.0)]);
        assert_eq!(t.passos(), 3);

        let mut t = T::com_duas();
        t.com(Ferramenta::Seta, (50.0, 300.0), (150.0, 300.0));
        assert_eq!(t.q.formas[2].liga_b, None);
        t.acao(AcaoQuadro::Ponta(1), (150.0, 300.0), NADA, false);
        t.soltar((250.0, 98.0), NADA);
        assert_eq!(t.q.formas[2].liga_b, Some(t.q.formas[1].id));
        // clicar na ponta sem arrastar não solta
        t.acao(AcaoQuadro::Ponta(1), (250.0, 104.0), NADA, false);
        t.soltar((250.0, 104.0), NADA);
        assert_eq!(t.q.formas[2].liga_b, Some(t.q.formas[1].id));
        t.acao(AcaoQuadro::Ponta(1), (250.0, 104.0), NADA, false);
        t.soltar((150.0, 400.0), NADA);
        assert_eq!((t.q.formas[2].liga_b, t.pontos(2)[1]), (None, (150.0, 400.0)));
        assert_eq!(t.passos(), 3);
    }

    #[test]
    fn girar_pela_alca_com_shift_e_um_passo() {
        let graus = |t: &T, i: usize| t.q.formas[i].angulo.to_degrees();
        let mut t = T::com_duas();
        t.q.sel = vec![t.q.formas[0].id];
        // centro (50, 50); a alça em cima, arrastada para a direita: 90 graus
        t.acao(AcaoQuadro::Girar, (50.0, -26.0), NADA, false);
        assert_eq!(t.g.cursor(&t.v, None), Cursor::MaoFechada);
        t.mexer((90.0, 10.0), NADA);
        assert!((graus(&t, 0) - 45.0).abs() < 0.01);
        assert_eq!(t.soltar((126.0, 50.0), NADA), Efeito::Editou);
        assert!((graus(&t, 0) - 90.0).abs() < 0.01);
        assert_eq!(t.g.cursor(&t.v, Some(AcaoQuadro::Girar)), Cursor::Mao);
        // girada 90 graus, a alça NO (0) aponta como a NE
        t.v.giro_sel = std::f32::consts::FRAC_PI_2;
        assert_eq!(t.g.cursor(&t.v, Some(AcaoQuadro::Alca(0))), Cursor::NeSo);
        assert_eq!(t.g.cursor(&t.v, Some(AcaoQuadro::Alca(1))), Cursor::Lo);
        t.v.giro_sel = 0.0;
        // Shift trava o giro final em 15 graus
        t.q.formas[0].angulo = 7f32.to_radians();
        t.acao(AcaoQuadro::Girar, (50.0, -26.0), SHIFT, false);
        t.soltar((60.0, -26.0), SHIFT);
        assert!((graus(&t, 0) - 15.0).abs() < 0.01, "{}", graus(&t, 0));
        // clicar sem arrastar não gira nem gasta histórico
        t.acao(AcaoQuadro::Girar, (50.0, -26.0), NADA, false);
        assert_eq!(t.soltar((50.0, -26.0), NADA), Efeito::Redesenhar);
        assert_eq!(t.passos(), 2);

        // várias: em torno do centro da seleção (150, 50)
        let mut t = T::com_duas();
        t.tecla(b'A' as u16, CTRL);
        t.acao(AcaoQuadro::Girar, (150.0, -26.0), NADA, false);
        t.soltar((226.0, 50.0), NADA);
        let meio = |t: &T, i: usize| {
            let (a, b) = caixa(&t.q.formas[i]);
            ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
        };
        assert!(distancia(meio(&t, 0), (150.0, -50.0)) < 0.01 && distancia(meio(&t, 1), (150.0, 150.0)) < 0.01);
        assert!((graus(&t, 0) - 90.0).abs() < 0.01 && (graus(&t, 1) - 90.0).abs() < 0.01);
        assert_eq!(t.passos(), 1);
    }

    #[test]
    fn girada_pela_alca_e_pela_moldura() {
        let mut t = T::novo();
        let f = Forma { pontos: vec![(0.0, 0.0), (100.0, 20.0)], angulo: std::f32::consts::FRAC_PI_2, ..Default::default() };
        t.q.sel = vec![t.q.criar(&f)];
        // por dentro da moldura girada arrasta; onde ela estaria sem giro, não
        assert!(na_selecao(&t.q, (50.0, 55.0)) && !na_selecao(&t.q, (5.0, 10.0)));
        // a alça SE aparece em (40, 60); descer alarga e o canto NO (60, -40) fica
        t.acao(AcaoQuadro::Alca(4), (40.0, 60.0), NADA, false);
        t.soltar((40.0, 110.0), NADA);
        let (a, b) = caixa(&t.q.formas[0]);
        assert!((b.0 - a.0 - 150.0).abs() < 0.01 && (b.1 - a.1 - 20.0).abs() < 0.01, "{a:?} {b:?}");
        let no = girar(a, ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0), std::f32::consts::FRAC_PI_2);
        assert!(distancia(no, (60.0, -40.0)) < 0.01, "{no:?}");
    }

    #[test]
    fn borracha_apaga_ao_passar_num_passo_so() {
        let mut t = T::com_duas();
        t.v.ferramenta = Ferramenta::Borracha;
        assert_eq!(t.apertar((150.0, 50.0), NADA), Efeito::Redesenhar);
        // um salto grande do mouse não pula o que está no caminho
        assert_eq!(t.mexer((-50.0, 50.0), NADA), Efeito::Editou);
        assert_eq!(t.q.formas.len(), 1);
        t.mexer((350.0, 50.0), NADA);
        assert_eq!(t.soltar((350.0, 50.0), NADA), Efeito::Editou);
        assert!(t.q.formas.is_empty());
        assert_eq!(t.passos(), 1);
        assert_eq!(t.q.formas.len(), 2);
    }

    #[test]
    fn mao_espaco_roda_e_zoom() {
        let mut t = T::com_duas();
        t.v.camera.zoom = 2.0;
        t.com(Ferramenta::Mao, (100.0, 100.0), (140.0, 80.0));
        assert_eq!(t.v.camera.origem, (-20.0, 10.0));
        t.v.camera = Default::default();
        t.v.ferramenta = Ferramenta::Retangulo;
        assert_eq!(t.tecla(0x20, NADA), Efeito::Redesenhar);
        assert_eq!(t.tecla(0x20, NADA), Efeito::Nada, "repetição do teclado");
        assert_eq!(t.g.cursor(&t.v, Some(AcaoQuadro::Quadro)), Cursor::Mao);
        t.apertar((0.0, 0.0), NADA);
        assert_eq!(t.g.cursor(&t.v, None), Cursor::MaoFechada);
        assert_eq!(t.soltar((10.0, 0.0), NADA), Efeito::Redesenhar);
        assert_eq!((t.v.camera.origem, t.q.formas.len()), ((-10.0, 0.0), 2));
        t.soltar_tecla(0x20);
        assert_eq!(t.g.cursor(&t.v, Some(AcaoQuadro::Quadro)), Cursor::Cruz);

        t.v.camera = Default::default();
        let roda = |t: &mut T, passos, m| t.g.roda(&mut t.q, &mut t.v, (100.0, 100.0), passos, t.area, t.s, m);
        assert_eq!(roda(&mut t, 1.0, NADA), Efeito::Redesenhar);
        assert_eq!(t.v.camera.origem, (0.0, -RODA));
        roda(&mut t, -1.0, SHIFT);
        assert_eq!(t.v.camera.origem, (RODA, -RODA));
        let sob = t.v.camera.mundo((100.0, 100.0));
        roda(&mut t, 1.0, CTRL);
        assert_eq!(t.v.camera.zoom, PASSO_ZOOM);
        let depois = t.v.camera.mundo((100.0, 100.0));
        assert!((sob.0 - depois.0).abs() < 0.01 && (sob.1 - depois.1).abs() < 0.01);
        t.acao(AcaoQuadro::ZoomZero, (0.0, 0.0), NADA, false);
        assert!((t.v.camera.zoom - 1.0).abs() < 1e-5);
        t.acao(AcaoQuadro::ZoomMais, (0.0, 0.0), NADA, false);
        assert!(t.v.camera.zoom > 1.0);
        t.acao(AcaoQuadro::ZoomMenos, (0.0, 0.0), NADA, false);
        assert!((t.v.camera.zoom - 1.0).abs() < 1e-5);
        assert_eq!(t.passos(), 0);
    }

    #[test]
    fn painel_muda_a_selecao_e_o_estilo() {
        let mut t = T::com_duas();
        let a = t.q.formas[0].id;
        t.q.sel = vec![a];
        let clicar = |t: &mut T, a| t.acao(a, (0.0, 0.0), NADA, false);
        for acao in [
            AcaoQuadro::Cor(0x2F9E44),
            AcaoQuadro::Fundo(Some(0xFFEC99)),
            AcaoQuadro::Espessura(4.0),
            AcaoQuadro::Traco(Traco::Pontilhado),
            AcaoQuadro::Rabisco(false),
            AcaoQuadro::Cantos(false),
            AcaoQuadro::Opacidade(0.4),
            AcaoQuadro::Subir(true),
        ] {
            assert_eq!(clicar(&mut t, acao), Efeito::Editou, "{acao:?}");
        }
        let f = t.q.formas[1].clone();
        assert_eq!(f.id, a, "subiu");
        assert_eq!((f.cor, f.fundo, f.espessura, f.traco), (0x2F9E44, Some(0xFFEC99), 4.0, Traco::Pontilhado));
        assert_eq!((f.rabisco, f.arredondado, f.opacidade), (false, false, 0.4));
        assert_eq!((t.v.estilo.cor, t.v.estilo.opacidade), (0x2F9E44, 0.4));
        assert_eq!(t.q.formas[0].cor, 0x1E1E1E, "a não selecionada fica");
        assert_eq!(clicar(&mut t, AcaoQuadro::Opacidade(0.4)), Efeito::Redesenhar, "nada mudou");
        assert_eq!(clicar(&mut t, AcaoQuadro::Descer(false)), Efeito::Editou);
        assert_eq!(clicar(&mut t, AcaoQuadro::Desfazer), Efeito::Editou);
        assert_eq!(clicar(&mut t, AcaoQuadro::Refazer), Efeito::Editou);
        assert_eq!(clicar(&mut t, AcaoQuadro::Refazer), Efeito::Nada);
        assert_eq!(clicar(&mut t, AcaoQuadro::Painel), Efeito::Nada);
        clicar(&mut t, AcaoQuadro::Travar);
        assert!(t.v.travada);
        clicar(&mut t, AcaoQuadro::Ferramenta(Ferramenta::Elipse));
        assert!(t.v.ferramenta == Ferramenta::Elipse && t.q.sel.is_empty());
        assert_eq!(t.passos(), 9);
    }

    #[test]
    fn teclado() {
        let mut t = T::com_duas();
        for (f, letra, numero) in FERRAMENTAS {
            t.tecla(letra as u16, NADA);
            assert_eq!(t.v.ferramenta, f);
            if let Some(n) = numero {
                t.v.ferramenta = Ferramenta::Mao;
                t.tecla(n as u16, NADA);
                assert_eq!(t.v.ferramenta, f);
            }
        }
        t.v.ferramenta = Ferramenta::Selecionar;
        let alt = Mods { alt: true, ..NADA };
        for m in [CTRL, alt, Mods { ctrl: true, ..alt }] {
            t.tecla(b'R' as u16, m);
            t.tecla(b'Q' as u16, m);
        }
        assert!(t.v.ferramenta == Ferramenta::Selecionar && !t.v.travada);
        t.tecla(b'Q' as u16, NADA);
        assert!(t.v.travada);

        assert_eq!(t.tecla(0x27, NADA), Efeito::Nada, "sem seleção");
        assert_eq!(t.tecla(b'A' as u16, CTRL), Efeito::Redesenhar);
        assert_eq!(t.q.sel.len(), 2);
        // seta segurada: um passo; 1 px de tela, 10 com Shift
        t.v.camera.zoom = 2.0;
        assert_eq!(t.tecla(0x27, NADA), Efeito::Editou);
        t.tecla(0x27, NADA);
        t.soltar_tecla(0x27);
        t.tecla(0x28, SHIFT);
        t.soltar_tecla(0x28);
        assert_eq!(t.pontos(0)[0], (1.0, 5.0));
        t.tecla(0x25, NADA);
        t.soltar_tecla(0x25);
        t.tecla(0x26, NADA);
        t.soltar_tecla(0x26);
        assert_eq!(t.pontos(0)[0], (0.5, 4.5));
        assert_eq!(t.tecla(b'Z' as u16, CTRL), Efeito::Editou);
        assert_eq!(t.tecla(b'Y' as u16, CTRL), Efeito::Editou);
        t.tecla(b'Z' as u16, CTRL);
        assert_eq!(t.tecla(b'Z' as u16, Mods { shift: true, ..CTRL }), Efeito::Editou);
        for vk in [0x2E, 0x08] {
            t.tecla(b'A' as u16, CTRL);
            assert_eq!(t.tecla(vk, NADA), Efeito::Editou);
            assert!(t.q.formas.is_empty());
            t.tecla(b'Z' as u16, CTRL);
        }
        t.v.ferramenta = Ferramenta::Retangulo;
        t.q.sel = vec![t.q.formas[0].id];
        assert_eq!(t.tecla(0x1B, NADA), Efeito::Redesenhar);
        assert!(t.q.sel.is_empty() && t.v.ferramenta == Ferramenta::Selecionar);
        assert_eq!(t.passos(), 4);
    }

    #[test]
    fn atalhos_de_duplicar_e_agrupar_um_passo_cada() {
        let mut t = T::com_duas();
        let (a, b) = (t.q.formas[0].id, t.q.formas[1].id);
        let g = Mods { shift: true, ..CTRL };
        assert_eq!(t.tecla(b'D' as u16, CTRL), Efeito::Redesenhar, "sem seleção");
        t.tecla(b'A' as u16, CTRL);
        assert_eq!(t.tecla(b'G' as u16, CTRL), Efeito::Editou);
        assert_eq!(t.tecla(b'G' as u16, CTRL), Efeito::Redesenhar, "já agrupadas");
        // clicar num membro leva o grupo, e arrastar move os dois
        t.q.sel.clear();
        t.arrastar((0.0, 50.0), (0.0, 60.0), NADA);
        assert_eq!(t.q.sel, [a, b]);
        assert_eq!(t.pontos(1)[0], (200.0, 10.0));
        t.arrastar((200.0, 60.0), (200.0, 60.0), SHIFT);
        assert!(t.q.sel.is_empty(), "Shift tira o grupo todo");
        t.arrastar((200.0, 60.0), (200.0, 60.0), SHIFT);
        assert_eq!(t.q.sel, [b, a]);
        assert_eq!(t.tecla(b'D' as u16, CTRL), Efeito::Editou);
        assert_eq!((t.q.formas.len(), t.q.sel.len(), t.pontos(2)[0]), (4, 2, (10.0, 20.0)));
        assert!(t.q.formas[2].grupo.is_some() && t.q.formas[2].grupo != t.q.formas[0].grupo);
        assert_eq!(t.tecla(b'G' as u16, g), Efeito::Editou);
        assert!(t.q.formas[2].grupo.is_none() && t.q.formas[0].grupo.is_some());
        assert_eq!(t.passos(), 4);
    }

    #[test]
    fn botoes_de_duplicar_agrupar_e_alinhar() {
        let mut t = T::com_duas();
        t.q.formas[1].pontos = vec![(200.0, 50.0), (300.0, 150.0)];
        t.tecla(b'A' as u16, CTRL);
        let clicar = |t: &mut T, a| t.acao(a, (0.0, 0.0), NADA, false);
        assert_eq!(clicar(&mut t, AcaoQuadro::Alinhar(3)), Efeito::Editou);
        assert_eq!(t.pontos(1), [(200.0, 0.0), (300.0, 100.0)]);
        assert_eq!(clicar(&mut t, AcaoQuadro::Alinhar(3)), Efeito::Redesenhar);
        assert_eq!(clicar(&mut t, AcaoQuadro::Agrupar), Efeito::Editou);
        assert_eq!(clicar(&mut t, AcaoQuadro::Desagrupar), Efeito::Editou);
        assert_eq!(clicar(&mut t, AcaoQuadro::Duplicar), Efeito::Editou);
        assert_eq!(t.q.formas.len(), 4);
        assert_eq!(t.passos(), 4);
    }

    #[test]
    fn colar_formas_ou_texto_comum() {
        let mut t = T::com_duas();
        t.tecla(b'A' as u16, CTRL);
        let copia = crate::paginas::quadro::para_texto(&t.q.copia_sel()).unwrap();
        let colar = |t: &mut T, s: &str| t.g.colar(&mut t.q, &mut t.v, s, (40.0, 20.0), t.area, t.s);
        // sem o mouse no desenho: no meio da tela (500, 400)
        assert_eq!(colar(&mut t, &copia), Efeito::Editou);
        assert_eq!((t.q.formas.len(), t.q.sel.len()), (4, 2));
        assert_eq!(t.q.caixa_sel(), Some(((350.0, 350.0), (650.0, 450.0))));
        // com o mouse no desenho: sob ele
        t.v.hover = Some(AcaoQuadro::Quadro);
        t.mexer((100.0, 700.0), NADA);
        assert_eq!(colar(&mut t, "um texto"), Efeito::Editou);
        let f = t.q.formas[4].clone();
        assert_eq!((f.figura, f.texto.as_str(), f.pontos), (Figura::Texto, "um texto", vec![(80.0, 690.0), (120.0, 710.0)]));
        assert_eq!(t.q.sel, [f.id]);
        for nada in ["", "  \n ", "ilhota-formas:quebrado"] {
            assert_eq!(colar(&mut t, nada), Efeito::Nada, "{nada:?}");
        }
        // no meio de um arrasto não se cola
        t.apertar((900.0, 100.0), NADA);
        assert_eq!(colar(&mut t, &copia), Efeito::Nada);
        t.soltar((900.0, 100.0), NADA);
        assert_eq!(t.passos(), 2);
    }

    #[test]
    fn duplo_clique_escreve() {
        let mut t = T::com_duas();
        let a = t.q.formas[0].id;
        assert_eq!(t.acao(AcaoQuadro::Quadro, (50.0, 50.0), NADA, true), Efeito::EditarTexto(a));
        assert_eq!(t.soltar((50.0, 50.0), NADA), Efeito::Nada);
        let e = t.acao(AcaoQuadro::Quadro, (500.0, 500.0), NADA, true);
        let novo = t.q.formas[2].clone();
        assert_eq!((e, novo.figura), (Efeito::EditarTexto(novo.id), Figura::Texto));
        assert_eq!(t.acao(AcaoQuadro::Quadro, (500.0, 500.0), NADA, true), Efeito::EditarTexto(novo.id));
        assert_eq!(t.passos(), 1);
    }

    #[test]
    fn ferramenta_texto_sobre_forma_escreve_dentro() {
        let mut t = T::com_duas();
        let a = t.q.formas[0].id;
        t.v.ferramenta = Ferramenta::Texto;
        assert_eq!(t.apertar((50.0, 50.0), NADA), Efeito::EditarTexto(a));
        assert_eq!(t.soltar((50.0, 50.0), NADA), Efeito::Nada);
        assert_eq!((t.q.formas.len(), t.q.sel.clone(), t.v.ferramenta), (2, vec![a], Ferramenta::Selecionar));
    }

    fn com_imagem() -> (T, u64) {
        let mut t = T::novo();
        let id = t.q.criar(&Forma { figura: Figura::Imagem, arquivo: "a.png".into(), pontos: vec![(0.0, 0.0), (200.0, 100.0)], ..Default::default() });
        (t, id)
    }

    #[test]
    fn clique_no_meio_da_imagem_seleciona_e_a_borracha_apaga() {
        let (mut t, id) = com_imagem();
        t.apertar((100.0, 50.0), NADA);
        t.soltar((100.0, 50.0), NADA);
        assert_eq!((t.q.sel.clone(), t.passos()), (vec![id], 0));
        t.com(Ferramenta::Borracha, (100.0, 50.0), (100.0, 50.0));
        assert!(t.q.formas.is_empty());
        assert_eq!(t.passos(), 1);
    }

    #[test]
    fn imagem_nao_abre_texto_mas_prende_seta() {
        let (mut t, id) = com_imagem();
        assert_eq!(t.acao(AcaoQuadro::Quadro, (100.0, 50.0), NADA, true), Efeito::Redesenhar);
        t.soltar((100.0, 50.0), NADA);
        t.v.ferramenta = Ferramenta::Texto;
        assert_eq!(t.apertar((100.0, 50.0), NADA), Efeito::Redesenhar);
        t.soltar((100.0, 50.0), NADA);
        assert_eq!((t.q.formas.len(), t.q.sel.clone(), t.passos()), (1, vec![id], 0));
        t.com(Ferramenta::Seta, (400.0, 50.0), (150.0, 50.0));
        assert_eq!(t.q.formas[1].liga_b, Some(id));
    }

    #[test]
    fn cancelar_fecha_o_gesto() {
        let mut t = T::com_duas();
        t.tecla(0x20, NADA);
        t.g.cancelar(&mut t.q, &mut t.v);
        t.v.ferramenta = Ferramenta::Retangulo;
        t.apertar((400.0, 400.0), NADA);
        assert_eq!(t.g.cursor(&t.v, None), Cursor::Cruz, "espaço solto ao perder o foco");
        t.g.cancelar(&mut t.q, &mut t.v);
        assert_eq!(t.q.formas.len(), 2, "só o clique não deixa forma");
        t.apertar((400.0, 400.0), NADA);
        t.mexer((450.0, 450.0), NADA);
        // atalhos não atravessam o arrasto
        assert_eq!(t.tecla(b'Z' as u16, CTRL), Efeito::Nada);
        t.soltar_tecla(0x27);
        t.mexer((460.0, 460.0), NADA);
        t.g.cancelar(&mut t.q, &mut t.v);
        assert_eq!(t.soltar((900.0, 900.0), NADA), Efeito::Nada);
        assert_eq!(t.pontos(2), [(400.0, 400.0), (460.0, 460.0)]);
        t.v.ferramenta = Ferramenta::Selecionar;
        t.apertar((800.0, 700.0), NADA);
        t.mexer((900.0, 750.0), NADA);
        t.g.cancelar(&mut t.q, &mut t.v);
        assert_eq!(t.v.laco, None);
        assert_eq!(t.passos(), 1);
    }

    #[test]
    fn cursor_pelo_hover() {
        let mut t = T::com_duas();
        let quadro = Some(AcaoQuadro::Quadro);
        t.mexer((0.0, 50.0), NADA);
        assert_eq!(t.g.cursor(&t.v, quadro), Cursor::Mover);
        t.mexer((500.0, 500.0), NADA);
        assert_eq!(t.g.cursor(&t.v, quadro), Cursor::Seta);
        for (n, c) in [Cursor::NoSe, Cursor::Ns, Cursor::NeSo, Cursor::Lo].into_iter().cycle().take(8).enumerate() {
            assert_eq!(t.g.cursor(&t.v, Some(AcaoQuadro::Alca(n as u8))), c, "alça {n}");
        }
        assert_eq!(t.g.cursor(&t.v, Some(AcaoQuadro::Painel)), Cursor::Seta);
        t.v.ferramenta = Ferramenta::Caneta;
        assert_eq!(t.g.cursor(&t.v, quadro), Cursor::Cruz);
    }

    #[test]
    fn escala_area_e_zoom() {
        let mut t = T::novo();
        t.s = 1.5;
        t.area = Rect::new(360.0, 30.0, 900.0, 600.0);
        t.v.camera.zoom = 2.0;
        t.v.camera.origem = (10.0, 20.0);
        // 3 px de tela por unidade do mundo
        t.com(Ferramenta::Retangulo, (390.0, 60.0), (690.0, 360.0));
        assert_eq!(t.pontos(0), [(20.0, 30.0), (120.0, 130.0)]);
        t.arrastar((390.0, 210.0), (420.0, 210.0), NADA);
        assert_eq!(t.pontos(0)[0], (30.0, 30.0));
        t.com(Ferramenta::Mao, (400.0, 100.0), (430.0, 100.0));
        assert_eq!(t.v.camera.origem, (0.0, 20.0));
    }
}
