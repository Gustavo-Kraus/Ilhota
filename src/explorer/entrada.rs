//! Entrada: mouse (clique, arrasto, roda) e teclado, inclusive a digitação nos
//! campos (endereço, busca, renomear).

use super::*;

impl Explorer {
    // ---------- entrada ----------

    pub(super) fn mouse_down(&mut self, x: f32, y: f32) {
        let (ctrl, shift) = self.ctrl_shift();
        let mut hit = self.hit(x, y);
        if let Some(Edit::Rename(_)) = self.edit {
            if !matches!(hit, Some(Hit::Row(i)) if Some(Edit::Rename(i)) == self.edit) {
                // confirmar muda a ordem da lista: o clique continua sendo do item que estava ali
                let clicado = if let Some(Hit::Row(i)) = hit { self.view.get(i).map(|&k| self.all[k].path.clone()) } else { None };
                self.commit_rename();
                if let Some(p) = clicado {
                    hit = self.view.iter().position(|&k| self.all[k].path == p).map(Hit::Row);
                }
            }
        } else if self.edit.is_some() && !matches!(hit, Some(Hit::Address) | Some(Hit::Search) | Some(Hit::PickName)) {
            self.edit = None;
        }
        // clicar fora do painel de filtros fecha ele
        if self.painel_filtros && !matches!(hit, Some(Hit::Filtros | Hit::FiltroFundo | Hit::Filtro(_) | Hit::FiltroLimpa | Hit::FiltroOnde(_))) {
            self.abrir_filtros(false);
        }
        // um botão da janela apertado antes e solto fora não age mais
        self.win_press = None;
        match hit {
            Some(h @ (Hit::WinMin | Hit::WinMax | Hit::WinClose)) => self.win_press = Some(h),
            Some(Hit::Undo) => self.do_undo(),
            Some(Hit::Crumb(k)) => match self.crumb_paths.get(k).cloned() {
                Some(Some(p)) if Some(&p) != self.path.as_ref() => self.navigate(Some(p), true),
                // a migalha 0 sem caminho é "Este Computador"
                Some(None) if k == 0 && self.path.is_some() => self.navigate(None, true),
                // a pasta atual (a última): edita o endereço
                Some(_) if k + 1 == self.crumb_paths.len() => self.editar_endereco(),
                _ => {}
            },
            Some(Hit::Cmd(c)) => match c {
                0 => self.new_folder(),
                1 => self.verb("cut", true),
                2 => self.verb("copy", true),
                3 => self.paste(),
                4 => self.begin_rename(),
                5 => {
                    if let Some(folder) = self.path.clone() {
                        let items = self.selected_paths();
                        self.menu_action(shell::EXTRA_FIRST + 0x30, &folder, &items);
                    }
                }
                6 => self.delete_selected(),
                7 => {
                    let sel = self.selected_paths();
                    basket_add(&sel);
                    self.refresh_caches();
                }
                _ => {}
            },
            Some(Hit::Sort) => self.avisador()(WM_SORTMENU, 0),
            #[cfg(target_os = "linux")]
            Some(Hit::Parar) => self.parar_trabalho(),
            Some(Hit::CleanNow) => self.cleanup_now(),
            Some(Hit::BasketMove) => self.basket_drop(true),
            Some(Hit::BasketCopy) => self.basket_drop(false),
            Some(Hit::BasketClear) => {
                basket_clear();
                self.refresh_caches();
                if self.deep.as_ref().is_some_and(|d| d.query == "cesta") {
                    self.end_deep();
                }
                self.invalidate();
            }
            Some(Hit::CleanShow) => {
                if let Some((items, _)) = self.cleanup.take() {
                    self.show_list(items.into_iter().map(|(p, _)| p).collect(), "para limpar (Delete manda para a Lixeira)".into(), "limpeza".into());
                }
            }
            Some(Hit::CleanLater) => {
                batch::snooze_cleanup();
                self.cleanup = None;
                self.invalidate();
            }
            Some(Hit::UndoClose) => {
                self.undo = None;
                self.invalidate();
            }
            Some(Hit::Back) => self.go_back(),
            Some(Hit::Fwd) => self.go_fwd(),
            Some(Hit::Up) => self.go_up(),
            Some(Hit::Refresh) => {
                self.refresh();
                self.preview_path = None;
                self.update_preview(false);
            }
            Some(Hit::Address) => {
                if self.edit == Some(Edit::Address) {
                    self.text_all = false;
                } else {
                    self.editar_endereco();
                }
            }
            Some(Hit::Search) => {
                self.procura = None;
                if self.edit != Some(Edit::Search) {
                    self.caret = self.search.chars().count();
                    self.edit = Some(Edit::Search);
                }
            }
            Some(Hit::Filtros) => self.abrir_filtros(!self.painel_filtros),
            Some(Hit::FiltroFundo) => {}
            Some(Hit::Filtro(i)) => self.alternar_filtro(i),
            Some(Hit::FiltroTira(i)) => self.tirar_filtro(i),
            Some(Hit::FiltroLimpa) => self.limpar_filtros(),
            Some(Hit::FiltroOnde(b)) => self.procurar_em(b),
            Some(Hit::ToggleHidden) if !self.no_mapa() => {
                self.show_hidden = !self.show_hidden;
                self.resort();
            }
            Some(Hit::ToggleHidden) => {}
            Some(Hit::ToggleView) => self.toggle_view(),
            Some(Hit::ToggleMapa) => self.alternar_mapa(),
            Some(Hit::TogglePreview) => self.set_preview_visible(!self.show_preview),
            Some(Hit::ClosePreview) if self.look => self.set_look(false),
            Some(Hit::LookBg) => self.set_look(false),
            Some(Hit::ClosePreview) => self.set_preview_visible(false),
            Some(Hit::Tab(i)) => {
                if i != self.active {
                    self.switch_tab(i);
                }
                self.tab_drag = Some(i);
            }
            Some(Hit::TabClose(i)) => self.close_tab(i),
            Some(Hit::NewTab) => self.new_tab(self.path.clone()),
            Some(Hit::Side(i)) => match self.side.get(i).cloned() {
                Some(Side::Item { tag: Some(BASKET_TAG), .. }) => self.show_basket(),
                Some(Side::Item { tag: Some(c), .. }) => self.show_tag(c),
                Some(Side::Item { path, .. }) => self.navigate(path, true),
                _ => {}
            },
            Some(Hit::Header(k)) => {
                if self.sort == k {
                    self.desc = !self.desc;
                } else {
                    self.sort = k;
                    self.desc = matches!(k, SortKey::Modified | SortKey::Size);
                }
                *LAST_SORT.lock().unwrap() = Some((self.sort, self.desc));
                self.resort();
            }
            Some(Hit::Row(i)) => {
                // clicar num item já selecionado (sem Ctrl/Shift) pode ser o começo de um arrasto
                if self.multi.contains(&i) && !ctrl && !shift {
                    self.esquece_espera();
                    self.sel = Some(i);
                } else {
                    self.click_item(i, ctrl, shift);
                }
                self.press = Some((x, y, i));
                self.pick_seguir();
            }
            Some(Hit::Drive(i)) => self.set_single(i),
            Some(Hit::Content) => {
                if !ctrl {
                    self.esquece_espera();
                    self.clear_sel();
                    self.timer(T_PREVIEW, 60);
                }
            }
            Some(Hit::PickOk) => self.pick_confirmar(),
            Some(Hit::PickCancel) => self.pick_cancelar(),
            Some(Hit::PickName) => {
                self.caret = self.pick_name.chars().count();
                self.edit = Some(Edit::Name);
            }
            Some(Hit::DownloadPreview) => self.update_preview(true),
            Some(Hit::PeekItem(j)) => {
                // pasta: entra nela; arquivo só abre no duplo clique (como na lista)
                if let PreviewKind::Folder(peek) = &self.preview_kind {
                    if let Some(e) = peek.items.get(j).filter(|e| e.is_dir).cloned() {
                        self.navigate(Some(e.path), true);
                    }
                }
            }
            None => {}
        }
        self.invalidate();
    }

