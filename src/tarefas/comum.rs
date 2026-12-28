//! Peças comuns às páginas Serviços, Inicialização e Conexões: thread de coleta
//! que só trabalha com a aba à vista, rodapé, filtro no cabeçalho e erros do Windows.

use crate::render::{Align, Rect};
use crate::tarefas::base::{cor, Coluna, Id, Ui};
use crate::tarefas::pagina::{AVISAR, WM_PAGINA};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Coleta em thread própria. Nada acontece até a primeira `passo` de uma página já
/// desenhada; soltar a `Vigia` (a página) fecha o canal e a thread termina.
/// Quando a coleta termina, a thread avisa a janela (`avisar_janela`), que redesenha;
/// o `desenhar` pega o resultado com `pronto`.
pub struct Vigia<T> {
    pedir: Option<Sender<bool>>,
    saida: Arc<Mutex<Option<T>>>,
    visivel: bool,
    ultimo: Option<Instant>,
    urgente: bool,
}

impl<T> Default for Vigia<T> {
    fn default() -> Self {
        Vigia { pedir: None, saida: Default::default(), visivel: false, ultimo: None, urgente: false }
    }
}

impl<T: Send + 'static> Vigia<T> {
    /// Chamar no `desenhar` (não lê nada do sistema).
    pub fn desenhada(&mut self) {
        self.visivel = true;
    }

    /// Depois de uma ação: a próxima coleta não espera e refaz os caches.
    pub fn recarregar(&mut self) {
        self.urgente = true;
    }

    /// Há pedido urgente ainda não enviado (vale também com a atualização pausada).
    pub fn urgente(&self) -> bool {
        self.urgente
    }

    /// O resultado que já chegou, sem pedir outro.
    pub fn pronto(&mut self) -> Option<T> {
        self.saida.lock().ok().and_then(|mut s| s.take())
    }

    /// Chamar no `amostra`: pega o que chegou e, se a aba está à vista e passou
    /// `cada`, pede outra coleta. `criar` roda dentro da thread.
    pub fn passo<F: FnMut(bool) -> T>(&mut self, cada: Duration, criar: impl FnOnce() -> F + Send + 'static) -> Option<T> {
        let chegou = self.saida.lock().ok().and_then(|mut s| s.take());
        let visivel = std::mem::take(&mut self.visivel);
        if visivel && (self.urgente || self.ultimo.is_none_or(|u| u.elapsed() >= cada)) {
            if self.pedir.is_none() {
                let (tx, rx) = channel::<bool>();
                let saida = self.saida.clone();
                let _ = std::thread::Builder::new().name("tarefas-pagina".into()).spawn(move || {
                    #[cfg(windows)]
                    let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
                    let mut coletar = criar();
                    while let Ok(mut tudo) = rx.recv() {
                        // pedidos acumulados viram um só
                        while let Ok(t) = rx.try_recv() {
                            tudo |= t;
                        }
                        let r = coletar(tudo);
                        if let Ok(mut s) = saida.lock() {
                            *s = Some(r);
                        }
                        avisar_janela();
                    }
                });
                self.pedir = Some(tx);
            }
            if let Some(p) = &self.pedir {
                let _ = p.send(self.urgente);
            }
            self.ultimo = Some(Instant::now());
            self.urgente = false;
        }
        chegou
    }
}

fn avisar_janela() {
    let h = AVISAR.load(Ordering::Relaxed);
    if h != 0 {
        #[cfg(windows)]
        crate::platform::post(h, WM_PAGINA, 0, 0);
        #[cfg(not(windows))]
        crate::linux::janelas::avisar(crate::tarefas::janela::CHAVE, WM_PAGINA, 0, 0);
    }
}

/// Abre a pasta de `arquivo` com ele selecionado.
#[cfg(windows)]
pub fn abrir_local(arquivo: &std::path::Path, selecionar: bool) -> Option<String> {
    if let Some(pasta) = arquivo.parent() {
        crate::explorer::open_folder(pasta, selecionar.then_some(arquivo));
    }
    None
}

#[cfg(not(windows))]
pub fn abrir_local(arquivo: &std::path::Path, _selecionar: bool) -> Option<String> {
    let uri = crate::linux::janelas::uri(arquivo);
    let mostrou = zbus::blocking::Connection::session().and_then(|c| c.call_method(Some("org.freedesktop.FileManager1"), "/org/freedesktop/FileManager1", Some("org.freedesktop.FileManager1"), "ShowItems", &(vec![uri.as_str()], "")));
    if mostrou.is_err() {
        // sem gerenciador de arquivos no D-Bus: só a pasta
        crate::platform::open(&arquivo.parent()?.to_string_lossy());
    }
    None
}

