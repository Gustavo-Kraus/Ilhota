//! Abas e navegação do explorador: trocar de aba e de pasta, voltar/avançar/subir,
//! barra de endereço, botões da janela, ordenar e reler a pasta.

use super::*;
#[cfg(windows)]
use super::janela::caption_ht;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

/// Quanto a janela espera uma pasta antes de mostrar "Carregando" e seguir viva. Quase
/// toda pasta do disco responde antes, e aí nada pisca.
const ESPERA: Duration = Duration::from_millis(120);

impl Explorer {
    // ---------- abas ----------

    pub(super) fn save_tab(&mut self) {
        let mut focus = self.focused().map(|e| e.path.clone());
        let mut scroll = self.scroll;
        // a aba ainda não carregou: guarda o lugar para onde ela ia voltar
        if let Some(Leitura { abrir: Some((_, false)), depois, .. }) = &self.lendo {
            (focus, scroll) = (depois.foco.clone(), depois.scroll.unwrap_or(0.0));
        }
        self.tabs[self.active] = TabState { path: self.path.clone(), back: self.back.clone(), fwd: self.fwd.clone(), scroll, focus };
    }

    /// Põe as abas da última vez em volta da que já está aberta (a ativa delas), e passa a lembrar.
    pub(super) fn com_abas(&mut self, salvas: Option<(Vec<Option<PathBuf>>, usize)>) {
        if let Some((t, i)) = salvas {
            let atual = std::mem::take(&mut self.tabs[0]);
            self.tabs = t.into_iter().map(|path| TabState { path, ..Default::default() }).collect();
            self.tabs[i] = atual;
            self.active = i;
        }
        self.lembra = true;
        self.invalidate();
    }

    /// Grava as abas para a próxima vez. A cada mudança, e não ao fechar: desligar o PC não avisa.
    pub(super) fn grava_abas(&self) {
        if !self.lembra || self.pick.is_some() || batch::QUIET.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let t: Vec<Option<PathBuf>> = self.tabs.iter().map(|t| t.path.clone()).collect();
        if let Some(t) = abas_texto(&t, self.active) {
            // por um arquivo ao lado: desligar no meio não corta um caminho
            let (p, novo) = (abas_arquivo(), abas_arquivo().with_extension("tmp"));
            let _ = std::fs::write(&novo, t).and_then(|_| std::fs::rename(&novo, p));
        }
    }