    pub(super) fn mouse_up(&mut self, x: f32, y: f32) {
        self.tab_drag = None;
        // botões da janela: age ao soltar em cima (como os do Windows)
        let pressed = self.win_press.take();
        if let (Some(h), Some(now)) = (pressed, self.hit(x, y)) {
            if h == now {
                self.win_action(h);
            }
        }
        // clique simples num item que já fazia parte da seleção: fica só ele
        if let Some((px, py, i)) = self.press.take() {
            let (ctrl, shift) = self.ctrl_shift();
            if !ctrl && !shift && (x - px).abs() < DRAG_START * self.s && (y - py).abs() < DRAG_START * self.s && self.multi.len() > 1 && self.multi.contains(&i) {
                self.set_single(i);
            }
        }
    }

    /// Devolve os arquivos a arrastar quando o mouse andou o bastante com o botão apertado.
    pub(super) fn drag_check(&mut self, x: f32, y: f32) -> Option<(PathBuf, Vec<PathBuf>)> {
        // arrastando uma aba: troca de lugar com a que está embaixo
        if let Some(i) = self.tab_drag {
            if let Some(Hit::Tab(j)) = self.hit(x, y) {
                if j != i && j < self.tabs.len() {
                    self.save_tab();
                    self.tabs.swap(i, j);
                    if self.active == i {
                        self.active = j;
                    } else if self.active == j {
                        self.active = i;
                    }
                    self.tab_drag = Some(j);
                    self.grava_abas();
                    self.invalidate();
                }
            }
            return None;
        }
        let (px, py, _) = self.press?;
        if (x - px).abs() < DRAG_START * self.s && (y - py).abs() < DRAG_START * self.s {
            return None;
        }
        self.press = None;
        let folder = self.path.clone()?;
        let items = self.selected_paths();
        // busca e cesta: o arrasto do Windows procura todos na pasta do primeiro
        #[cfg(windows)]
        if self.deep.is_some() && !shell::mesma_pasta(&items) {
            self.error = Some("Os itens estão em pastas diferentes".into());
            self.invalidate();
            return None;
        }
        (!items.is_empty()).then_some((folder, items))
    }