const RODAPE_H: f32 = 36.0;

/// Cartão com o rodapé (contagem ou erro à esquerda, dica à direita); devolve a área da tabela.
pub fn cartao_com_rodape(ui: &mut Ui, area: Rect, contagem: &str, dica: &str, aviso: Option<&str>) -> Rect {
    ui.cartao(area);
    let (um, h, m) = (ui.px(1.0), ui.px(RODAPE_H), ui.px(14.0));
    let y = area.y + area.h - h;
    ui.traco_h(area.x, y, area.w);
    let rc = Rect::new(area.x + m, y, area.w - 2.0 * m, h);
    match aviso {
        Some(a) => ui.texto(a, rc, 12.5, cor::PERIGO, Align::Left),
        None => {
            ui.texto(contagem, rc, 12.5, cor::TEXTO2, Align::Left);
            ui.texto(dica, rc, 12.5, cor::TEXTO2, Align::Right);
        }
    }
    Rect::new(area.x + um, area.y + um, area.w - 2.0 * um, (y - area.y - um).max(0.0))
}

/// Seta de filtro no canto do cabeçalho da coluna `i` (desenhar depois da tabela,
/// para o clique ganhar do de ordenar). Repete a conta de larguras de `Ui::tabela`.
pub fn seta_filtro(ui: &mut Ui, area: Rect, colunas: &[Coluna], i: usize, ativo: bool, id: Id) {
    let fixas: f32 = colunas.iter().map(|c| ui.px(c.largura)).sum();
    let flex = colunas.iter().filter(|c| c.largura == 0.0).count().max(1) as f32;
    let sobra = ((area.w - fixas - ui.px(8.0)) / flex).max(0.0);
    let largura = |ui: &Ui, c: &Coluna| if c.largura == 0.0 { sobra } else { ui.px(c.largura) };
    let fim: f32 = area.x + colunas[..=i].iter().map(|c| largura(ui, c)).sum::<f32>();
    let rc = Rect::new(fim - ui.px(24.0), area.y + ui.px(9.0), ui.px(20.0), ui.px(20.0));
    if ui.sobre(id) {
        let raio = ui.px(4.0);
        ui.r.round_rect(rc, raio, cor::HOVER_FORTE);
    }
    let (glifo, tam, c) = if ativo { ('\u{E71C}', 11.0, cor::DESTAQUE) } else { ('\u{E70D}', 8.0, cor::TEXTO2) };
    ui.icone(glifo, rc, tam, c);
    ui.hit(rc, id);
}

/// Chave de ordenação: minúsculas e sem acento ("Áudio" fica junto do A).
pub fn ordem(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'ê' | 'è' | 'ë' => 'e',
            'í' | 'î' | 'ì' | 'ï' => 'i',
            'ó' | 'ô' | 'õ' | 'ò' | 'ö' => 'o',
            'ú' | 'û' | 'ù' | 'ü' => 'u',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

#[cfg(windows)]
pub use do_windows::*;

#[cfg(windows)]
mod do_windows {
    /// Mensagem em português para um erro do Windows.
    pub fn mensagem(codigo: u32) -> String {
        match codigo {
            // 317: o que o SetTcpEntry devolve sem elevação
            5 | 317 => "precisa de administrador".into(),
            2 | 1060 => "não existe mais".into(),
            1051 => "há serviços em execução que dependem deste".into(),
            1056 => "já está em execução".into(),
            1058 => "o serviço está desativado".into(),
            1062 => "já está parado".into(),
            1072 => "já está marcado para exclusão".into(),
            c => format!("erro {c} do Windows"),
        }
    }

    /// `mensagem` a partir de um erro do windows-rs.
    pub fn erro(e: windows::core::Error) -> String {
        let h = e.code().0 as u32;
        if h >> 16 == 0x8007 {
            mensagem(h & 0xffff)
        } else {
            e.message()
        }
    }

    /// Texto UTF-16 terminado em zero → `String`.
    ///
    /// # Safety
    /// `p` nulo ou apontando para UTF-16 terminado em zero.
    pub unsafe fn texto_de(p: windows::core::PWSTR) -> String {
        if p.is_null() {
            String::new()
        } else {
            p.to_string().unwrap_or_default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn erros_em_portugues() {
        assert_eq!(mensagem(5), "precisa de administrador");
        assert_eq!(mensagem(317), "precisa de administrador");
        let negado = windows::core::Error::from_hresult(windows::core::HRESULT(0x8007_0005u32 as i32));
        assert_eq!(erro(negado), "precisa de administrador");
    }

    #[test]
    fn ordem_sem_acento() {
        assert!(ordem("Áudio") < ordem("Windows") && ordem("Serviço") == "servico");
    }
}