    pub(super) fn switch_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        self.save_tab();
        self.active = i;
        let t = self.tabs[i].clone();
        self.back = t.back;
        self.fwd = t.fwd;
        self.navigate(t.path, false);
        self.quando_listar(Depois { foco: t.focus, scroll: Some(t.scroll), ..Default::default() });
    }

    pub(super) fn new_tab(&mut self, path: Option<PathBuf>) {
        self.save_tab();
        self.tabs.push(TabState { path, ..Default::default() });
        let n = self.tabs.len() - 1;
        self.lembra = true; // montou um conjunto de abas: é esse que volta
        self.active = n; // sem salvar de novo: a aba nova ainda está vazia
        self.back.clear();
        self.fwd.clear();
        let p = self.tabs[n].path.clone();
        self.navigate(p, false);
    }

    pub(super) fn close_tab(&mut self, i: usize) {
        self.save_tab();
        let mut f = FECHADAS.lock().unwrap();
        f.push(self.tabs[i].clone());
        let sobra = f.len().saturating_sub(20);
        f.drain(..sobra);
        drop(f);
        if self.tabs.len() <= 1 {
            self.pedir_fechar();
            return;
        }
        self.tabs.remove(i);
        let next = if i < self.active || self.active >= self.tabs.len() { self.active.saturating_sub(1) } else { self.active };
        self.active = next.min(self.tabs.len() - 1);
        let t = self.tabs[self.active].clone();
        self.back = t.back;
        self.fwd = t.fwd;
        self.navigate(t.path, false);
        self.quando_listar(Depois { foco: t.focus, scroll: Some(t.scroll), ..Default::default() });
    }

    /// Ctrl+Shift+T: a última aba fechada volta, com o histórico dela.
    pub(super) fn reabrir_aba(&mut self) {
        let Some(t) = FECHADAS.lock().unwrap().pop() else { return };
        self.new_tab(t.path);
        (self.back, self.fwd) = (t.back, t.fwd);
        self.quando_listar(Depois { foco: t.focus, scroll: Some(t.scroll), ..Default::default() });
    }

    pub(super) fn tab_title(t: &Option<PathBuf>) -> String {
        match t {
            Some(p) => shell::display_name(p),
            None => "Este Computador".into(),
        }
    }

    // ---------- navegação ----------

    /// Partes do caminho para a barra de endereço: (nome, pasta). Pasta do
    /// usuário e OneDrive aparecem pelo nome (como no Explorer).
    pub(super) fn crumbs(&self) -> Vec<(String, Option<PathBuf>)> {
        let Some(p) = &self.path else { return vec![("Este Computador".into(), None)] };
        if fs::is_shell(p) {
            // celular: sobe pelo shell até o aparelho (ex.: Este Computador › Sony › DCIM)
            let mut partes = Vec::new();
            let mut cur = Some(p.clone());
            while let Some(c) = cur.filter(|_| partes.len() < 32) {
                partes.push((fs::shell_name(&c), Some(c.clone())));
                cur = fs::shell_parent(&c);
            }
            let mut out = vec![("Este Computador".into(), None)];
            out.extend(partes.into_iter().rev());
            return out;
        }
        #[cfg(target_os = "linux")]
        if let Some(v) = lixeira::migalhas(p) {
            return v;
        }
        let mut out: Vec<(String, Option<PathBuf>)> = Vec::new();
        let mut rest: Option<(PathBuf, &Path)> = None;
        for (label, root) in &self.side_od {
            if let Ok(rel) = p.strip_prefix(root) {
                out.push((label.clone(), Some(root.clone())));
                rest = Some((root.clone(), rel));
                break;
            }
        }
        if rest.is_none() {
            if let Some(home) = fs::casa() {
                if let Ok(rel) = p.strip_prefix(&home) {
                    let name = home.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Usuário".into());
                    out.push((name, Some(home.clone())));
                    rest = Some((home.clone(), rel));
                }
            }
        }
        match rest {
            Some((mut cur, rel)) => {
                for c in rel.iter() {
                    cur = cur.join(c);
                    out.push((shell::display_name(&cur), Some(cur.clone())));
                }
            }
            None => {
                let mut cur = PathBuf::new();
                for c in p.components() {
                    cur.push(c.as_os_str());
                    let t = c.as_os_str().to_string_lossy().trim_end_matches('\\').to_string();
                    if t.is_empty() {
                        continue;
                    }
                    let mut at = cur.clone();
                    if t.ends_with(':') {
                        at = PathBuf::from(format!("{t}\\"));
                    }
                    out.push((shell::display_name(&at), Some(at)));
                }
            }
        }
        out
    }

    /// Para o WM_NCHITTEST (ponto na área do cliente): ver `caption_ht`.
    #[cfg(windows)]
    pub(super) fn nc_hit(&self, x: f32, y: f32, border: f32) -> u32 {
        let on_tab = matches!(self.hit(x, y), Some(Hit::Tab(_) | Hit::TabClose(_) | Hit::NewTab));
        caption_ht(x, y, self.r.width as f32, self.s, border, on_tab)
    }

    /// Mouse andou na área "não cliente": só o maximizar acende ali.
    #[cfg(windows)]
    pub(super) fn nc_hover(&mut self, over_max: bool) {
        let h = over_max.then_some(Hit::WinMax);
        if self.hover != h {
            self.hover = h;
            self.invalidate();
        }
    }

    /// O mouse saiu da área `nc` (não cliente) ou do cliente: apaga só o
    /// realce daquela área (as mensagens de saída chegam depois da entrada na outra).
    pub(super) fn leave(&mut self, nc: bool) {
        if self.hover.is_some() && (self.hover == Some(Hit::WinMax)) == nc {
            self.hover = None;
            self.invalidate();
        }
    }

    /// Apertou o maximizar (área não cliente): age ao soltar, como os outros.
    #[cfg(windows)]
    pub(super) fn press_max(&mut self) {
        self.win_press = Some(Hit::WinMax);
        self.hover = Some(Hit::WinMax);
        self.invalidate();
    }

    /// Minimizar, maximizar/restaurar ou fechar a janela.
    #[cfg(windows)]
    pub(super) fn win_action(&mut self, h: Hit) {
        unsafe {
            match h {
                Hit::WinMin => {
                    let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
                }
                Hit::WinMax => {
                    let _ = ShowWindow(self.hwnd, if IsZoomed(self.hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
                }
                Hit::WinClose => {
                    let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                _ => return,
            }
        }
        // o botão mudou de lugar: o próximo movimento do mouse acende de novo
        self.hover = None;
        self.invalidate();
    }

    pub(super) fn sort_by(&mut self, key: SortKey, desc: bool) {
        self.sort = key;
        self.desc = desc;
        *LAST_SORT.lock().unwrap() = Some((self.sort, self.desc));
        self.resort();
        self.invalidate();
    }

    /// Lê a pasta numa thread. `Err`: ainda não respondeu (rede caída, disco acordando).
    fn ler(&self, dir: &Path) -> Result<Lista, Receiver<Lista>> {
        // celular: o shell só responde na thread da janela
        if fs::is_shell(dir) {
            return Ok(fs::list(dir, &self.onedrive_roots));
        }
        let (d, roots) = (dir.to_path_buf(), self.onedrive_roots.clone());
        self.em_fundo(move || fs::list(&d, &roots))
    }

    /// Roda numa thread o que pode ficar preso no disco ou na rede. `Err`: passou do tempo de
    /// espera; a resposta chega depois pelo canal, com WM_LISTA (`lista_chegou` confere).
    pub(super) fn em_fundo<T: Send + 'static>(&self, f: impl FnOnce() -> T + Send + 'static) -> Result<T, Receiver<T>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let avisa = self.avisador();
        let f = std::sync::Arc::new(std::sync::Mutex::new(Some(f)));
        let g = f.clone();
        let th = std::thread::Builder::new().name("explorer-lista".into()).spawn(move || {
            let Some(f) = g.lock().unwrap().take() else { return };
            let _ = tx.send(f());
            avisa(WM_LISTA, 0);
        });
        // sem thread: faz aqui mesmo
        if th.is_err() {
            if let Some(f) = f.lock().unwrap().take() {
                return Ok(f());
            }
        }
        // o desenho de teste precisa da lista pronta
        #[cfg(windows)]
        let espera = if OFFSCREEN.with(|o| o.get()) { Duration::from_secs(60) } else { ESPERA };
        #[cfg(target_os = "linux")]
        let espera = ESPERA;
        rx.recv_timeout(espera).map_err(|_| rx)
    }

    fn esperar(&mut self, rx: Receiver<Lista>, abrir: Option<(PathBuf, bool)>) {
        self.lendo = Some(Leitura { rx, abrir, depois: Depois::default(), de_novo: false });
        self.timer(T_LISTA, 500);
        self.invalidate();
    }

    /// Faz isto agora, ou quando a pasta que está sendo lida chegar.
    pub(super) fn quando_listar(&mut self, d: Depois) {
        if let Some(l) = &mut self.lendo {
            l.depois = d;
            return;
        }
        let achou = d.foco.is_some_and(|f| self.selecionar_caminho(&f));
        // digitando em outro campo: não toma o teclado
        if achou && d.renomear && self.edit.is_none() {
            self.begin_rename();
        }
        if let Some(s) = d.scroll {
            self.scroll = s.min(self.max_scroll());
        }
        if d.escolher {
            self.pick_seguir();
        }
        self.invalidate();
    }

    /// Confere se chegou o que estava sendo lido (pasta ou prévia de pasta).
    pub(super) fn lista_chegou(&mut self) {
        self.espiada_chegou();
        if let Some(d) = self.procura.as_ref().and_then(|p| match p.rx.try_recv() {
            Err(TryRecvError::Empty) => None,
            r => Some(r.unwrap_or(Destino::Nada)),
        }) {
            if let Some(p) = self.procura.take() {
                self.chegou_destino(d, p.texto, p.abrir);
                self.invalidate();
            }
        }
        match self.cesta_vai.as_ref().map(|c| c.0.try_recv()) {
            Some(Ok(mut itens)) => {
                if let Some((_, dest, mv)) = self.cesta_vai.take() {
                    let agora = basket_raw(); // pode ter sido esvaziada enquanto isso
                    itens.retain(|p| agora.contains(p));
                    self.soltar_cesta(itens, dest, mv);
                }
            }
            Some(Err(TryRecvError::Disconnected)) => self.cesta_vai = None,
            _ => {}
        }
        if let Some(r) = self.deep.as_ref().and_then(|d| d.conferindo.as_ref()).map(|rx| rx.try_recv()) {
            if r != Err(TryRecvError::Empty) {
                if let Some(d) = &mut self.deep {
                    d.conferindo = None;
                }
                self.tira_sumidos(r.unwrap_or_default());
            }
        }
        let r = match self.lendo.as_ref().map(|l| l.rx.try_recv()) {
            Some(Ok(r)) => Some(r),
            Some(Err(TryRecvError::Disconnected)) => Some(Err("Não deu para ler a pasta".into())),
            Some(Err(TryRecvError::Empty)) | None => None,
        };
        // só tira a leitura daqui se ela terminou
        if let Some((r, l)) = r.and_then(|r| Some((r, self.lendo.take()?))) {
            match l.abrir {
                Some((p, push)) => self.entrar(Some(p), push, r),
                None => self.relida(r),
            }
            if l.de_novo && l.depois.foco.is_some() {
                self.refresh(); // o item esperado pode ter nascido depois desta leitura
            } else if l.de_novo {
                self.timer(T_REFRESH, 300); // pasta lenta que muda sem parar: com um respiro
            }
            self.quando_listar(l.depois);
        }
        if self.lendo.is_some() || self.espiando.is_some() || self.procura.is_some() || self.cesta_vai.is_some() || self.deep.as_ref().is_some_and(|d| d.conferindo.is_some()) {
            self.timer(T_LISTA, 500);
        }
    }

    /// Abre a pasta (`None` = Este Computador). `push`: entra no histórico e, se ela não
    /// abrir, fica onde está.
    pub(super) fn navigate(&mut self, to: Option<PathBuf>, push: bool) {
        let to = to.map(|p| normalize(&p));
        // unidade ainda não montada: monta e volta aqui com a pasta dela
        #[cfg(target_os = "linux")]
        if to.as_deref().is_some_and(|p| self.montar(p)) {
            return;
        }
        self.procura = None;
        self.lendo = None;
        let Some(p) = to else { return self.entrar(None, push, Ok(Vec::new())) };
        match self.ler(&p) {
            Ok(r) => self.entrar(Some(p), push, r),
            Err(rx) => {
                if !push {
                    // a aba já é a nova: não pode mostrar os arquivos da outra
                    self.trocar(Some(p.clone()), Vec::new(), None);
                }
                self.esperar(rx, Some((p, push)));
            }
        }
    }

    /// A pasta foi lida: passa a ser a atual.
    pub(super) fn entrar(&mut self, to: Option<PathBuf>, push: bool, lista: Lista) {
        let (list, err) = match lista {
            Ok(l) => (l, None),
            Err(e) => (Vec::new(), Some(e)),
        };
        if err.is_some() && push {
            // não sai da pasta atual: só avisa
            self.error = err;
            self.invalidate();
            return; // a busca nas subpastas continua: nada mudou de pasta
        }
        if push && self.path != to {
            self.back.push(self.path.clone());
            self.fwd.clear();
        }
        self.trocar(to, list, err);
        self.start_sizes();
        self.check_cleanup();
        self.watch();
        self.refresh_caches();
        if let Some(p) = &self.path {
            // dentro de celular não vai para "Recentes" (o caminho some quando o aparelho sai)
            if !fs::is_shell(p) {
                batch::remember_folder(p);
            }
            self.rebuild_side();
        }
    }

    /// Troca o que a aba mostra, sem ir ao disco.
    fn trocar(&mut self, to: Option<PathBuf>, list: Vec<Entry>, err: Option<String>) {
        self.stop_deep();
        self.look = false;
        self.digitado = None;
        self.path = to;
        self.all = list;
        self.pasta_ruim = err.clone();
        self.error = err;
        if self.path.is_none() {
            self.drives = fs::drives();
        }
        self.search.clear();
        self.filtros.clear();
        self.painel_filtros = false;
        self.subpastas = false;
        if matches!(self.edit, Some(Edit::Search) | Some(Edit::Rename(_))) {
            self.edit = None;
        }
        self.clear_sel();
        self.press = None;
        self.scroll = 0.0;
        self.r_clear_thumbs();
        self.icones.nova_geracao();
        self.resort();
        self.close_preview();
        *LAST_PATH.lock().unwrap() = self.path.clone();
        self.tabs[self.active].path = self.path.clone();
        self.grava_abas();
        self.set_title();
        self.invalidate();
    }

    fn set_title(&self) {
        let name = Self::tab_title(&self.path);
        self.texto_da_barra(&format!("{name} · Explorador"));
    }

    pub(super) fn go_back(&mut self) {
        if let Some(p) = self.back.pop() {
            self.fwd.push(self.path.clone());
            self.navigate(p, false);
        }
    }

    pub(super) fn go_fwd(&mut self) {
        if let Some(p) = self.fwd.pop() {
            self.back.push(self.path.clone());
            self.navigate(p, false);
        }
    }

    pub(super) fn go_up(&mut self) {
        let Some(cur) = self.path.clone() else { return };
        // dentro de celular o "pai" vem do shell (Path::parent não entende o caminho)
        #[cfg(target_os = "linux")]
        if lixeira::e_raiz(&cur) {
            return self.navigate(None, true);
        }
        let parent = if fs::is_shell(&cur) { fs::shell_parent(&cur) } else { cur.parent().map(|q| q.to_path_buf()) };
        match parent {
            Some(p) => {
                self.navigate(Some(p), true);
                // seleciona a pasta de onde viemos, como o Explorer
                self.quando_listar(Depois { foco: Some(cur), ..Default::default() });
            }
            None => self.navigate(None, true), // raiz do disco ou aparelho → Este Computador
        }
    }

    pub(super) fn refresh(&mut self) {
        self.refresh_caches();
        #[cfg(windows)]
        {
            self.mudou = None;
        }
        if self.deep.is_some() {
            // na busca nas subpastas a lista é de resultados: só tira o que foi apagado daqui
            let itens: Vec<PathBuf> = self.all.iter().map(|e| e.path.clone()).filter(|p| !fs::is_shell(p)).collect();
            match self.em_fundo(move || itens.into_iter().filter(|p| !fs::existe(p)).collect()) {
                Ok(sumidos) => self.tira_sumidos(sumidos),
                Err(rx) => {
                    if let Some(d) = &mut self.deep {
                        d.conferindo = Some(rx);
                    }
                    self.timer(T_LISTA, 500);
                }
            }
            return;
        }
        // uma leitura por vez: com a pasta lenta, os pedidos não se acumulam
        if let Some(l) = &mut self.lendo {
            l.de_novo = true;
            return;
        }
        let Some(p) = self.path.clone() else {
            self.drives = fs::drives();
            return self.relida(Ok(Vec::new()));
        };
        match self.ler(&p) {
            Ok(r) => self.relida(r),
            Err(rx) => self.esperar(rx, None),
        }
    }

    fn tira_sumidos(&mut self, sumidos: std::collections::HashSet<PathBuf>) {
        let m = self.marcas();
        self.all.retain(|e| !sumidos.contains(&e.path));
        self.reordena();
        self.remarca(m);
        self.invalidate();
    }

    /// A pasta atual foi lida de novo: troca a lista sem perder seleção nem edição.
    fn relida(&mut self, lista: Lista) {
        let m = self.marcas();
        match lista {
            Ok(l) => {
                self.all = l;
                // o aviso de "não abre" sai; os outros têm o prazo deles
                if self.pasta_ruim.take().is_some_and(|r| self.error.as_ref() == Some(&r)) {
                    self.error = None;
                }
            }
            Err(e) => {
                self.pasta_ruim = Some(e.clone());
                self.error = Some(e);
            }
        }
        self.reordena();
        self.remarca(m);
        if self.sel.is_none() {
            self.sel = self.multi.iter().next().copied();
        }
        self.start_sizes();
        self.check_cleanup();
        self.invalidate();
    }

    /// Passou o prazo do aviso: fica só o que continua errado.
    pub(super) fn erro_venceu(&mut self) {
        // "Compactando…" fica até terminar
        if self.arquivo.is_none() {
            self.error = self.pasta_ruim.clone();
        }
        self.invalidate();
    }

    /// Algo mudou na pasta: relê depois de uma pausa (rajada), mas nunca mais de 1 s depois
    /// do primeiro aviso, senão um download em andamento adiaria a releitura para sempre.
    #[cfg(windows)]
    pub(super) fn pasta_mudou(&mut self) {
        if let Some(p) = &self.path {
            sizes::venceu(p, false);
        }
        let passou = self.mudou.get_or_insert_with(std::time::Instant::now).elapsed().as_millis() as u32;
        self.timer(T_REFRESH, 1000u32.saturating_sub(passou).clamp(10, 250));
    }

    /// Na pasta Downloads: instaladores velhos e zips já extraídos.
    fn check_cleanup(&mut self) {
        self.cleanup = None;
        let Some(p) = &self.path else { return };
        if self.deep.is_some() || batch::cleanup_snoozed() {
            return;
        }
        let downloads = fs::downloads();
        if downloads.as_ref().is_none_or(|d| fs::chave(d) != fs::chave(p)) {
            return;
        }
        let list = batch::cleanup_candidates(&self.all, fs::now_ft());
        let bytes: u64 = list.iter().map(|e| e.size).sum();
        if list.len() >= 3 || bytes >= 300 << 20 {
            self.cleanup = Some((list.into_iter().map(|e| (e.path.clone(), e.size)).collect(), bytes));
        }
    }

    #[cfg(windows)]
    pub(super) fn cleanup_now(&mut self) {
        let Some((items, _)) = self.cleanup.take() else { return };
        let paths: Vec<PathBuf> = items.iter().map(|(p, _)| p.clone()).collect();
        match shell::recycle(self.hwnd, &paths) {
            Ok(sumidos) => {
                // só o que saiu de fato, com o tamanho dele (não o do lote inteiro)
                let gone: Vec<PathBuf> = paths.into_iter().filter(|p| !p.exists() && !sumidos.contains(p)).collect();
                let liberado: u64 = items.iter().filter(|(p, _)| gone.contains(p)).map(|(_, n)| n).sum();
                if !gone.is_empty() {
                    self.offer_undo(format!("{} foram para a Lixeira ({} liberados)", plural(gone.len(), "item", "itens"), fs::size_text(liberado)), UndoOp::Trashed(gone));
                }
            }
            Err(e) if e == "Cancelado" => {}
            Err(e) => self.error = Some(format!("Não deu para limpar: {e}")),
        }
        self.refresh();
    }

    /// Começa a somar as pastas da lista (as que aparecem primeiro, antes).
    pub(super) fn start_sizes(&mut self) {
        // dentro de celular não há tamanho de pasta (cada uma seria lida pelo aparelho)
        let dirs: Vec<PathBuf> = if self.path.as_deref().is_none_or(fs::is_shell) || self.deep.is_some() {
            Vec::new()
        } else {
            let pastas = |v: &mut dyn Iterator<Item = &Entry>| v.filter(|e| e.is_dir).map(|e| e.path.clone()).collect();
            // o mapa mostra também as ocultas, e filtrar não muda o que precisa ser medido
            if self.no_mapa() { pastas(&mut self.all.iter()) } else { pastas(&mut self.view.iter().map(|&k| &self.all[k])) }
        };
        // mesma lista e a conta ainda rodando (a thread guarda uma cópia do Arc): não recomeça do zero
        if self.medindo() && self.sizes_dirs == dirs {
            return;
        }
        if let Some(c) = self.sizes_job.take() {
            c.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.sizes_dirs = dirs.clone();
        if dirs.is_empty() {
            return;
        }
        let avisa = self.avisador();
        // o mapa precisa do número inteiro, e uma pasta enorme não pode segurar as outras
        let (max, linhas) = if self.no_mapa() { (usize::MAX, 3) } else { (sizes::MAX_ENTRIES, 1) };
        self.sizes_job = Some(sizes::start(dirs, max, linhas, move || avisa(WM_SIZES, 0)));
    }
}

fn abas_arquivo() -> PathBuf {
    crate::config::dir().join("abas.txt")
}

pub(super) fn abas_salvas() -> Option<(Vec<Option<PathBuf>>, usize)> {
    abas_de(&std::fs::read_to_string(abas_arquivo()).ok()?)
}

/// Uma linha com o número da aba ativa e uma por aba (vazia: "Este Computador"). O que está
/// num celular fica de fora: o caminho some quando o aparelho sai.
fn abas_texto(abas: &[Option<PathBuf>], ativa: usize) -> Option<String> {
    let ok = |p: &Option<PathBuf>| p.as_ref().is_none_or(|p| !fs::is_shell(p) && p.to_str().is_some_and(|t| !t.contains('\n')));
    let ficam: Vec<_> = abas.iter().enumerate().filter(|(_, p)| ok(p)).collect();
    let nova = ficam.iter().position(|(i, _)| *i == ativa).unwrap_or(0);
    let linhas: String = ficam.iter().map(|(_, p)| format!("{}\n", p.as_ref().map(|p| p.display().to_string()).unwrap_or_default())).collect();
    (!ficam.is_empty()).then(|| format!("{nova}\n{linhas}"))
}

fn abas_de(t: &str) -> Option<(Vec<Option<PathBuf>>, usize)> {
    let mut l = t.lines();
    let ativa: usize = l.next()?.trim().parse().ok()?;
    let abas: Vec<Option<PathBuf>> = l.map(|p| (!p.is_empty()).then(|| PathBuf::from(p))).collect();
    (ativa < abas.len()).then_some((abas, ativa))
}

fn normalize(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if s.len() == 2 && s.ends_with(':') {
        return PathBuf::from(format!("{s}\\"));
    }
    p.to_path_buf()
}

#[cfg(all(test, windows))]
mod testes {
    use super::*;
    use std::sync::mpsc::channel;

    /// Um explorador de verdade numa janela que nunca aparece, aberto numa pasta nova com
    /// estes arquivos.
    fn com_janela(nome: &str, arquivos: &[&str], f: impl FnOnce(&mut Explorer, &Path)) {
        let dir = std::env::temp_dir().join(format!("ilhota-teste-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for a in arquivos {
            std::fs::write(dir.join(a), a).unwrap();
        }
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        batch::QUIET.store(true, std::sync::atomic::Ordering::Relaxed);
        OFFSCREEN.with(|o| o.set(true));
        create([0.0, 0.5, 1.0, 1.0]).unwrap();
        let hwnd = front_hwnd().unwrap();
        with_win(hwnd, |e| {
            e.navigate(Some(dir.clone()), true);
            e.sort_by(SortKey::Name, false);
            f(e, &dir);
        })
        .unwrap();
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn foco(e: &Explorer) -> &str {
        e.focused().map_or("", |x| x.name.as_str())
    }

    fn lendo(e: &mut Explorer, abrir: Option<(PathBuf, bool)>) -> std::sync::mpsc::Sender<Lista> {
        let (tx, rx) = channel();
        e.lendo = Some(Leitura { rx, abrir, depois: Depois::default(), de_novo: false });
        tx
    }

    #[test]
    fn selecao_e_renomear_seguem_o_arquivo() {
        com_janela("marcas", &["b.txt", "c.txt", "d.txt"], |e, dir| {
            e.selecionar_caminho(&dir.join("c.txt"));
            e.click_item(2, true, false); // c e d
            e.anchor = Some(1);
            e.begin_rename(); // no d
            e.multi = [1, 2].into();
            // chegam itens que entram na frente (busca nas subpastas, download...)
            std::fs::write(dir.join("a.txt"), "").unwrap();
            e.refresh();
            assert_eq!(foco(e), "d.txt");
            assert_eq!(e.edit, Some(Edit::Rename(3)));
            assert_eq!(e.selected_paths(), [dir.join("c.txt"), dir.join("d.txt")]);
            // outra ordem: os mesmos arquivos
            e.sort_by(SortKey::Name, true);
            assert_eq!((foco(e), e.edit), ("d.txt", Some(Edit::Rename(0))));
            assert_eq!(e.selected_paths().len(), 2);
            // confirma: renomeia o d, não o que está no lugar dele
            e.text = "z.txt".into();
            e.commit_rename();
            assert!(dir.join("z.txt").exists() && !dir.join("d.txt").exists() && dir.join("a.txt").exists());
            assert_eq!(foco(e), "z.txt");
            // apagado por fora enquanto renomeava: a edição acaba, não passa para o vizinho
            e.begin_rename();
            std::fs::remove_file(dir.join("z.txt")).unwrap();
            e.refresh();
            assert_eq!((e.edit, foco(e)), (None, ""));
        });
    }

    #[test]
    fn clique_que_confirma_o_nome_pega_o_item_clicado() {
        com_janela("clique", &["a.txt", "b.txt", "c.txt"], |e, dir| {
            e.selecionar_caminho(&dir.join("a.txt"));
            e.begin_rename();
            e.text = "z.txt".into();
            e.draw();
            let _ = e.r.save_png(&dir.join("q.png").to_string_lossy());
            let r = e.hits.iter().find(|(_, h)| *h == Hit::Row(1)).unwrap().0;
            e.mouse_down(r.x + 60.0, r.y + r.h / 2.0);
            assert!(dir.join("z.txt").exists());
            assert_eq!(e.selected_paths(), [dir.join("b.txt")]);
        });
    }

    #[test]
    fn pasta_lenta_nao_troca_antes_de_chegar() {
        com_janela("lenta", &["a.txt"], |e, dir| {
            let sub = dir.join("sub");
            std::fs::create_dir(&sub).unwrap();
            std::fs::write(sub.join("x.txt"), "").unwrap();
            e.refresh();
            let tx = lendo(e, Some((sub.clone(), true)));
            e.quando_listar(Depois { foco: Some(sub.join("x.txt")), ..Default::default() });
            e.lista_chegou();
            assert_eq!(e.path.as_deref(), Some(dir), "ainda não chegou: fica onde está");
            e.draw();
            let _ = e.r.save_png(&dir.join("q.png").to_string_lossy());
            tx.send(fs::list(&sub, &[])).unwrap();
            e.lista_chegou();
            assert_eq!((e.path.as_deref(), foco(e)), (Some(sub.as_path()), "x.txt"));
            assert!(e.lendo.is_none());
            e.go_back();
            assert_eq!(e.path.as_deref(), Some(dir));
            // não abriu: avisa e continua na pasta
            let tx = lendo(e, Some((sub.clone(), true)));
            tx.send(Err("Pasta não encontrada".into())).unwrap();
            e.lista_chegou();
            assert_eq!((e.path.as_deref(), e.error.as_deref()), (Some(dir), Some("Pasta não encontrada")));
            // o aviso não some com a releitura, só com o prazo
            e.refresh();
            assert!(e.error.is_some());
            e.erro_venceu();
            assert!(e.error.is_none());
        });
    }

    #[test]
    fn reabre_a_aba_fechada_e_espia_pasta() {
        com_janela("abas", &["a.txt", "b.txt"], |e, dir| {
            let sub = dir.join("sub");
            std::fs::create_dir(&sub).unwrap();
            std::fs::write(sub.join("x.txt"), "").unwrap();
            e.new_tab(Some(sub.clone()));
            e.navigate(Some(dir.to_path_buf()), true);
            e.selecionar_caminho(&dir.join("b.txt"));
            e.close_tab(1);
            assert_eq!(e.tabs.len(), 1);
            e.reabrir_aba();
            assert_eq!((e.tabs.len(), e.active, e.path.as_deref(), foco(e)), (2, 1, Some(dir), "b.txt"));
            e.go_back();
            assert_eq!(e.path.as_deref(), Some(sub.as_path()), "o histórico voltou junto");
            e.go_up();
            assert_eq!(foco(e), "sub");
            e.update_preview(false);
            assert!(matches!(&e.preview_kind, PreviewKind::Folder(p) if p.files == 1));
            e.inverter_selecao();
            assert_eq!(e.selected_paths(), [dir.join("a.txt"), dir.join("b.txt")]);
        });
    }

    #[test]
    fn clique_vence_a_selecao_que_estava_a_espera() {
        com_janela("espera", &["a.txt", "b.txt"], |e, dir| {
            let tx = lendo(e, None);
            e.quando_listar(Depois { foco: Some(dir.join("b.txt")), renomear: true, ..Default::default() });
            e.click_item(0, false, false);
            tx.send(fs::list(dir, &[])).unwrap();
            e.lista_chegou();
            assert_eq!((foco(e), e.edit), ("a.txt", None));
            let pai = dir.parent().unwrap().to_path_buf();
            let tx = lendo(e, Some((pai.clone(), true)));
            e.quando_listar(Depois { foco: Some(dir.to_path_buf()), ..Default::default() });
            e.click_item(1, false, false);
            tx.send(fs::list(&pai, &[])).unwrap();
            e.lista_chegou();
            assert_eq!((e.path.as_deref(), e.selected_paths().len()), (Some(pai.as_path()), 0));
        });
    }

    #[test]
    fn endereco_que_demora_e_lista_que_perde_itens() {
        com_janela("procura", &["a.txt", "b.txt"], |e, dir| {
            let pede = |e: &mut Explorer, abrir| {
                let (tx, rx) = channel();
                e.procura = Some(Procura { rx, texto: "x".into(), abrir });
                tx
            };
            pede(e, false).send(Destino::Arquivo(dir.join("b.txt"))).unwrap();
            e.lista_chegou();
            assert_eq!((foco(e), e.procura.is_none()), ("b.txt", true));
            // começou a digitar na busca: o "não encontrei" não toma o campo
            let tx = pede(e, false);
            e.edit = Some(Edit::Search);
            tx.send(Destino::Nada).unwrap();
            e.lista_chegou();
            assert!(e.edit == Some(Edit::Search) && e.error.is_some());
            // foi para outro lugar: a resposta atrasada não leva de volta
            let tx = pede(e, false);
            e.refresh();
            e.navigate(Some(dir.to_path_buf()), true);
            assert!(tx.send(Destino::Computador).is_err());
            // cesta e marcadores: o que não existe mais sai da lista
            e.show_list(vec![dir.join("a.txt"), dir.join("b.txt"), dir.join("nao")], "na cesta".into(), "cesta".into());
            assert!(e.view.len() == 2 && e.deep.as_ref().unwrap().done);
            std::fs::remove_file(dir.join("a.txt")).unwrap();
            e.refresh();
            assert_eq!(e.all.len(), 1);
        });
    }

    #[test]
    fn abas_voltam_como_estavam() {
        let p = |t: &str| Some(PathBuf::from(t));
        let abas = vec![p(r"C:\Ação e reação"), None, p("::{20D04FE0}\\celular"), p(r"D:\")];
        // a do celular sai, e a ativa continua sendo a mesma
        let t = abas_texto(&abas, 3).unwrap();
        assert_eq!(abas_de(&t), Some((vec![abas[0].clone(), None, abas[3].clone()], 2)));
        assert_eq!(abas_texto(&abas[2..3], 0), None);
        for ruim in ["", "0\n", "x\nC:\\", "5\nC:\\\n"] {
            assert_eq!(abas_de(ruim), None, "{ruim:?}");
        }
        com_janela("abas-voltam", &["a.txt"], |e, dir| {
            assert!(!e.lembra);
            e.com_abas(Some((vec![None, Some(dir.to_path_buf()), None], 1)));
            assert_eq!((e.lembra, e.tabs.len(), e.active, e.path.as_deref()), (true, 3, 1, Some(dir)));
            e.switch_tab(0);
            assert!(e.path.is_none());
            e.switch_tab(1);
            assert_eq!(e.path.as_deref(), Some(dir));
        });
    }

    #[test]
    fn mapa_na_janela() {
        com_janela("mapa", &["a.txt", "b.png"], |e, dir| {
            std::fs::create_dir(dir.join("pasta")).unwrap();
            std::fs::write(dir.join("pasta/x.bin"), vec![0u8; 60_000]).unwrap();
            std::fs::write(dir.join("a.txt"), vec![0u8; 30_000]).unwrap();
            std::fs::write(dir.join("c.zip"), vec![0u8; 20_000]).unwrap();
            e.refresh();
            e.alternar_mapa();
            let pinta = |e: &mut Explorer| {
                e.draw();
                let _ = e.r.save_png(&dir.join("q.tmp").to_string_lossy());
            };
            let t = std::time::Instant::now();
            while e.medindo() && t.elapsed().as_secs() < 10 {
                std::thread::sleep(Duration::from_millis(10));
            }
            pinta(e);
            let nome = |e: &Explorer, i: usize| e.all[e.view[i]].name.clone();
            let nomes: Vec<String> = e.mapa_lugares.iter().map(|b| nome(e, b.0)).collect();
            // b.png (5 bytes) é pequeno demais para um bloco
            assert_eq!(nomes, ["pasta", "a.txt", "c.zip"]);
            assert_eq!(e.max_scroll(), 0.0);
            // clique no bloco escolhe o item certo; Shift só acrescenta o clicado
            let meio = |r: Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
            let ((_, r0), (i1, _), (i2, _)) = (e.mapa_lugares[0], e.mapa_lugares[1], e.mapa_lugares[2]);
            let (x, y) = meio(r0);
            e.mouse_down(x, y);
            assert_eq!(e.selected_paths(), [dir.join("pasta")]);
            e.click_item(i2, false, true);
            assert!(e.multi.len() == 2 && !e.multi.contains(&i1));
            // as setas andam pelos blocos: à direita do maior fica outro
            e.click_item(e.mapa_lugares[0].0, false, false);
            assert!(e.key(VK_RIGHT.0, false) && e.sel != Some(e.mapa_lugares[0].0));
            // renomear o que não tem bloco: a caixa aparece e é do arquivo certo
            assert!(e.selecionar_caminho(&dir.join("b.png")));
            e.begin_rename();
            pinta(e);
            let i = e.sel.unwrap();
            assert!(e.edit == Some(Edit::Rename(i)) && nome(e, i) == "b.png" && e.hits.iter().any(|h| h.1 == Hit::Row(i)));
            e.edit = None;
            pinta(e);
            // duplo clique entra, e o mapa segue ligado
            e.double_click(x, y);
            assert!(e.path.as_deref() == Some(&dir.join("pasta")) && e.no_mapa());
            e.go_back();
            e.alternar_mapa();
            pinta(e);
            assert!(!e.no_mapa() && e.mapa_lugares.len() < e.view.len());
        });
    }

    #[test]
    fn filtros_na_janela() {
        com_janela("filtros", &["praia.jpg", "praia.txt", "conta.pdf"], |e, dir| {
            std::fs::create_dir(dir.join("sub")).unwrap();
            std::fs::write(dir.join("sub").join("neve.png"), "").unwrap();
            e.refresh();
            let nomes = |e: &Explorer| e.view.iter().map(|&k| e.all[k].name.clone()).collect::<Vec<_>>();
            let clica = |e: &mut Explorer, h: Hit| {
                e.draw();
                let _ = e.r.save_png(&dir.join("q.tmp").to_string_lossy());
                let r = e.hits.iter().rev().find(|x| x.1 == h).unwrap_or_else(|| panic!("sem {h:?}")).0;
                e.mouse_down(r.x + r.w / 2.0, r.y + r.h / 2.0);
            };
            clica(e, Hit::Filtros);
            clica(e, Hit::Filtro(0)); // imagens
            assert_eq!(nomes(e), ["praia.jpg"]);
            assert!(e.painel_filtros, "escolher não fecha o painel");
            // com subpastas, pela thread
            clica(e, Hit::FiltroOnde(true));
            let gen = e.deep.as_ref().unwrap().gen;
            for _ in 0..200 {
                e.deep_arrived(gen);
                if e.deep.as_ref().unwrap().done {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(nomes(e), ["neve.png", "praia.jpg"]);
            clica(e, Hit::FiltroOnde(false));
            assert_eq!(nomes(e), ["praia.jpg"]);
            // o clique no fundo do painel não chega na lista; fora dele, fecha
            // o que foi escolhido em "onde" continua valendo ao trocar de filtro
            clica(e, Hit::FiltroOnde(true));
            clica(e, Hit::Filtro(0));
            assert!(e.deep.is_none() && e.filtros.is_empty() && e.subpastas);
            clica(e, Hit::Filtro(0));
            assert!(e.deep.is_some());
            clica(e, Hit::FiltroOnde(false));
            e.draw();
            let _ = e.r.save_png(&dir.join("q.tmp").to_string_lossy());
            let p = e.hits.iter().find(|x| x.1 == Hit::FiltroFundo).unwrap().0;
            e.mouse_down(p.x + 4.0, p.y + p.h / 2.0);
            assert!(e.painel_filtros && e.filtros.len() == 1);
            e.mouse_down(p.x - 4.0, p.y + p.h - 4.0);
            assert!(!e.painel_filtros);
            clica(e, Hit::FiltroTira(0));
            assert!(e.filtros.is_empty() && e.sobra_de_etiqueta());
            // digitado: vira etiqueta no espaço, e o nome continua valendo
            e.edit = Some(Edit::Search);
            for c in "tipo:jpg,txt praia".chars() {
                e.char_in(c as u32);
            }
            assert_eq!((e.search.as_str(), e.filtros.len()), ("praia", 2));
            assert_eq!(nomes(e), ["praia.jpg", "praia.txt"]);
            e.navigate(Some(dir.join("sub")), true);
            assert!(e.filtros.is_empty() && e.view.len() == 1, "outra pasta começa sem filtro");
        });
    }

    /// Endereço reservado para documentação: ninguém responde, como um servidor desligado.
    #[test]
    #[ignore = "usa a rede"]
    fn servidor_desligado_nao_trava() {
        com_janela("rede", &["a.txt"], |e, dir| {
            let vivo = dir.join("a.txt");
            OFFSCREEN.with(|o| o.set(false));
            let mut mede = |nome: &str, f: &mut dyn FnMut(&mut Explorer)| {
                let t = std::time::Instant::now();
                f(e);
                let d = t.elapsed();
                println!("{nome}: {d:?}, lendo: {}", e.lendo.is_some());
                assert!(d < Duration::from_millis(600), "{nome} travou: {d:?}");
                assert!(e.lendo.is_some(), "falhou rápido: não provou nada");
            };
            mede("entrar", &mut |e| e.navigate(Some(r"\\192.0.2.1\x".into()), true));
            mede("desenhar", &mut |e| e.draw());
            mede("aba", &mut |e| e.navigate(Some(r"\\192.0.2.1\y\z".into()), false));
            mede("desenhar a aba", &mut |e| e.draw());
            mede("atualizar", &mut |e| e.refresh());
            let morto = PathBuf::from(r"\\192.0.2.1\w\a.txt");
            let mut solta = |nome: &str, ok: &dyn Fn(&Explorer) -> bool, f: &mut dyn FnMut(&mut Explorer)| {
                let t = std::time::Instant::now();
                f(e);
                let d = t.elapsed();
                println!("{nome}: {d:?}");
                assert!(d < Duration::from_millis(600), "{nome} travou: {d:?}");
                assert!(ok(e), "{nome}: falhou rápido, não provou nada");
            };
            solta("colar endereço", &|e| e.procura.is_some(), &mut |e| e.abrir_colado(r"\\192.0.2.1\v\b.txt"));
            solta("desenhar", &|e| e.procura.is_some(), &mut |e| e.draw());
            let vivo = vivo.clone();
            solta("lista", &|e| e.view.len() == 1 && e.deep.as_ref().is_some_and(|d| !d.done), &mut |e| e.show_list(vec![morto.clone(), vivo.clone()], "x".into(), "x".into()));
            e.all.push(Entry { path: morto.clone(), ..e.all[0].clone() });
            let mut solta = |f: &mut dyn FnMut(&mut Explorer)| {
                let t = std::time::Instant::now();
                f(e);
                assert!(t.elapsed() < Duration::from_millis(600), "{:?}", t.elapsed());
            };
            solta(&mut |e| e.refresh());
            solta(&mut |e| drop(e.menu_extras(&[morto.clone()])));
            assert!(e.deep.as_ref().unwrap().conferindo.is_some());
            OFFSCREEN.with(|o| o.set(true));
        });
    }

    #[test]
    fn releitura_lenta_nao_acumula() {
        com_janela("fila", &["a.txt"], |e, dir| {
            let tx = lendo(e, None);
            let velha = fs::list(dir, &[]);
            std::fs::write(dir.join("b.txt"), "").unwrap();
            e.refresh(); // chegou pedido no meio: não começa outra leitura
            assert!(e.lendo.as_ref().unwrap().de_novo);
            e.quando_listar(Depois { foco: Some(dir.join("b.txt")), ..Default::default() });
            tx.send(velha).unwrap();
            e.lista_chegou();
            assert_eq!((e.view.len(), foco(e)), (2, "b.txt"));
            // começou a renomear: a pasta que ia abrir desiste
            let _tx = lendo(e, Some((dir.join("x"), true)));
            e.begin_rename();
            assert!(e.lendo.is_none() && matches!(e.edit, Some(Edit::Rename(_))));
        });
    }
}