    fn toggle_view(&mut self) {
        if self.no_mapa() {
            return self.alternar_mapa(); // volta ao modo de antes
        }
        self.mode = if self.mode == ViewMode::List { ViewMode::Grid } else { ViewMode::List };
        *LAST_MODE.lock().unwrap() = Some(self.mode);
        self.scroll = 0.0;
        self.icones_de_novo();
        self.ensure_visible();
        self.invalidate();
    }

    /// Os ícones vêm no tamanho certo para cada modo.
    pub(super) fn icones_de_novo(&mut self) {
        #[cfg(target_os = "linux")]
        {
            for k in ["dir", "e:", "p:"] {
                self.r.remove_prefix(k);
            }
            self.icones.nova_geracao();
        }
    }

    pub(super) fn double_click(&mut self, x: f32, y: f32) {
        if self.sobra_de_etiqueta() {
            return;
        }
        match self.hit(x, y) {
            Some(Hit::Row(i)) | Some(Hit::Drive(i)) => {
                self.set_single(i);
                self.open_selected();
            }
            // arquivo da prévia de pasta: abre (o clique simples não abre)
            Some(Hit::PeekItem(j)) => {
                if let PreviewKind::Folder(peek) = &self.preview_kind {
                    if let Some(e) = peek.items.get(j).filter(|e| !e.is_dir) {
                        match self.pick {
                            Some(p) => {
                                let v = e.path.to_string_lossy().to_string();
                                self.pick_enviar(p, &v);
                            }
                            None => shell::open(&e.path),
                        }
                    }
                }
            }
            // botões de filtro: dois cliques rápidos são dois cliques
            Some(Hit::Filtro(_) | Hit::FiltroOnde(_) | Hit::Filtros) => self.mouse_down(x, y),
            // duplo clique no vazio da barra de abas (não sobre o nome de uma aba): nova aba
            None if y < TABS_H * self.s => self.new_tab(self.path.clone()),
            _ => {}
        }
    }

    pub(super) fn middle_click(&mut self, x: f32, y: f32) {
        match self.hit(x, y) {
            Some(Hit::Row(i)) => {
                if let Some(e) = self.view.get(i).map(|&k| self.all[k].clone()) {
                    if e.is_dir {
                        let keep = self.active;
                        self.new_tab(Some(e.path));
                        self.switch_tab(keep); // abre em segundo plano
                    }
                }
            }
            Some(Hit::Side(i)) => {
                if let Some(Side::Item { path, tag: None, .. }) = self.side.get(i).cloned() {
                    let keep = self.active;
                    self.new_tab(path);
                    self.switch_tab(keep);
                }
            }
            Some(Hit::Tab(i)) => self.close_tab(i),
            _ => {}
        }
    }

    pub(super) fn wheel(&mut self, delta: i16, x: f32, y: f32) {
        let l = self.layout();
        // em cima da lateral rola a lateral; se ela cabe inteira, segue rolando a lista como antes
        let side_h = side_content_h(&self.side, self.s);
        let on_look = self.look && l.preview.contains(x, y);
        if l.side.contains(x, y) && !on_look && side_h > l.side.h {
            let step = SIDE_ROW * self.s * 3.0 * (delta as f32 / 120.0);
            self.side_scroll = clamp_scroll(self.side_scroll - step, side_h, l.side.h);
            self.invalidate();
            return;
        }
        // Ctrl+roda: miniaturas (para cima) ou lista
        if self.ctrl_shift().0 {
            if delta != 0 && !self.no_mapa() && (delta > 0) != (self.mode == ViewMode::Grid) {
                self.toggle_view();
            }
            return;
        }
        let (rh, _) = self.row_metrics(&l);
        let step = rh * if self.grid() { 1.0 } else { 3.0 } * (delta as f32 / 120.0);
        self.scroll = (self.scroll - step).clamp(0.0, self.max_scroll());
        self.invalidate();
    }

    pub(super) fn mouse_move(&mut self, x: f32, y: f32) {
        let h = self.hit(x, y).filter(|h| *h != Hit::Content);
        if h != self.hover {
            self.hover = h;
            self.invalidate();
        }
    }

    /// O texto da busca mudou: sai da busca nas subpastas e agenda a nova (depois de 600 ms).
    fn search_changed(&mut self) {
        if self.deep.is_some() {
            self.end_deep(); // voltou a digitar: filtra a pasta de novo
        }
        self.resort();
        // parou de digitar: procura nas subpastas também
        self.parar_timer(T_DEEP);
        if self.busca_basta() {
            self.timer(T_DEEP, 600);
        }
    }

    /// No meio de digitar um nome com a lista em foco.
    fn digitando(&self) -> bool {
        self.digitado.as_ref().is_some_and(|(_, t)| t.elapsed().as_millis() < 900)
    }

    pub(super) fn char_in(&mut self, ch: u32) {
        let Some(edit) = self.edit else {
            // digitar com a lista em foco pula para o nome que começa assim
            // (o espaço, fora do meio de um nome, é da visualização rápida)
            let Some(c) = char::from_u32(ch).filter(|c| !c.is_control() && (*c != ' ' || self.digitando())) else { return };
            let mut t = if self.digitando() { self.digitado.take().map(|d| d.0).unwrap_or_default() } else { String::new() };
            t.extend(c.to_lowercase());
            if self.path.is_some() {
                let nomes: Vec<&str> = self.view.iter().map(|&k| self.all[k].name.as_str()).collect();
                if let Some(i) = achar_nome(&nomes, self.sel, &t) {
                    self.set_single(i);
                }
            }
            self.digitado = Some((t, std::time::Instant::now()));
            return;
        };
        match ch {
            0x0D => match edit {
                Edit::Address => {
                    let t = limpar_caminho(&self.text).to_string();
                    self.ir_para_texto(t, true);
                }
                Edit::Search => {
                    // Enter: procura também em todas as subpastas
                    self.edit = None;
                    // só Enter, sem texto, na cesta ou num marcador: continua nela
                    if self.search.trim().is_empty() && self.deep.as_ref().is_some_and(|d| d.label.is_some()) {
                        self.invalidate();
                        return;
                    }
                    self.guarda_digitados();
                    self.start_deep();
                }
                Edit::Rename(_) => self.commit_rename(),
                Edit::Batch => self.commit_batch(),
                Edit::Name => {
                    self.edit = None;
                    self.pick_confirmar();
                }
            },
            0x1B => {
                if edit == Edit::Search {
                    self.search.clear();
                    if self.deep.is_some() {
                        self.end_deep();
                    }
                    self.resort();
                }
                self.edit = None;
            }
            // endereço: Ctrl+C e Ctrl+X levam o texto inteiro do campo
            0x03 | 0x18 if edit == Edit::Address => {
                if !self.text.is_empty() && crate::set_clipboard(&self.text) && ch == 0x18 {
                    self.text.clear();
                    self.caret = 0;
                    self.text_all = false;
                }
            }
            // Ctrl+V com tudo selecionado (ou campo vazio): cola e abre
            0x16 if edit == Edit::Address && (self.text_all || self.text.is_empty()) => self.colar_e_abrir(),
            // Ctrl+Backspace: o edit_char escreveria um caractere DEL
            0x7F if edit == Edit::Address => {}
            _ => {
                // letra ou Backspace com tudo selecionado: substitui tudo
                if edit == Edit::Address && self.text_all && (ch >= 0x20 || ch == 0x08) {
                    self.text.clear();
                    self.caret = 0;
                    self.text_all = false;
                }
                if edit == Edit::Search {
                    crate::edit_char(&mut self.search, &mut self.caret, ch);
                    if ch == 0x20 && self.search.ends_with(' ') {
                        self.guarda_digitados();
                    }
                    self.clear_sel();
                    self.scroll = 0.0;
                    self.search_changed();
                } else if edit == Edit::Name {
                    crate::edit_char(&mut self.pick_name, &mut self.caret, ch);
                } else {
                    crate::edit_char(&mut self.text, &mut self.caret, ch);
                }
            }
        }
        self.invalidate();
    }

    /// "cmd", "powershell", "pwsh" ou "wt" digitado no endereço: abre o terminal nesta
    /// pasta, como no Explorer. Devolve se era um deles.
    #[cfg(windows)]
    fn abrir_terminal(&mut self, t: &str) -> bool {
        use std::os::windows::process::CommandExt;
        let Some(nome) = ["cmd", "powershell", "pwsh", "wt"].into_iter().find(|n| t.eq_ignore_ascii_case(n)) else { return false };
        let mut c = std::process::Command::new(format!("{nome}.exe"));
        if let Some(p) = self.path.as_deref().filter(|p| !fs::is_shell(p)) {
            c.current_dir(p);
            if nome == "wt" {
                // ele abre na pasta do perfil, não na herdada; `;` separa comandos dele
                c.arg("-d").arg(p.to_string_lossy().replace(';', "\\;"));
            }
        }
        // CREATE_NEW_CONSOLE: a Ilhota não tem console para ele herdar
        if let Err(e) = c.creation_flags(0x10).spawn() {
            self.error = Some(format!("Não deu para abrir o {nome}: {}", if e.kind() == std::io::ErrorKind::NotFound { "não está instalado".into() } else { e.to_string() }));
        }
        true
    }

    /// Entra na edição do endereço com o caminho atual todo selecionado.
    pub(super) fn editar_endereco(&mut self) {
        self.procura = None;
        self.text = self.path.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
        self.caret = self.text.chars().count();
        self.text_all = !self.text.is_empty();
        self.edit = Some(Edit::Address);
    }

    pub(super) fn colar_e_abrir(&mut self) {
        if let Some(t) = crate::clipboard_text() {
            self.abrir_colado(&t);
        }
    }

    /// Abre o caminho colado: pasta entra, arquivo só é selecionado (nunca aberto).
    pub(super) fn abrir_colado(&mut self, colado: &str) {
        let t = limpar_caminho(colado);
        if t.is_empty() {
            return;
        }
        self.ir_para_texto(t.to_string(), false);
    }

    /// Descobre o que é o texto numa thread: um servidor desligado não trava a janela.
    fn ir_para_texto(&mut self, texto: String, abrir: bool) {
        self.desistir_de_abrir();
        self.edit = None;
        let t = texto.clone();
        match self.em_fundo(move || destino(&t)) {
            Ok(d) => self.chegou_destino(d, texto, abrir),
            Err(rx) => {
                self.procura = Some(Procura { rx, texto, abrir });
                self.timer(T_LISTA, 500);
            }
        }
        self.invalidate();
    }

    pub(super) fn chegou_destino(&mut self, d: Destino, texto: String, abrir: bool) {
        match d {
            Destino::Computador => self.navigate(None, true),
            Destino::Pasta(p) => self.navigate(Some(p), true),
            Destino::Arquivo(p) if abrir => shell::open(&p),
            Destino::Arquivo(p) => {
                if let Some(pasta) = p.parent() {
                    self.navigate(Some(pasta.to_path_buf()), true);
                    self.quando_listar(Depois { foco: Some(p), escolher: true, ..Default::default() });
                }
            }
            #[cfg(windows)]
            Destino::Nada if abrir && self.abrir_terminal(&texto) => {}
            Destino::Nada => {
                self.error = Some(format!("Não encontrei \"{texto}\""));
                // fica no campo para corrigir
                if self.edit.is_none() {
                    self.caret = texto.chars().count();
                    self.text = texto;
                    self.text_all = false;
                    self.edit = Some(Edit::Address);
                }
            }
        }
    }

    /// Teclas especiais. Devolve true se tratou.
    pub(super) fn key(&mut self, vk: u16, alt: bool) -> bool {
        let (ctrl, shift) = self.ctrl_shift();
        if alt {
            match vk {
                v if v == VK_LEFT.0 => self.go_back(),
                v if v == VK_RIGHT.0 => self.go_fwd(),
                v if v == VK_UP.0 => self.go_up(),
                v if v == VK_RETURN.0 => {
                    if let Some(e) = self.focused() {
                        let p = e.path.clone();
                        self.propriedades(&p);
                    }
                }
                v if v == 0x50 => self.set_preview_visible(!self.show_preview), // Alt+P (como o Explorer)
                0x44 => self.editar_endereco(),                                 // Alt+D
                _ => return false,
            }
            return true;
        }
        if vk == 0x46 && ctrl && shift {
            self.abrir_filtros(!self.painel_filtros);
            return true;
        }
        if let Some(edit) = self.edit {
            let target = match edit {
                Edit::Search => &mut self.search,
                Edit::Name => &mut self.pick_name,
                _ => &mut self.text,
            };
            let n = target.chars().count();
            if [VK_LEFT.0, VK_RIGHT.0, VK_HOME.0, VK_END.0].contains(&vk) {
                self.text_all = false;
            }
            match vk {
                v if v == VK_DELETE.0 && edit == Edit::Address && self.text_all => {
                    target.clear();
                    self.caret = 0;
                    self.text_all = false;
                }
                v if v == VK_LEFT.0 => self.caret = self.caret.saturating_sub(1),
                v if v == VK_RIGHT.0 => self.caret = (self.caret + 1).min(n),
                v if v == VK_HOME.0 => self.caret = 0,
                v if v == VK_END.0 => self.caret = n,
                v if v == VK_DELETE.0 => {
                    if self.caret < n {
                        let mut c: Vec<char> = target.chars().collect();
                        c.remove(self.caret);
                        *target = c.into_iter().collect();
                        if edit == Edit::Search {
                            self.search_changed();
                        }
                    }
                }
                // Ctrl+A: no endereço seleciona tudo; nos outros campos vai para o fim
                0x41 if ctrl => {
                    self.caret = n;
                    self.text_all = edit == Edit::Address && n > 0;
                }
                _ => return false,
            }
            self.invalidate();
            return true;
        }
        let n = self.item_count();
        let l = self.layout();
        let (rh, per) = self.row_metrics(&l);
        let page = ((l.list.h / rh).floor().max(1.0) as usize) * per;
        let cur = self.sel;
        let last = n.saturating_sub(1);
        // grade com a linha do tempo: as linhas mudam de tamanho a cada grupo
        if let Some(gg) = self.grid_groups(&l).filter(|_| n > 0) {
            let rows = (l.list.h / rh).floor().max(1.0) as usize;
            let to = match vk {
                v if v == VK_DOWN.0 => Some(cur.map(|i| gg.down(i).unwrap_or(i)).unwrap_or(0)),
                v if v == VK_UP.0 => Some(cur.map(|i| gg.up(i).unwrap_or(i)).unwrap_or(0)),
                v if v == VK_NEXT.0 => Some(cur.map(|i| gg.page(i, rows, true)).unwrap_or(0)),
                v if v == VK_PRIOR.0 => Some(cur.map(|i| gg.page(i, rows, false)).unwrap_or(0)),
                _ => None,
            };
            if let Some(to) = to {
                self.move_focus(to.min(last), shift);
                self.invalidate();
                return true;
            }
        }
        if self.no_mapa() {
            let para = match vk {
                v if v == VK_DOWN.0 => Some(self.bloco_vizinho(0.0, 1.0)),
                v if v == VK_UP.0 => Some(self.bloco_vizinho(0.0, -1.0)),
                v if v == VK_RIGHT.0 => Some(self.bloco_vizinho(1.0, 0.0)),
                v if v == VK_LEFT.0 => Some(self.bloco_vizinho(-1.0, 0.0)),
                v if v == VK_HOME.0 || v == VK_PRIOR.0 => Some(self.mapa_lugares.first().map(|b| b.0)),
                v if v == VK_END.0 || v == VK_NEXT.0 => Some(self.mapa_lugares.last().map(|b| b.0)),
                _ => None,
            };
            if let Some(para) = para {
                if let Some(i) = para.filter(|i| *i < n) {
                    self.move_focus(i, shift);
                }
                return true;
            }
        }
        match vk {
            v if v == VK_DOWN.0 && n > 0 => self.move_focus(cur.map(|i| (i + per).min(last)).unwrap_or(0), shift),
            v if v == VK_UP.0 && n > 0 => self.move_focus(cur.map(|i| i.saturating_sub(per)).unwrap_or(0), shift),
            v if v == VK_RIGHT.0 && n > 0 && self.grid() => self.move_focus(cur.map(|i| (i + 1).min(last)).unwrap_or(0), shift),
            v if v == VK_LEFT.0 && n > 0 && self.grid() => self.move_focus(cur.map(|i| i.saturating_sub(1)).unwrap_or(0), shift),
            v if v == VK_NEXT.0 && n > 0 => self.move_focus(cur.map(|i| (i + page).min(last)).unwrap_or(0), shift),
            v if v == VK_PRIOR.0 && n > 0 => self.move_focus(cur.map(|i| i.saturating_sub(page)).unwrap_or(0), shift),
            v if v == VK_HOME.0 && n > 0 => self.move_focus(0, shift),
            v if v == VK_END.0 && n > 0 => self.move_focus(last, shift),
            v if v == VK_RETURN.0 => self.open_selected(),
            v if v == VK_BACK.0 => self.go_up(),
            v if v == VK_F5.0 => {
                if let Some(p) = &self.path {
                    sizes::venceu(p, true);
                }
                self.refresh();
            }
            v if v == VK_F2.0 => self.begin_rename(),
            v if v == VK_DELETE.0 && shift => self.verb("delete", true),
            v if v == VK_DELETE.0 => self.delete_selected(),
            v if v == VK_SPACE.0 && self.digitando() => return false, // é do nome: chega em char_in
            v if v == VK_SPACE.0 => {
                let on = !self.look;
                self.set_look(on);
            }
            v if v == VK_ESCAPE.0 && self.painel_filtros => self.abrir_filtros(false),
            v if v == VK_ESCAPE.0 && self.look => self.set_look(false),
            v if v == VK_ESCAPE.0 && self.pick.is_some() => self.pick_cancelar(),
            v if v == VK_ESCAPE.0 => {
                if self.preview.is_some() {
                    self.close_preview(); // tira uma prévia que travou
                } else {
                    self.clear_sel();
                }
            }
            v if v == VK_TAB.0 && ctrl => {
                let n = self.tabs.len();
                let next = if shift { (self.active + n - 1) % n } else { (self.active + 1) % n };
                self.switch_tab(next);
            }
            // voltar e avançar do teclado
            0xA6 => self.go_back(),
            0xA7 => self.go_fwd(),
            0x41 if ctrl && shift => self.inverter_selecao(),
            0x41 if ctrl => self.select_all(),
            0x4C if ctrl => self.editar_endereco(),
            0x45 | 0x46 if ctrl => {
                if self.path.is_some() {
                    self.procura = None;
                    self.caret = self.search.chars().count();
                    self.edit = Some(Edit::Search);
                }
            }
            0x43 if ctrl && shift => {
                let t: Vec<String> = self.selected_paths().iter().map(|p| p.to_string_lossy().into_owned()).collect();
                if !t.is_empty() {
                    crate::set_clipboard(&t.join("\n"));
                }
            }
            0x43 if ctrl => self.verb("copy", true),
            0x58 if ctrl => self.verb("cut", true),
            0x56 if ctrl => self.paste(),
            0x5A if ctrl => self.do_undo(),
            0x42 if ctrl => {
                let sel = self.selected_paths();
                basket_add(&sel);
                self.refresh_caches();
            }
            0x4E if ctrl && shift => self.new_folder(),
            0x48 if ctrl && self.no_mapa() => {} // o mapa sempre mostra os ocultos
            0x48 if ctrl => {
                self.show_hidden = !self.show_hidden;
                self.resort();
            }
            0x50 if ctrl => self.set_preview_visible(!self.show_preview),
            0x54 if ctrl && shift => self.reabrir_aba(),
            0x54 if ctrl => self.new_tab(self.path.clone()),
            0x57 if ctrl => self.close_tab(self.active),
            0x4D if ctrl && shift => self.alternar_mapa(),
            0x31 if ctrl && shift => {
                if self.no_mapa() {
                    self.alternar_mapa();
                }
                if self.mode != ViewMode::Grid {
                    self.toggle_view();
                }
            }
            0x36 if ctrl && shift => {
                if self.no_mapa() {
                    self.alternar_mapa();
                }
                if self.mode != ViewMode::List {
                    self.toggle_view();
                }
            }
            _ => return false,
        }
        self.invalidate();
        true
    }

    #[cfg(windows)]
    pub(super) fn resized(&mut self) {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let _ = self.r.resize((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1));
        self.scroll = self.scroll.min(self.max_scroll());
        if self.layout().preview.w <= 0.0 {
            if self.preview.is_some() {
                self.close_preview();
            }
        } else if let Some(p) = &self.preview {
            p.set_rect(self.preview_host_rect());
        }
        self.invalidate();
    }
}

/// Item que começa com o que foi digitado, a partir do que está em foco. A mesma letra
/// repetida passa pelos nomes que começam com ela.
fn achar_nome(nomes: &[&str], sel: Option<usize>, t: &str) -> Option<usize> {
    let n = nomes.len();
    let c = t.chars().next()?;
    let busca = |t: &str, de: usize| (0..n).map(|j| (de + j) % n).find(|&i| nomes[i].to_lowercase().starts_with(t));
    let uma = t.chars().all(|x| x == c);
    // "aa" pode ser mesmo o começo de um nome ("Aarão")
    if !uma || t.chars().count() > 1 {
        if let Some(i) = busca(t, sel.unwrap_or(0)) {
            return Some(i);
        }
    }
    if uma { busca(c.encode_utf8(&mut [0; 4]), sel.map_or(0, |i| i + 1)) } else { None }
}

#[cfg(test)]
mod testes {
    use super::achar_nome;

    #[test]
    fn digitar_acha_o_nome() {
        let n = ["Abacaxi", "amora", "Banana", "bola 2", "bola 3"];
        assert_eq!(achar_nome(&n, None, "b"), Some(2));
        assert_eq!(achar_nome(&n, Some(2), "bo"), Some(3)); // segue de onde está
        assert_eq!(achar_nome(&n, Some(3), "bola 3"), Some(4));
        assert_eq!(achar_nome(&n, Some(3), "bola"), Some(3)); // já bate: não pula
        assert_eq!(achar_nome(&n, Some(0), "aa"), Some(1)); // letra repetida: o próximo
        assert_eq!(achar_nome(&n, Some(1), "aaa"), Some(0));
        assert_eq!(achar_nome(&n, Some(1), "x"), None);
        assert_eq!(achar_nome(&[], None, "x"), None);
    }
}
