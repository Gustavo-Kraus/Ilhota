//! Layout e desenho da janela inteira (abas, barras, lateral, lista/grade, prévia,
//! status e "Desfazer") e o teste de clique no que foi desenhado.

use super::*;
use crate::render::{with_alpha, Align};
#[cfg(windows)]
use icones::Resposta;

impl Explorer {
    // ---------- layout ----------

    pub(super) fn layout(&self) -> Layout {
        let s = self.s;
        let (w, h) = (self.r.width as f32, self.r.height as f32);
        let tabs = Rect::new(0.0, 0.0, w, TABS_H * s);
        let tool = Rect::new(0.0, tabs.h, w, TOOL_H * s);
        let cmd = Rect::new(0.0, tool.y + tool.h, w, CMD_H * s);
        let top = cmd.y + cmd.h;
        let gap = GAP * s;
        let side = Rect::new(0.0, top, SIDE_W * s, h - top);
        let prev_w = if self.show_preview && w > 860.0 * s { PREV_W * s } else { 0.0 };
        // a lista (com cabeçalho e barra de status) é um cartão; a prévia, outro
        let card = Rect::new(side.w, top + gap, w - side.w - gap - if prev_w > 0.0 { prev_w + gap } else { 0.0 }, h - top - gap * 2.0);
        let st_h = if self.pick.is_some() { 52.0 } else { STATUS_H } * s;
        let status = Rect::new(card.x, card.y + card.h - st_h, card.w, st_h);
        let content = Rect::new(card.x, card.y, card.w, card.h - status.h);
        let preview = if self.look {
            // no meio da janela, por cima da lista
            let lw = (w * 0.72).min(1100.0 * s).max(360.0 * s).min(w - 40.0 * s);
            let lh = (h - top - status.h - 48.0 * s).max(200.0 * s);
            Rect::new((w - lw) / 2.0, top + 24.0 * s, lw, lh)
        } else {
            Rect::new(card.x + card.w + gap, card.y, prev_w, card.h)
        };
        let banner_h = if self.cleanup.is_some() { 64.0 * s } else { 0.0 };
        let banner = Rect::new(content.x, content.y, content.w, banner_h);
        let head_h = if self.grid() || self.no_mapa() || self.path.is_none() { 0.0 } else { HEAD_H * s };
        let etiquetas = Rect::new(content.x, content.y + banner_h, content.w, if self.filtros.is_empty() { 0.0 } else { 44.0 * s });
        let header = Rect::new(content.x, etiquetas.y + etiquetas.h, content.w, head_h);
        let list = Rect::new(content.x, header.y + head_h, content.w, content.h - head_h - banner_h - etiquetas.h);
        Layout { etiquetas, tabs, tool, cmd, side, card, content, banner, header, list, preview, status }
    }

    pub(super) fn columns(&self, l: &Layout) -> Cols {
        let s = self.s;
        let x0 = l.content.x + 12.0 * s;
        let right = l.content.x + l.content.w - 12.0 * s;
        let wide = l.content.w > 760.0 * s;
        let size_w = 90.0 * s;
        let type_w = if wide { 170.0 * s } else if l.content.w > 560.0 * s { 120.0 * s } else { 0.0 };
        let date_w = if wide { 150.0 * s } else if l.content.w > 440.0 * s { 128.0 * s } else { 0.0 };
        let size_x = right - size_w;
        let type_x = size_x - type_w;
        let date_x = type_x - date_w;
        Cols { name_x: x0, name_w: date_x - x0 - 12.0 * s, date_x, date_w, type_x, type_w, size_x, size_w }
    }

    pub(super) fn r_clear_thumbs(&mut self) {
        self.r.remove_prefix("g:");
    }

    // ---------- ícones em segundo plano ----------

    /// Pede o ícone se ainda não tem (o shell roda numa linha à parte, não trava a janela).
    /// `ext`: guardar também o nome do tipo desta extensão.
    pub(super) fn pedir_icone(&mut self, key: &str, path: &Path, is_dir: bool, ext: Option<String>) {
        if !self.r.has_image(key) {
            #[cfg(windows)]
            let p = icones::Pedido::Icone { path: path.to_path_buf(), is_dir, real: key.starts_with("p:") || key.starts_with("d:"), ext };
            #[cfg(target_os = "linux")]
            let p = {
                let lado = if key.starts_with("G:") { 64.0 } else if key.starts_with("d:") { 36.0 } else if self.grid() { 56.0 } else { 20.0 };
                icones::Pedido::Icone { path: path.to_path_buf(), is_dir, ext, px: (lado * self.s) as u32 }
            };
            self.icones.pedir(key, p);
        }
    }

    /// O ícone, ou um "carregando" girando no lugar enquanto ele não chega.
    pub(super) fn desenhar_icone(&mut self, key: &str, r: Rect, alpha: f32) {
        if self.r.has_image(key) {
            self.r.draw_image(key, r, alpha);
        } else if self.icones.pendente(key) {
            let col = self.pal.dim;
            girando(&mut self.r, r.x + r.w / 2.0, r.y + r.h / 2.0, r.w.min(r.h) * 0.32, col);
        }
    }

    /// Miniatura ou prévia dentro de `r`. No Linux imagem pequena não é esticada.
    fn desenhar_mini(&mut self, key: &str, r: Rect) {
        #[cfg(target_os = "linux")]
        let r = match self.r.tamanho_imagem(key) {
            Some((w, h)) if w < r.w && h < r.h => Rect::new((r.x + (r.w - w) / 2.0).round(), (r.y + (r.h - h) / 2.0).round(), w, h),
            _ => r,
        };
        self.r.draw_image(key, r, 1.0);
    }

    /// Chegou um ícone ou miniatura da linha de fundo.
    #[cfg(windows)]
    pub(super) fn icone_chegou(&mut self, resp: icones::Resposta) {
        if !self.icones.chegou(&resp) {
            resp.descartar(); // de uma pasta anterior
            return;
        }
        if let Some((ext, ty)) = &resp.tipo {
            self.types.entry(ext.clone()).or_insert_with(|| ty.clone());
        }
        if let Some(h) = resp.icone {
            if !self.r.add_hicon(&resp.chave, h) {
                self.r.add_marker(&resp.chave);
            }
        } else if let Some(b) = resp.bitmap {
            if !self.r.add_hbitmap(&resp.chave, b) {
                self.r.add_marker(&resp.chave);
            }
        } else {
            self.r.add_marker(&resp.chave); // não tem: não pede de novo
        }
        let Resposta { icone, .. } = resp;
        if let Some(h) = icone {
            shell::destroy_icon(h);
        }
        self.invalidate();
    }

    // ---------- desenho ----------

    #[cfg(windows)]
    pub(super) fn paint(&mut self, hdc: HDC) {
        if self.error != self.erro_visto {
            self.erro_visto = self.error.clone();
            if self.error.is_some() {
                self.timer(T_ERRO, 8000);
            }
        }
        self.draw();
        if let Err(e) = self.r.present_dc(hdc) {
            eprintln!("explorador present: {e:?}");
        }
    }

    pub(super) fn draw(&mut self) {
        let s = self.s;
        let l = self.layout();
        let p = &self.pal;
        let (bg, side_c, panel_c, fg, dim, line, hover_c, sel_c, accent, field) = (p.bg, p.side, p.panel, p.fg, p.dim, p.line, p.hover, p.sel, p.accent, p.field);
        let (bar_c, raised_c) = (p.bar, p.raised);
        let mut hits: Vec<(Rect, Hit)> = Vec::new();
        let mut drop_map: Vec<(Rect, PathBuf)> = Vec::new();
        let drop_hover = self.alvo_do_arrasto();
        // pastas com milhares de tipos: limita o cache de ícones
        if self.r.image_count() > 900 {
            self.r_clear_thumbs(); // as que estão na tela voltam sozinhas
        }
        if self.r.image_count() > 900 {
            self.r.clear_images();
            self.preview_kind = match std::mem::replace(&mut self.preview_kind, PreviewKind::Nothing) {
                PreviewKind::Thumb(_) => PreviewKind::None,
                k => k,
            };
        }
        self.r.begin();
        self.r.fill(side_c);

        // ----- abas -----
        self.r.round_rect(l.tabs, 0.0, side_c);
        let n = self.tabs.len();
        let plus_w = 34.0 * s;
        // botões da janela (minimizar, maximizar, fechar) no canto
        let cap_w = 46.0 * s;
        let zoomed = self.maximizada();
        let glyphs = ['\u{E921}', if zoomed { '\u{E923}' } else { '\u{E922}' }, '\u{E8BB}'];
        for ((r, h), g) in caption_buttons(l.tabs.w, s).iter().zip(glyphs.iter()) {
            let r = *r;
            if self.hover == Some(*h) {
                self.r.round_rect(r, 0.0, if *h == Hit::WinClose { [0.77, 0.17, 0.11, 1.0] } else { hover_c });
            }
            self.r.icon(*g, r, 9.0 * s, fg);
            hits.push((r, *h));
        }
        let tab_w = ((l.tabs.w - 16.0 * s - plus_w - cap_w * 3.0 - 40.0 * s) / n as f32).min(220.0 * s);
        for i in 0..n {
            let tr = Rect::new(8.0 * s + i as f32 * tab_w, 6.0 * s, tab_w - 4.0 * s, l.tabs.h - 6.0 * s);
            let active = i == self.active;
            let title = if active { Self::tab_title(&self.path) } else { Self::tab_title(&self.tabs[i].path) };
            if active {
                self.r.round_rect(tr, 8.0 * s, bar_c);
                self.r.round_rect(Rect::new(tr.x, tr.y + tr.h - 8.0 * s, tr.w, 8.0 * s), 0.0, bar_c);
                self.r.round_rect(Rect::new(tr.x + 10.0 * s, tr.y, tr.w - 20.0 * s, 2.0 * s), 1.0 * s, with_alpha(accent, 0.9));
            } else if self.hover == Some(Hit::Tab(i)) {
                self.r.round_rect(tr, 8.0 * s, hover_c);
            }
            let close_w = if n > 1 { 22.0 * s } else { 0.0 };
            self.r.text(&title, Rect::new(tr.x + 12.0 * s, tr.y, tr.w - 20.0 * s - close_w, tr.h), 12.0 * s, if active { fg } else { dim }, Align::Left, active);
            hits.push((tr, Hit::Tab(i)));
            if n > 1 {
                let cr = Rect::new(tr.x + tr.w - close_w - 4.0 * s, tr.y + (tr.h - 22.0 * s) / 2.0, 22.0 * s, 22.0 * s);
                if self.hover == Some(Hit::TabClose(i)) {
                    self.r.round_rect(cr, 6.0 * s, hover_c);
                }
                self.r.icon(G_CLOSE, cr, 8.0 * s, dim);
                hits.push((cr, Hit::TabClose(i)));
            }
        }
        let pr = Rect::new(8.0 * s + n as f32 * tab_w, 8.0 * s, plus_w - 6.0 * s, l.tabs.h - 12.0 * s);
        if self.hover == Some(Hit::NewTab) {
            self.r.round_rect(pr, 8.0 * s, hover_c);
        }
        self.r.icon(G_ADD, pr, 10.0 * s, dim);
        hits.push((pr, Hit::NewTab));

        // ----- barra de ferramentas -----
        self.r.round_rect(Rect::new(0.0, l.tool.y, l.tool.w, l.tool.h + l.cmd.h), 0.0, bar_c);
        let bsz = 32.0 * s;
        let by = l.tool.y + (l.tool.h - bsz) / 2.0;
        let mut x = 10.0 * s;
        let buttons = [(Hit::Back, G_BACK, !self.back.is_empty()), (Hit::Fwd, G_FWD, !self.fwd.is_empty()), (Hit::Up, G_UP, self.path.is_some()), (Hit::Refresh, G_REFRESH, true)];
        for (hit, g, enabled) in buttons {
            let br = Rect::new(x, by, bsz, bsz);
            if enabled && self.hover == Some(hit) {
                self.r.round_rect(br, 8.0 * s, hover_c);
            }
            self.r.icon(g, br, 11.5 * s, if enabled { fg } else { with_alpha(dim, 0.35) });
            if enabled {
                hits.push((br, hit));
            }
            x += bsz + 2.0 * s;
        }
        x += 6.0 * s;
        let search_w = (280.0 * s).min((l.tool.w - x) * 0.34);
        let addr = Rect::new(x, by, l.tool.w - x - search_w - 18.0 * s, bsz);
        let search = Rect::new(addr.x + addr.w + 8.0 * s, by, search_w, bsz);
        let editing_addr = matches!(self.edit, Some(Edit::Address | Edit::Batch));
        self.r.round_rect(addr, 8.0 * s, field);
        if editing_addr {
            self.r.round_rect(Rect::new(addr.x + 1.0 * s, addr.y + addr.h - 2.0 * s, addr.w - 2.0 * s, 2.0 * s), 1.0 * s, accent);
        }
        hits.push((addr, Hit::Address));
        let ai = Rect::new(addr.x + 10.0 * s, addr.y, addr.w - 20.0 * s, addr.h);
        self.crumb_paths.clear();
        if editing_addr {
            let tudo = self.text_all && self.edit == Some(Edit::Address); // o lote usa o mesmo campo
            draw_edit(&mut self.r, &self.text, self.caret, ai, 12.5 * s, fg, accent, tudo);
        } else {
            // ícone + partes do caminho (cada uma leva para aquela pasta)
            let crumbs = self.crumbs();
            let glyph = if self.path.is_none() { G_PC } else { '\u{E8B7}' };
            self.r.icon(glyph, Rect::new(ai.x, ai.y, 20.0 * s, ai.h), 12.0 * s, accent);
            let x0 = ai.x + 26.0 * s;
            let sep_w = 16.0 * s;
            let widths: Vec<f32> = crumbs.iter().map(|(t, _)| self.r.text_width(t, 12.5 * s, false) + 14.0 * s).collect();
            let n = crumbs.len();
            let ell_w = 26.0 * s;
            let avail = ai.x + ai.w - x0;
            let need = |from: usize| widths[from..].iter().sum::<f32>() + sep_w * (n - from).saturating_sub(1) as f32 + if from > 0 { ell_w + sep_w } else { 0.0 };
            let mut start = 0;
            while start + 1 < n && need(start) > avail {
                start += 1;
            }
            let mut cx = x0;
            if start > 0 {
                self.r.text("…", Rect::new(cx, ai.y, ell_w, ai.h), 12.5 * s, dim, Align::Center, false);
                cx += ell_w;
                self.r.icon('\u{E76C}', Rect::new(cx, ai.y, sep_w, ai.h), 7.0 * s, dim);
                cx += sep_w;
            }
            for (k, (t, p)) in crumbs.iter().enumerate().skip(start) {
                let last = k + 1 == n;
                let w = widths[k].min(ai.x + ai.w - cx);
                let r = Rect::new(cx, addr.y + 4.0 * s, w, addr.h - 8.0 * s);
                if self.hover == Some(Hit::Crumb(k)) {
                    self.r.round_rect(r, 6.0 * s, hover_c);
                }
                self.r.text(t, Rect::new(r.x + 7.0 * s, ai.y, r.w - 8.0 * s, ai.h), 12.5 * s, if last { fg } else { with_alpha(fg, 0.72) }, Align::Left, false);
                hits.push((r, Hit::Crumb(k)));
                cx += w;
                if !last {
                    self.r.icon('\u{E76C}', Rect::new(cx, ai.y, sep_w, ai.h), 7.0 * s, dim);
                    cx += sep_w;
                }
                self.crumb_paths.push(p.clone());
            }
            // as partes que ficaram de fora também contam no índice
            for _ in 0..start {
                self.crumb_paths.insert(0, None);
            }
        }
        let editing_search = self.edit == Some(Edit::Search);
        self.r.round_rect(search, bsz / 2.0, field);
        if editing_search {
            self.r.round_rect(Rect::new(search.x + 12.0 * s, search.y + search.h - 2.0 * s, search.w - 24.0 * s, 2.0 * s), 1.0 * s, accent);
        }
        self.r.icon(G_SEARCH, Rect::new(search.x + 8.0 * s, search.y, 24.0 * s, search.h), 11.0 * s, dim);
        let si = Rect::new(search.x + 34.0 * s, search.y, search.w - 44.0 * s, search.h);
        if editing_search {
            draw_edit(&mut self.r, &self.search, self.caret, si, 12.5 * s, fg, accent, false);
        } else if self.search.is_empty() {
            let place = self.path.as_ref().map(|p| format!("Pesquisar em {}", shell::display_name(p))).unwrap_or_else(|| "Pesquisar".into());
            self.r.text(&place, si, 12.0 * s, dim, Align::Left, false);
        } else {
            self.r.text(&self.search, si, 12.5 * s, fg, Align::Left, false);
        }
        if self.path.is_some() {
            hits.push((search, Hit::Search));
        }

        // ----- barra de comandos -----
        let computer_view = self.path.is_none();
        // dentro de celular: sem recortar, excluir, renomear, nova pasta nem colar
        let aparelho = self.path.as_deref().is_some_and(fs::is_shell);
        // nem criar, colar ou renomear dentro da Lixeira
        #[cfg(windows)]
        let fechada = aparelho;
        #[cfg(target_os = "linux")]
        let fechada = aparelho || self.path.as_deref().is_some_and(|p| lixeira::base_de(p).is_some());
        let has_sel = !self.multi.is_empty() && !computer_view;
        let only_files = has_sel && only_files(&self.multi, &self.view, &self.all);
        // o celular ligou/desligou: relê a lista (a trava só aqui, uma vez por mudança)
        if PHONE_GEN.load(std::sync::atomic::Ordering::Relaxed) != self.phones_gen {
            self.phones_gen = PHONE_GEN.load(std::sync::atomic::Ordering::Relaxed);
            self.phones = phones();
        }
        let can_paste = !computer_view && !fechada && shell::pode_colar();
        let ch = 32.0 * s;
        let cy = l.cmd.y + (l.cmd.h - ch) / 2.0 - 2.0 * s;
        let mut x = 10.0 * s;
        let mut tip: Option<(Rect, &str)> = None;
        let mut filtros_dir = l.cmd.w;
        {
            let label = "Nova pasta";
            let w = self.r.text_width(label, 12.5 * s, false) + 40.0 * s;
            let r = Rect::new(x, cy, w, ch);
            let on = !computer_view && !fechada;
            if on && self.hover == Some(Hit::Cmd(0)) {
                self.r.round_rect(r, 8.0 * s, hover_c);
            }
            self.r.icon(G_ADD, Rect::new(r.x + 8.0 * s, r.y, 18.0 * s, r.h), 11.0 * s, if on { accent } else { with_alpha(dim, 0.35) });
            self.r.text(label, Rect::new(r.x + 30.0 * s, r.y, w - 34.0 * s, r.h), 12.5 * s, if on { fg } else { with_alpha(dim, 0.5) }, Align::Left, false);
            if on {
                hits.push((r, Hit::Cmd(0)));
            }
            x += w + 8.0 * s;
        }
        self.r.vline(x, cy + 7.0 * s, ch - 14.0 * s, line);
        x += 9.0 * s;
        let mut cmds: Vec<(u8, char, &str, bool)> = vec![(1, '\u{E8C6}', "Recortar (Ctrl+X)", has_sel && !aparelho), (2, '\u{E8C8}', "Copiar (Ctrl+C)", has_sel), (3, '\u{E77F}', "Colar (Ctrl+V)", can_paste), (4, '\u{E8AC}', "Renomear (F2)", self.multi.len() == 1 && !computer_view && !fechada)];
        if !self.phones.is_empty() {
            cmds.push((5, '\u{E8EA}', "Enviar para o celular", only_files));
        }
        cmds.push((6, '\u{E74D}', "Excluir (Delete)", has_sel && !aparelho));
        cmds.push((7, '\u{E7BF}', "Pôr na cesta (Ctrl+B)", has_sel));
        for (id, g, label, on) in cmds {
            let r = Rect::new(x, cy, 36.0 * s, ch);
            if on && self.hover == Some(Hit::Cmd(id)) {
                self.r.round_rect(r, 8.0 * s, hover_c);
                tip = Some((r, label));
            }
            let col = if !on { with_alpha(dim, 0.3) } else if id == 6 { [0.98, 0.5, 0.48, 1.0] } else { fg };
            self.r.icon(g, r, 12.0 * s, col);
            if on {
                hits.push((r, Hit::Cmd(id)));
            }
            x += 36.0 * s + 2.0 * s;
        }
        // à direita: ordenar e modos de exibição
        let mut rx = l.cmd.w - 10.0 * s;
        // na janela estreita só pelo atalho: o botão empurraria "Ordenar" para cima dos comandos
        let com_mapa = self.pode_mapa() && l.cmd.w > 700.0 * s;
        let (no_mapa, grade) = (self.no_mapa(), self.mode == ViewMode::Grid);
        let toggles = [
            (Hit::TogglePreview, '\u{E8A1}', self.show_preview, "Painel de prévia (Alt+P)"),
            (Hit::ToggleHidden, G_EYE, self.show_hidden || no_mapa, if no_mapa { "O mapa sempre mostra os ocultos" } else { "Itens ocultos (Ctrl+H)" }),
            (Hit::ToggleMapa, '\u{EB05}', no_mapa, if no_mapa { "Voltar ao modo normal (Ctrl+Shift+M)" } else { "Mapa do disco (Ctrl+Shift+M)" }),
            (Hit::ToggleView, if grade != no_mapa { G_LIST } else { G_GRID }, false, if grade != no_mapa { "Ver em lista" } else { "Ver em grade" }),
        ];
        for (hit, g, on, label) in toggles.into_iter().filter(|t| com_mapa || t.0 != Hit::ToggleMapa) {
            rx -= 36.0 * s;
            let rr = Rect::new(rx, cy, 36.0 * s, ch);
            if on {
                self.r.round_rect(rr, 8.0 * s, with_alpha(accent, 0.22));
            } else if self.hover == Some(hit) {
                self.r.round_rect(rr, 8.0 * s, hover_c);
            }
            if self.hover == Some(hit) {
                tip = Some((rr, label));
            }
            self.r.icon(g, rr, 12.0 * s, if on { accent } else { fg });
            hits.push((rr, hit));
            rx -= 2.0 * s;
        }
        rx -= 7.0 * s;
        self.r.vline(rx, cy + 7.0 * s, ch - 14.0 * s, line);
        rx -= 9.0 * s;
        if !computer_view {
            let key_name = match self.sort {
                SortKey::Name => "Nome",
                SortKey::Modified => "Data",
                SortKey::Type => "Tipo",
                SortKey::Size => "Tamanho",
            };
            let label = format!("Ordenar: {key_name}");
            let w = self.r.text_width(&label, 12.5 * s, false) + 58.0 * s;
            rx -= w;
            let r = Rect::new(rx, cy, w, ch);
            if self.hover == Some(Hit::Sort) {
                self.r.round_rect(r, 8.0 * s, hover_c);
            }
            self.r.icon(if self.desc { G_SORT_DOWN } else { G_SORT_UP }, Rect::new(r.x + 8.0 * s, r.y, 18.0 * s, r.h), 10.0 * s, accent);
            self.r.text(&label, Rect::new(r.x + 30.0 * s, r.y, w - 48.0 * s, r.h), 12.5 * s, fg, Align::Left, false);
            self.r.icon('\u{E70D}', Rect::new(r.x + w - 20.0 * s, r.y, 14.0 * s, r.h), 7.0 * s, dim);
            hits.push((r, Hit::Sort));
            self.sort_btn = r;
            // filtros: só o ícone quando falta espaço
            let n = self.filtros.len();
            let label = if n > 0 { format!("Filtros · {n}") } else { "Filtros".into() };
            let tw = self.r.text_width(&label, 12.5 * s, n > 0);
            let cabe = rx - tw - 54.0 * s > x;
            let w = if cabe { tw + 42.0 * s } else { 36.0 * s };
            let r = Rect::new(rx - w - 4.0 * s, cy, w, ch);
            // janela mínima: não cobre os comandos (Ctrl+Shift+F abre igual)
            if r.x < x {
            } else if n > 0 || self.painel_filtros {
                self.r.round_rect(r, 8.0 * s, with_alpha(accent, if self.hover == Some(Hit::Filtros) { 0.32 } else { 0.22 }));
            } else if self.hover == Some(Hit::Filtros) {
                self.r.round_rect(r, 8.0 * s, hover_c);
            }
            if r.x >= x {
                self.r.icon('\u{E71C}', Rect::new(r.x + 8.0 * s, r.y, 20.0 * s, r.h), 11.0 * s, accent);
                hits.push((r, Hit::Filtros));
            }
            if cabe {
                self.r.text(&label, Rect::new(r.x + 32.0 * s, r.y, w - 34.0 * s, r.h), 12.5 * s, fg, Align::Left, n > 0);
            }
            filtros_dir = r.x + r.w;
        }

        // ----- barra lateral -----
        self.r.round_rect(l.side, 0.0, side_c);
        // corrige a rolagem aqui: cobre o redimensionar e a lista que mudou
        let side_h = side_content_h(&self.side, s);
        self.side_scroll = clamp_scroll(self.side_scroll, side_h, l.side.h);
        let side_over = side_h > l.side.h;
        if side_over {
            self.r.push_clip(l.side);
        }
        let mut y = l.side.y + 8.0 * s - self.side_scroll;
        let side = self.side.clone();
        for (i, item) in side.iter().enumerate() {
            match item {
                Side::Header(t) => {
                    y += 6.0 * s;
                    self.r.text(t, Rect::new(l.side.x + 18.0 * s, y, l.side.w - 24.0 * s, 20.0 * s), 11.0 * s, dim, Align::Left, true);
                    y += 22.0 * s;
                }
                Side::Item { label, path, glyph, usage, tag } => {
                    let tall = if usage.is_some() { 10.0 * s } else { 0.0 };
                    let rr = Rect::new(l.side.x + 8.0 * s, y, l.side.w - 16.0 * s, SIDE_ROW * s - 2.0 * s + tall);
                    let active = tag.is_none() && &self.path == path && self.deep.as_ref().is_none_or(|d| d.label.is_none());
                    let dropping = drop_hover.is_some() && path.as_ref() == drop_hover.as_ref();
                    if active || dropping {
                        self.r.round_rect(rr, 8.0 * s, sel_c);
                        if active {
                            self.r.round_rect(Rect::new(rr.x, rr.y + 8.0 * s, 3.0 * s, rr.h - 16.0 * s), 1.5 * s, accent);
                        }
                    } else if self.hover == Some(Hit::Side(i)) {
                        self.r.round_rect(rr, 8.0 * s, hover_c);
                    }
                    let line_h = SIDE_ROW * s - 2.0 * s;
                    if *tag == Some(BASKET_TAG) {
                        self.r.icon(*glyph, Rect::new(rr.x + 8.0 * s, rr.y, 22.0 * s, line_h), 12.0 * s, accent);
                    } else if let Some(c) = tag {
                        self.r.circle(rr.x + 19.0 * s, rr.y + line_h / 2.0, 5.5 * s, batch::TAGS[*c as usize].1);
                    } else {
                        self.r.icon(*glyph, Rect::new(rr.x + 8.0 * s, rr.y, 22.0 * s, line_h), 12.0 * s, if active { accent } else { dim });
                    }
                    self.r.text(label, Rect::new(rr.x + 36.0 * s, rr.y, rr.w - 40.0 * s, line_h), 12.5 * s, fg, Align::Left, active);
                    // disco: barra de espaço usado (vermelha quando quase cheio)
                    if let Some(u) = usage {
                        let br = Rect::new(rr.x + 36.0 * s, rr.y + line_h - 2.0 * s, rr.w - 48.0 * s, 4.0 * s);
                        self.r.round_rect(br, 2.0 * s, with_alpha(dim, 0.25));
                        let col = if *u > 0.9 { [0.94, 0.33, 0.31, 1.0] } else { accent };
                        self.r.round_rect(Rect::new(br.x, br.y, br.w * u.clamp(0.02, 1.0), br.h), 2.0 * s, col);
                    }
                    // só a parte visível clica e recebe arrastos (não invade a barra de cima)
                    if let Some(vis) = clip_rect(rr, l.side) {
                        hits.push((vis, Hit::Side(i)));
                        if let (Some(pth), None) = (path, tag) {
                            drop_map.push((vis, pth.clone()));
                        }
                    }
                    y += SIDE_ROW * s + tall;
                }
            }
        }
        if side_over {
            self.r.pop_clip();
            // barra de rolagem fina, igual à da lista
            let bh = (l.side.h * l.side.h / side_h).max(30.0 * s);
            let byy = l.side.y + (l.side.h - bh) * (self.side_scroll / (side_h - l.side.h).max(1.0)).clamp(0.0, 1.0);
            self.r.round_rect(Rect::new(l.side.x + l.side.w - 6.0 * s, byy, 3.0 * s, bh), 1.5 * s, with_alpha(fg, 0.25));
        }

        // ----- conteúdo (cartão) -----
        self.r.round_rect(Rect::new(l.card.x - 1.0, l.card.y - 1.0, l.card.w + 2.0, l.card.h + 2.0), 11.0 * s, line);
        self.r.round_rect(l.card, 10.0 * s, bg);
        hits.push((l.content, Hit::Content));
        let computer = self.path.is_none();
        let cols = self.columns(&l);
        if !self.grid() && !self.no_mapa() {
            let heads: Vec<(SortKey, &str, f32, f32, Align)> = if computer {
                vec![(SortKey::Name, "Nome", cols.name_x, cols.name_w, Align::Left)]
            } else {
                vec![
                    (SortKey::Name, "Nome", cols.name_x, cols.name_w, Align::Left),
                    (SortKey::Modified, crate::platform::por_sistema("Data de modificação", "Modificado"), cols.date_x, cols.date_w, Align::Left),
                    (SortKey::Type, if self.deep.is_some() { "Local" } else { "Tipo" }, cols.type_x, cols.type_w, Align::Left),
                    (SortKey::Size, "Tamanho", cols.size_x, cols.size_w, Align::Right),
                ]
            };
            for (key, label, hx, hw, al) in heads {
                if hw <= 0.0 {
                    continue;
                }
                let hr = Rect::new(hx - 6.0 * s, l.header.y, hw + 12.0 * s, l.header.h);
                if !computer && self.hover == Some(Hit::Header(key)) {
                    self.r.round_rect(hr, 6.0 * s, hover_c);
                }
                self.r.text(label, Rect::new(hx, l.header.y, hw - 14.0 * s, l.header.h), 11.5 * s, dim, al, true);
                if !computer && self.sort == key {
                    let gx = if matches!(al, Align::Right) { hx - 2.0 * s } else { hx + hw - 14.0 * s };
                    self.r.icon(if self.desc { G_SORT_DOWN } else { G_SORT_UP }, Rect::new(gx, l.header.y, 14.0 * s, l.header.h), 8.0 * s, dim);
                }
                if !computer {
                    hits.push((hr, Hit::Header(key)));
                }
            }
            if cfg!(windows) || l.header.h > 0.0 {
                self.r.hline(l.content.x, l.header.y + l.header.h - 1.0, l.content.w, line);
            }
        }

        self.desenhar_etiquetas(l.etiquetas, &mut hits);
        if let Some((items, bytes)) = &self.cleanup {
            let b = Rect::new(l.banner.x + 12.0 * s, l.banner.y + 10.0 * s, l.banner.w - 24.0 * s, l.banner.h - 16.0 * s);
            self.r.round_rect(b, 10.0 * s, with_alpha(accent, 0.12));
            self.r.round_rect(Rect::new(b.x, b.y + 10.0 * s, 3.0 * s, b.h - 20.0 * s), 1.5 * s, accent);
            self.r.icon('\u{E74D}', Rect::new(b.x + 10.0 * s, b.y, 28.0 * s, b.h), 14.0 * s, accent);
            let msg = format!("{} para limpar · {}", plural(items.len(), "item", "itens"), fs::size_text(*bytes));
            let btns = [(Hit::CleanNow, "Limpar", 84.0), (Hit::CleanShow, "Ver", 56.0), (Hit::CleanLater, "Agora não", 92.0)];
            let mut bx = b.x + b.w - 8.0 * s;
            for (h, t, w) in btns.iter().rev() {
                let w = w * s;
                bx -= w;
                let r = Rect::new(bx, b.y + (b.h - 30.0 * s) / 2.0, w, 30.0 * s);
                let main = *h == Hit::CleanNow;
                let base = if main { with_alpha(accent, 0.55) } else { with_alpha(fg, 0.08) };
                self.r.round_rect(r, 8.0 * s, if self.hover == Some(*h) { with_alpha(accent, if main { 0.75 } else { 0.25 }) } else { base });
                self.r.text(t, r, 12.0 * s, fg, Align::Center, main);
                hits.push((r, *h));
                bx -= 6.0 * s;
            }
            self.r.text(&msg, Rect::new(b.x + 44.0 * s, b.y + 6.0 * s, bx - b.x - 50.0 * s, 20.0 * s), 12.5 * s, fg, Align::Left, true);
            self.r.text("Instaladores velhos e zips já extraídos", Rect::new(b.x + 44.0 * s, b.y + 25.0 * s, bx - b.x - 50.0 * s, 18.0 * s), 11.5 * s, dim, Align::Left, false);
        }
        let (rh, per) = self.row_metrics(&l);
        let count = self.item_count();
        let gg = self.grid_groups(&l);
        let (first, last) = if let Some(gg) = &gg {
            let r = gg.visible(self.scroll, self.scroll + l.list.h);
            (r.start.min(count), r.end.min(count))
        } else if self.grouped() {
            // primeiro item que aparece e o primeiro depois da tela
            let (mut lo, mut hi) = (0usize, count);
            while lo < hi {
                let mid = (lo + hi) / 2;
                if self.row_top(mid, rh, per) + rh <= self.scroll {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            let mut last = lo;
            while last < count && self.row_top(last, rh, per) < self.scroll + l.list.h {
                last += 1;
            }
            (lo, last)
        } else {
            let first_row = (self.scroll / rh).floor().max(0.0) as usize;
            let rows_vis = if self.no_mapa() { 0 } else { (l.list.h / rh).ceil() as usize + 1 };
            ((first_row * per).min(count), ((first_row + rows_vis) * per).min(count))
        };
        if self.grouped() {
            let gh = self.group_h();
            for (start, label) in self.groups.clone() {
                if start < first || start > last {
                    continue;
                }
                let gy = l.list.y + self.row_top(start, rh, per) - gh - self.scroll;
                let tr = Rect::new(cols.name_x, gy + 8.0 * s, l.content.w, gh - 8.0 * s);
                self.r.text(&label, tr, 12.5 * s, fg, Align::Left, true);
                let n = self.groups.iter().find(|g| g.0 > start).map(|g| g.0).unwrap_or(count) - start;
                let lw = self.r.text_width(&label, 12.5 * s, true);
                self.r.text(&n.to_string(), Rect::new(cols.name_x + lw + 8.0 * s, gy + 8.0 * s, 60.0 * s, gh - 8.0 * s), 11.5 * s, dim, Align::Left, false);
                self.r.hline(cols.name_x + lw + 34.0 * s, gy + 8.0 * s + (gh - 8.0 * s) / 2.0, l.content.x + l.content.w - 18.0 * s - (cols.name_x + lw + 34.0 * s), line);
            }
        }
        self.r.push_clip(l.list);
        if let Some(gg) = &gg {
            // títulos da linha do tempo na grade: o mesmo visual da lista, na largura toda
            let gh = self.group_h();
            for ((_, n, hy), (_, label)) in gg.heads().zip(self.groups.clone()) {
                let gy = l.list.y + hy - self.scroll;
                if gy + gh <= l.list.y || gy >= l.list.y + l.list.h {
                    continue;
                }
                let tr = Rect::new(cols.name_x, gy + 8.0 * s, l.content.w, gh - 8.0 * s);
                self.r.text(&label, tr, 12.5 * s, fg, Align::Left, true);
                let lw = self.r.text_width(&label, 12.5 * s, true);
                self.r.text(&n.to_string(), Rect::new(cols.name_x + lw + 8.0 * s, gy + 8.0 * s, 60.0 * s, gh - 8.0 * s), 11.5 * s, dim, Align::Left, false);
                self.r.hline(cols.name_x + lw + 34.0 * s, gy + 8.0 * s + (gh - 8.0 * s) / 2.0, l.content.x + l.content.w - 18.0 * s - (cols.name_x + lw + 34.0 * s), line);
            }
        }
        if self.no_mapa() {
            self.desenhar_mapa(&l, drop_hover.as_ref(), &mut hits, &mut drop_map);
        }
        for i in first..last {
            if computer {
                // cada disco é um cartão: ícone, nome, barra de espaço e quanto sobra
                let cw = (l.list.w - 16.0 * s) / per as f32;
                let cx = l.list.x + 8.0 * s + (i % per) as f32 * cw;
                let ry = l.list.y + 8.0 * s + (i / per) as f32 * rh - self.scroll;
                let card = Rect::new(cx + 4.0 * s, ry + 4.0 * s, cw - 8.0 * s, rh - 8.0 * s);
                let base = if self.sel == Some(i) { sel_c } else if self.hover == Some(Hit::Drive(i)) { with_alpha(fg, 0.075) } else { field };
                self.r.round_rect(card, 10.0 * s, base);
                let d = self.drives[i].clone();
                let key = format!("d:{}", d.root.display());
                self.pedir_icone(&key, &d.root, true, None);
                self.desenhar_icone(&key, Rect::new(card.x + 16.0 * s, card.y + (card.h - 36.0 * s) / 2.0, 36.0 * s, 36.0 * s), 1.0);
                let tx = card.x + 66.0 * s;
                let tw = card.w - 66.0 * s - 16.0 * s;
                self.r.text(&d.label, Rect::new(tx, card.y + 12.0 * s, tw, 22.0 * s), 13.5 * s, fg, Align::Left, true);
                if d.total > 0 {
                    let used = 1.0 - d.free as f32 / d.total as f32;
                    let bh = 6.0 * s;
                    let byy = card.y + 40.0 * s;
                    self.r.round_rect(Rect::new(tx, byy, tw, bh), bh / 2.0, with_alpha(fg, 0.1));
                    let col = if used > 0.9 { [1.0, 0.36, 0.33, 1.0] } else { accent };
                    self.r.round_rect(Rect::new(tx, byy, (tw * used).max(bh), bh), bh / 2.0, col);
                    let txt = format!("{} livres de {}", fs::size_text(d.free), fs::size_text(d.total));
                    self.r.text(&txt, Rect::new(tx, byy + 10.0 * s, tw, 18.0 * s), 11.5 * s, dim, Align::Left, false);
                }
                #[cfg(target_os = "linux")]
                if d.total == 0 && d.free > 0 {
                    let txt = format!("{}, não montada", fs::size_text(d.free));
                    self.r.text(&txt, Rect::new(tx, card.y + 38.0 * s, tw, 18.0 * s), 11.5 * s, dim, Align::Left, false);
                }
                hits.push((card, Hit::Drive(i)));
                // celular não recebe arquivos soltos (ainda não é suportado)
                if !fs::is_shell(&d.root) {
                    drop_map.push((card, d.root.clone()));
                }
                continue;
            }
            let k = self.view[i];
            let key = icon_key(&self.all[k]);
            {
                let e = &self.all[k];
                let (path, is_dir) = (e.path.clone(), e.is_dir);
                let ext = (!is_dir && !self.types.contains_key(&e.ext)).then(|| e.ext.clone());
                self.pedir_icone(&key, &path, is_dir, ext);
            }
            // clone: a pintura chama métodos &mut self (ícones, tipos) enquanto usa a linha
            let e = self.all[k].clone();
            let selected = self.multi.contains(&i);
            let dropping = e.is_dir && drop_hover.as_ref() == Some(&e.path);
            let cloud = match e.cloud {
                Cloud::Online => Some((G_CLOUD, dim)),
                Cloud::Local => Some((G_CHECK, [0.4, 0.8, 0.5, 1.0])),
                Cloud::Pinned => Some((G_CHECK, accent)),
                #[cfg(target_os = "linux")]
                Cloud::None if e.attrs & fs::ATTR_LINK != 0 => Some(('\u{E71B}', dim)),
                Cloud::None => None,
            };
            if self.grid() {
                // ---- grade ----
                // com a linha do tempo cada grupo começa numa linha nova
                let (ry, gj) = match gg.as_ref().and_then(|gg| gg.pos(i)) {
                    Some((y, c)) => (y, c),
                    None => (6.0 * s + (i / per) as f32 * rh, i % per),
                };
                // as colunas se espalham pela largura toda
                let tw = (l.list.w - 16.0 * s) / per as f32;
                let tx = l.list.x + 8.0 * s + gj as f32 * tw;
                let ty = l.list.y + ry - self.scroll;
                let tile = Rect::new(tx + 2.0 * s, ty + 2.0 * s, tw - 4.0 * s, rh - 6.0 * s);
                if selected || dropping {
                    self.r.round_rect(tile, 10.0 * s, sel_c);
                } else if self.hover == Some(Hit::Row(i)) {
                    self.r.round_rect(tile, 10.0 * s, hover_c);
                }
                if self.sel == Some(i) && self.multi.len() > 1 {
                    self.r.round_rect(Rect::new(tile.x, tile.y + tile.h - 3.0 * s, tile.w, 3.0 * s), 1.5 * s, accent);
                }
                let thumb_r = Rect::new(tile.x + (tile.w - THUMB * s) / 2.0, tile.y + 8.0 * s, THUMB * s, THUMB * s);
                // a data na chave: o arquivo mudou, a miniatura é outra
                let gkey = format!("g:{}|{}", e.path.display(), e.modified);
                let mut drawn = false;
                if !e.is_dir {
                    // no Linux, sem miniatura fica o ícone
                    #[cfg(windows)]
                    let tem = self.r.has_image(&gkey);
                    #[cfg(target_os = "linux")]
                    let tem = self.r.tem_bitmap(&gkey);
                    if tem {
                        self.desenhar_mini(&gkey, thumb_r);
                        drawn = true;
                    } else if wants_thumb(&e.ext) && !self.r.has_image(&gkey) {
                        // só na nuvem: usa só a miniatura que já existe, sem baixar
                        self.icones.pedir(&gkey, icones::Pedido::Miniatura { path: e.path.clone(), tam: (THUMB * s) as i32, so_cache: e.cloud == Cloud::Online });
                    }
                }
                if !drawn {
                    let icon_r = Rect::new(tile.x + (tile.w - 56.0 * s) / 2.0, tile.y + 8.0 * s + (THUMB - 56.0) * s / 2.0, 56.0 * s, 56.0 * s);
                    self.desenhar_icone(&key, icon_r, if e.hidden() { 0.5 } else { 1.0 });
                }
                if let Some((g, c)) = cloud {
                    self.r.icon(g, Rect::new(tile.x + tile.w - 22.0 * s, tile.y + 6.0 * s, 16.0 * s, 16.0 * s), 9.0 * s, c);
                }
                let name_y = tile.y + 8.0 * s + THUMB * s + 4.0 * s;
                if self.edit == Some(Edit::Rename(i)) {
                    let name_r = Rect::new(tile.x + 6.0 * s, name_y, tile.w - 12.0 * s, 20.0 * s);
                    self.r.round_rect(name_r, 5.0 * s, [0.0, 0.0, 0.0, 0.7]);
                    draw_edit(&mut self.r, &self.text, self.caret, name_r, 12.0 * s, fg, accent, false);
                } else {
                    // até duas linhas, como no Explorer
                    let name_r = Rect::new(tile.x + 4.0 * s, name_y, tile.w - 8.0 * s, 34.0 * s);
                    self.r.text_wrap(&e.name, name_r, 12.0 * s, if e.hidden() { dim } else { fg }, false);
                }
                if let Some(c) = batch::tag_of(&e.path) {
                    self.r.circle(tile.x + 12.0 * s, tile.y + 12.0 * s, 5.0 * s, batch::TAGS[c as usize].1);
                }
                hits.push((tile, Hit::Row(i)));
                if e.is_dir {
                    drop_map.push((tile, e.path.clone()));
                }
                continue;
            }
            // ---- lista ----
            let ry = l.list.y + self.row_top(i, rh, per) - self.scroll;
            let row = Rect::new(l.content.x + 6.0 * s, ry + 1.0 * s, l.content.w - 12.0 * s, rh - 2.0 * s);
            if selected || dropping {
                self.r.round_rect(row, 6.0 * s, sel_c);
            } else if self.hover == Some(Hit::Row(i)) {
                self.r.round_rect(row, 6.0 * s, hover_c);
            }
            if self.sel == Some(i) && self.multi.len() > 1 {
                self.r.round_rect(Rect::new(row.x, row.y + 6.0 * s, 3.0 * s, row.h - 12.0 * s), 1.5 * s, accent);
            }
            self.desenhar_icone(&key, Rect::new(cols.name_x, ry + (rh - 20.0 * s) / 2.0, 20.0 * s, 20.0 * s), if e.hidden() { 0.5 } else { 1.0 });
            let name_rect = Rect::new(cols.name_x + 30.0 * s, ry, cols.name_w - 52.0 * s, rh);
            if self.edit == Some(Edit::Rename(i)) {
                let box_r = Rect::new(name_rect.x - 4.0 * s, ry + 3.0 * s, name_rect.w + 8.0 * s, rh - 6.0 * s);
                self.r.round_rect(box_r, 5.0 * s, [0.0, 0.0, 0.0, 0.7]);
                self.r.round_rect(Rect::new(box_r.x, box_r.y + box_r.h - 2.0 * s, box_r.w, 2.0 * s), 1.0 * s, accent);
                draw_edit(&mut self.r, &self.text, self.caret, Rect::new(name_rect.x, ry, name_rect.w, rh), 12.5 * s, fg, accent, false);
            } else {
                let tag = batch::tag_of(&e.path);
                let nr = if tag.is_some() { Rect::new(name_rect.x + 14.0 * s, name_rect.y, name_rect.w - 14.0 * s, name_rect.h) } else { name_rect };
                if let Some(c) = tag {
                    self.r.circle(name_rect.x + 4.0 * s, ry + rh / 2.0, 4.5 * s, batch::TAGS[c as usize].1);
                }
                self.r.text(&e.name, nr, 12.5 * s, if e.hidden() { dim } else { fg }, Align::Left, false);
            }
            if let Some((g, c)) = cloud {
                self.r.icon(g, Rect::new(cols.name_x + cols.name_w - 18.0 * s, ry, 18.0 * s, rh), 10.0 * s, c);
            }
            if cols.date_w > 0.0 {
                self.r.text(&fs::date_text(e.modified), Rect::new(cols.date_x, ry, cols.date_w - 8.0 * s, rh), 12.0 * s, dim, Align::Left, false);
            }
            if cols.type_w > 0.0 && self.deep.is_some() {
                let loc = e.path.parent().and_then(|p| self.path.as_ref().and_then(|root| p.strip_prefix(root).ok())).map(|r| r.display().to_string()).unwrap_or_default();
                let loc = if loc.is_empty() { ".".to_string() } else { loc };
                self.r.text(&loc, Rect::new(cols.type_x, ry, cols.type_w - 8.0 * s, rh), 12.0 * s, dim, Align::Left, false);
            } else if cols.type_w > 0.0 {
                let ty = self.type_of(k);
                self.r.text(&ty, Rect::new(cols.type_x, ry, cols.type_w - 8.0 * s, rh), 12.0 * s, dim, Align::Left, false);
            }
            if !e.is_dir {
                self.r.text(&fs::size_text(e.size), Rect::new(cols.size_x, ry, cols.size_w, rh), 12.0 * s, dim, Align::Right, false);
            } else if self.deep.is_none() {
                let t = match sizes::get(&e.path) {
                    Some(z) if z.complete => fs::size_text(z.bytes),
                    Some(z) => format!("+{}", fs::size_text(z.bytes)),
                    None => "…".into(),
                };
                self.r.text(&t, Rect::new(cols.size_x, ry, cols.size_w, rh), 12.0 * s, with_alpha(dim, 0.8), Align::Right, false);
            }
            hits.push((row, Hit::Row(i)));
            if e.is_dir {
                drop_map.push((row, e.path.clone()));
            }
        }
        if count == 0 {
            let msg = match &self.error {
                Some(e) => e.clone(),
                None if self.lendo.is_some() => "Carregando…".into(),
                None if self.procura.is_some() || self.deep.as_ref().is_some_and(|d| !d.done && d.label.is_some()) => "Carregando…".into(),
                None if self.deep.as_ref().is_some_and(|d| !d.done) => "Procurando nas subpastas…".into(),
                None if self.deep.is_none() && !self.filtros.is_empty() => "Nada nesta pasta com estes filtros".into(),
                None if !self.search.is_empty() || !self.filtros.is_empty() => "Nenhum item corresponde à pesquisa".into(),
                None => "Esta pasta está vazia".into(),
            };
            self.r.text(&msg, Rect::new(l.list.x, l.list.y + 40.0 * s, l.list.w, 30.0 * s), 13.0 * s, dim, Align::Center, false);
        }
        self.r.pop_clip();
        if self.icones.ocupado() {
            self.timer(T_GIRAR, 80);
        }
        // barra de rolagem
        let total = self.content_h(&l, rh, per);
        if total > l.list.h {
            let bh = (l.list.h * l.list.h / total).max(30.0 * s);
            let byy = l.list.y + (l.list.h - bh) * (self.scroll / self.max_scroll().max(1.0)).clamp(0.0, 1.0);
            self.r.round_rect(Rect::new(l.content.x + l.content.w - 6.0 * s, byy, 3.0 * s, bh), 1.5 * s, with_alpha(fg, 0.25));
        }

        // ----- barra de status -----
        self.r.hline(l.status.x + 10.0 * s, l.status.y, l.status.w - 20.0 * s, line);
        let mut st = format!("{count} {}", if count == 1 { "item" } else { "itens" });
        if let Some(d) = &self.deep {
            st = if let Some(lb) = &d.label {
                format!("{count} {} {lb}{}", if count == 1 { "item" } else { "itens" }, if d.done { "" } else { "   ·   Carregando…" })
            } else if d.done {
                let fim = if self.all.len() >= busca::MAX_ACHADOS { "só os primeiros: refine a busca".into() } else { plural(d.scanned, "pasta", "pastas") };
                format!("{count} {}{} nas subpastas ({fim})", if count == 1 { "resultado" } else { "resultados" }, if d.query.is_empty() { String::new() } else { format!(" para \"{}\"", d.query) })
            } else {
                format!("Procurando{}…  {count} até agora, {} pastas vistas", if d.query.is_empty() { String::new() } else { format!(" \"{}\"", d.query) }, d.scanned)
            };
        }
        if self.no_mapa() {
            st = self.texto_do_mapa();
        }
        // a pasta pedida demora: diz qual é (a atual segue na tela)
        if let Some((p, true)) = self.lendo.as_ref().and_then(|l| l.abrir.as_ref()) {
            st = format!("Abrindo {}…", p.file_name().map_or(p.to_string_lossy(), |n| n.to_string_lossy()));
        }
        if let Some(p) = &self.procura {
            st = format!("Procurando {}…", p.texto);
        }
        if self.cesta_vai.is_some() {
            st.push_str("   ·   Conferindo os itens da cesta…");
        }
        if let Some(t) = filtros::separa(&self.search, filtros::hoje()).2 {
            st.push_str(&format!("   ·   Não entendi \"{t}\""));
        }
        let ns = self.multi.len();
        if ns > 0 && !computer {
            let mapa = self.no_mapa();
            let size: u64 = self.multi.iter().filter_map(|&i| self.view.get(i)).map(|&k| &self.all[k]).map(|e| if mapa { self.peso(e) } else if e.is_dir { 0 } else { e.size }).sum();
            st.push_str(&format!("   ·   {ns} {}", if ns == 1 { "item selecionado" } else { "itens selecionados" }));
            if size > 0 {
                st.push_str(&format!("   ·   {}", fs::size_text(size)));
            }
        }
        if let (Some(err), true) = (&self.error, count > 0) {
            st.push_str(&format!("   ·   {err}"));
        }
        if self.edit == Some(Edit::Batch) {
            let base = self.text.trim();
            st = format!("Renomear {} itens: \"{base} (1)\", \"{base} (2)\"…   Enter confirma, Esc cancela", self.multi.len());
        }
        // modo de escolha: a barra vira nome + Cancelar + confirmar
        if let Some(p) = self.pick {
            let y = l.status.y + 10.0 * s;
            let h = l.status.h - 20.0 * s;
            let mut x = l.status.x + l.status.w - 10.0 * s;
            for (hit, t) in [(Hit::PickOk, Explorer::pick_botao(p.tipo)), (Hit::PickCancel, "Cancelar")] {
                let w = self.r.text_width(t, 12.5 * s, true) + 28.0 * s;
                x -= w;
                let r = Rect::new(x, y, w, h);
                let ok = hit == Hit::PickOk;
                let base = if ok { with_alpha(accent, if self.hover == Some(hit) { 0.55 } else { 0.35 }) } else if self.hover == Some(hit) { hover_c } else { field };
                self.r.round_rect(r, 7.0 * s, base);
                self.r.text(t, r, 12.5 * s, fg, Align::Center, true);
                hits.push((r, hit));
                x -= 8.0 * s;
            }
            let left = l.status.x + 14.0 * s;
            let msg = self.error.clone();
            if p.tipo == seletor::Tipo::Salvar {
                let editing = self.edit == Some(Edit::Name);
                let r = Rect::new(left, y, (x - left).max(40.0 * s), h);
                self.r.round_rect(r, 7.0 * s, if editing { with_alpha(accent, 0.18) } else { field });
                let mut nome = self.pick_name.clone();
                if editing {
                    let at = nome.char_indices().nth(self.caret).map_or(nome.len(), |c| c.0);
                    nome.insert(at, '|');
                }
                let t = match msg {
                    Some(m) => format!("Nome: {nome}   ·   {m}"),
                    None => format!("Nome: {nome}"),
                };
                self.r.text(&t, Rect::new(r.x + 10.0 * s, r.y, r.w - 20.0 * s, r.h), 12.5 * s, fg, Align::Left, false);
                hits.push((r, Hit::PickName));
            } else {
                let t = msg.unwrap_or(st);
                self.r.text(&t, Rect::new(left, y, x - left, h), 11.5 * s, dim, Align::Left, false);
            }
            st = String::new();
        }

        // cesta com coisas: ações à direita da barra de status
        let mut st_right = l.status.x + l.status.w - 10.0 * s;
        let nb = self.basket.len();
        if nb > 0 && !computer && self.pick.is_none() {
            let here = self.deep.is_none();
            let acts: Vec<(Hit, String)> = if here {
                vec![(Hit::BasketMove, "Mover para cá".into()), (Hit::BasketCopy, "Copiar para cá".into()), (Hit::BasketClear, "Esvaziar".into())]
            } else {
                vec![(Hit::BasketClear, "Esvaziar".into())]
            };
            for (h, t) in acts.iter().rev() {
                let w = self.r.text_width(t, 11.5 * s, true) + 18.0 * s;
                st_right -= w;
                let r = Rect::new(st_right, l.status.y + 3.0 * s, w, l.status.h - 6.0 * s);
                if self.hover == Some(*h) {
                    self.r.round_rect(r, 6.0 * s, hover_c);
                }
                self.r.text(t, r, 11.5 * s, if *h == Hit::BasketClear { dim } else { accent }, Align::Center, true);
                hits.push((r, *h));
                st_right -= 4.0 * s;
            }
            let label = format!("Cesta: {}", plural(nb, "item", "itens"));
            let w = self.r.text_width(&label, 11.5 * s, false) + 12.0 * s;
            st_right -= w;
            self.r.text(&label, Rect::new(st_right, l.status.y, w, l.status.h), 11.5 * s, fg, Align::Left, false);
        }
        // espaço livre do disco desta pasta (o mesmo número da barra lateral: não vai ao disco)
        let livre = self.path.as_ref().filter(|_| self.pick.is_none()).and_then(|p| self.side_drives.iter().filter(|d| d.total > 0 && p.starts_with(&d.root)).max_by_key(|d| d.root.as_os_str().len()));
        if let Some(d) = livre {
            let t = format!("{} livres", fs::size_text(d.free));
            let w = self.r.text_width(&t, 11.5 * s, false) + 14.0 * s;
            // some antes de apertar o resto
            if st_right - w - l.status.x > self.r.text_width(&st, 11.5 * s, false) + 40.0 * s {
                st_right -= w;
                self.r.text(&t, Rect::new(st_right, l.status.y, w, l.status.h), 11.5 * s, dim, Align::Left, false);
            }
        }
        self.r.text(&st, Rect::new(l.status.x + 14.0 * s, l.status.y, st_right - l.status.x - 28.0 * s, l.status.h), 11.5 * s, dim, Align::Left, false);

        // ----- painel de prévia -----
        if self.look {
            let all = Rect::new(0.0, l.cmd.y + l.cmd.h, self.r.width as f32, self.r.height as f32);
            self.r.round_rect(all, 0.0, [0.0, 0.0, 0.0, 0.55]);
            hits.push((all, Hit::LookBg));
        }
        if l.preview.w > 0.0 && (self.show_preview || self.look) {
            if self.look {
                self.r.round_rect(Rect::new(l.preview.x - 1.0, l.preview.y - 1.0, l.preview.w + 2.0, l.preview.h + 2.0), 14.0 * s, line);
                self.r.round_rect(l.preview, 14.0 * s, panel_c);
            } else {
                self.r.round_rect(Rect::new(l.preview.x - 1.0, l.preview.y - 1.0, l.preview.w + 2.0, l.preview.h + 2.0), 11.0 * s, line);
                self.r.round_rect(l.preview, 10.0 * s, panel_c);
            }
            let pad = 14.0 * s;
            // cabeçalho com X (sempre visível, acima da área do Windows)
            let head = if self.look { "Visualização rápida  ·  espaço fecha, setas trocam" } else { "Prévia" };
            self.r.text(head, Rect::new(l.preview.x + pad, l.preview.y, l.preview.w - pad * 2.0 - 30.0 * s, PREV_HEAD * s), 11.5 * s, dim, Align::Left, true);
            let xr = Rect::new(l.preview.x + l.preview.w - pad - 26.0 * s, l.preview.y + (PREV_HEAD * s - 26.0 * s) / 2.0, 26.0 * s, 26.0 * s);
            if self.hover == Some(Hit::ClosePreview) {
                self.r.round_rect(xr, 6.0 * s, hover_c);
            }
            self.r.icon(G_CLOSE, xr, 9.0 * s, dim);
            hits.push((xr, Hit::ClosePreview));
            let hr = self.preview_host_rect();
            let area = Rect::new(hr.left as f32, hr.top as f32, (hr.right - hr.left) as f32, (hr.bottom - hr.top) as f32);
            let info_y = l.preview.y + l.preview.h - 110.0 * s;
            match &self.preview_kind {
                PreviewKind::Nothing => {
                    let my = area.y + area.h * 0.38;
                    self.r.circle(area.x + area.w / 2.0, my, 34.0 * s, with_alpha(accent, 0.12));
                    self.r.icon('\u{E8A1}', Rect::new(area.x, my - 30.0 * s, area.w, 60.0 * s), 22.0 * s, accent);
                    self.r.text("Selecione um arquivo", Rect::new(area.x, my + 46.0 * s, area.w, 22.0 * s), 13.5 * s, fg, Align::Center, true);
                    self.r.text("A prévia aparece aqui (espaço abre grande)", Rect::new(area.x, my + 70.0 * s, area.w, 20.0 * s), 11.5 * s, dim, Align::Center, false);
                }
                PreviewKind::Lendo => self.r.text("Carregando…", Rect::new(area.x, area.y + area.h * 0.38, area.w, 22.0 * s), 12.5 * s, dim, Align::Center, false),
                PreviewKind::Handler => {} // o Windows desenha na caixa da prévia
                PreviewKind::Thumb(k) => {
                    // enquanto a miniatura não chega, a área fica vazia
                    let k = k.clone();
                    if self.r.has_image(&k) {
                        self.desenhar_mini(&k, area);
                    }
                }
                PreviewKind::Text(lines) => {
                    let lh = 17.0 * s;
                    self.r.push_clip(area);
                    for (i, ln) in lines.iter().enumerate() {
                        let yy = area.y + i as f32 * lh;
                        if yy > area.y + area.h {
                            break;
                        }
                        self.r.text(ln, Rect::new(area.x, yy, area.w, lh), 11.5 * s, fg, Align::Left, false);
                    }
                    self.r.pop_clip();
                }
                PreviewKind::Cloud => {
                    self.r.icon(G_CLOUD, Rect::new(area.x, area.y + area.h * 0.25, area.w, 50.0 * s), 30.0 * s, dim);
                    self.r.text("Este arquivo está só no OneDrive", Rect::new(area.x, area.y + area.h * 0.25 + 56.0 * s, area.w, 20.0 * s), 12.5 * s, fg, Align::Center, false);
                    let br = Rect::new(area.x + area.w / 2.0 - 90.0 * s, area.y + area.h * 0.25 + 90.0 * s, 180.0 * s, 32.0 * s);
                    self.r.round_rect(br, 16.0 * s, if self.hover == Some(Hit::DownloadPreview) { accent } else { with_alpha(accent, 0.8) });
                    self.r.text("Baixar e mostrar", br, 12.0 * s, [0.0, 0.0, 0.0, 1.0], Align::Center, true);
                    hits.push((br, Hit::DownloadPreview));
                }
                PreviewKind::Folder(peek) => {
                    let lh = 24.0 * s;
                    let mut y = area.y + 2.0 * s;
                    // resumo: "3 pastas · 12 arquivos · 45 MB"
                    let mut parts = Vec::new();
                    if peek.dirs > 0 {
                        parts.push(plural(peek.dirs, "pasta", "pastas"));
                    }
                    if peek.files > 0 {
                        parts.push(plural(peek.files, "arquivo", "arquivos"));
                        parts.push(fs::size_text(peek.bytes));
                    }
                    let summary = match (&peek.err, parts.is_empty()) {
                        (Some(e), _) => e.clone(),
                        (None, true) => "Pasta vazia".to_string(),
                        (None, false) => parts.join(" · "),
                    };
                    self.r.text(&summary, Rect::new(area.x, y, area.w, 20.0 * s), 11.5 * s, dim, Align::Left, false);
                    y += 26.0 * s;
                    let fits = (((area.y + area.h - y) / lh).floor().max(0.0)) as usize;
                    let n = peek.items.len();
                    let shown = if n > fits { fits.saturating_sub(1) } else { n };
                    let items: Vec<Entry> = peek.items[..shown].to_vec();
                    self.r.push_clip(area);
                    for (j, e) in items.iter().enumerate() {
                        let row = Rect::new(area.x - 6.0 * s, y, area.w + 12.0 * s, lh);
                        if self.hover == Some(Hit::PeekItem(j)) {
                            self.r.round_rect(row, 6.0 * s, hover_c);
                        }
                        hits.push((row, Hit::PeekItem(j)));
                        let key = icon_key(e);
                        self.pedir_icone(&key, &e.path, e.is_dir, None);
                        let alpha = if e.hidden() { 0.5 } else { 1.0 };
                        self.desenhar_icone(&key, Rect::new(area.x, y + (lh - 16.0 * s) / 2.0, 16.0 * s, 16.0 * s), alpha);
                        let size_w = if e.is_dir { 0.0 } else { 70.0 * s };
                        self.r.text(&e.name, Rect::new(area.x + 24.0 * s, y, area.w - 24.0 * s - size_w, lh), 12.0 * s, with_alpha(fg, alpha), Align::Left, false);
                        if !e.is_dir {
                            self.r.text(&fs::size_text(e.size), Rect::new(area.x + area.w - size_w, y, size_w, lh), 11.0 * s, dim, Align::Right, false);
                        }
                        y += lh;
                    }
                    if shown < n {
                        self.r.text(&format!("+ {}", plural(n - shown, "item", "itens")), Rect::new(area.x + 24.0 * s, y, area.w - 24.0 * s, lh), 11.5 * s, dim, Align::Left, false);
                    }
                    self.r.pop_clip();
                }
                PreviewKind::None => {
                    if let Some(e) = self.focused().cloned() {
                        let key = icon_key(&e);
                        #[cfg(target_os = "linux")]
                        let key = format!("G:{key}");
                        #[cfg(target_os = "linux")]
                        self.pedir_icone(&key, &e.path, e.is_dir, None);
                        self.r.draw_image(&key, Rect::new(area.x + area.w / 2.0 - 32.0 * s, area.y + area.h * 0.3, 64.0 * s, 64.0 * s), 1.0);
                    }
                    if matches!(self.preview_kind, PreviewKind::None) {
                        self.r.text("Sem prévia para este tipo de arquivo", Rect::new(area.x, area.y + area.h * 0.3 + 76.0 * s, area.w, 20.0 * s), 12.0 * s, dim, Align::Center, false);
                    }
                }
                PreviewKind::Many => {
                    self.r.text(&format!("{} itens selecionados", self.multi.len()), Rect::new(area.x, area.y + area.h * 0.35, area.w, 24.0 * s), 14.0 * s, fg, Align::Center, true);
                }
            }
            if self.multi.len() <= 1 {
                if let Some(e) = self.focused().cloned() {
                    let ix = l.preview.x + pad;
                    let iw = l.preview.w - pad * 2.0;
                    self.r.hline(ix, info_y - 8.0 * s, iw, line);
                    self.r.text(&e.name, Rect::new(ix, info_y, iw, 22.0 * s), 13.5 * s, fg, Align::Left, true);
                    let ty = if e.is_dir { "Pasta de arquivos".to_string() } else { self.types.get(&e.ext).cloned().unwrap_or_default() };
                    let mut lines = vec![ty];
                    if !e.is_dir {
                        lines.push(format!("Tamanho: {}", fs::size_text(e.size)));
                    }
                    lines.push(format!("Modificado em {}", fs::date_text(e.modified)));
                    #[cfg(target_os = "linux")]
                    lines.extend(std::fs::read_link(&e.path).ok().map(|p| format!("Atalho para {}", p.display())));
                    match e.cloud {
                        Cloud::Online => lines.push("OneDrive: disponível quando estiver online".into()),
                        Cloud::Local => lines.push("OneDrive: disponível neste dispositivo".into()),
                        Cloud::Pinned => lines.push("OneDrive: sempre neste dispositivo".into()),
                        Cloud::None => {}
                    }
                    for (j, t) in lines.iter().enumerate() {
                        self.r.text(t, Rect::new(ix, info_y + 24.0 * s + j as f32 * 18.0 * s, iw, 18.0 * s), 11.5 * s, dim, Align::Left, false);
                    }
                }
            }
        }

        // dica do botão da barra de comandos
        if let Some((r, t)) = tip {
            let tw = self.r.text_width(t, 11.5 * s, false) + 20.0 * s;
            let tx = (r.x + r.w / 2.0 - tw / 2.0).clamp(4.0 * s, self.r.width as f32 - tw - 4.0 * s);
            let tr = Rect::new(tx, r.y + r.h + 8.0 * s, tw, 26.0 * s);
            self.r.round_rect(Rect::new(tr.x - 1.0 * s, tr.y - 1.0 * s, tr.w + 2.0 * s, tr.h + 2.0 * s), 7.0 * s, line);
            self.r.round_rect(tr, 6.0 * s, raised_c);
            self.r.text(t, tr, 11.5 * s, fg, Align::Center, false);
        }

        // ----- barra "Desfazer" (flutua em cima da lista) -----
        if let Some((text, op, since)) = &self.undo {
            let info = matches!(op, UndoOp::Info);
            let bw = (l.list.w - 40.0 * s).min(560.0 * s);
            let bh = 44.0 * s;
            let br = Rect::new(l.list.x + (l.list.w - bw) / 2.0, l.list.y + l.list.h - bh - 14.0 * s, bw, bh);
            self.r.round_rect(Rect::new(br.x - 1.0 * s, br.y - 1.0 * s, br.w + 2.0 * s, br.h + 2.0 * s), 12.0 * s, line);
            self.r.round_rect(br, 11.0 * s, raised_c);
            self.r.icon('\u{E73E}', Rect::new(br.x + 8.0 * s, br.y, 28.0 * s, bh), 11.0 * s, accent);
            let close = Rect::new(br.x + br.w - 38.0 * s, br.y + 7.0 * s, 30.0 * s, 30.0 * s);
            let ur = Rect::new(close.x - 100.0 * s, br.y + 7.0 * s, 94.0 * s, 30.0 * s);
            let text = text.clone();
            let text_end = if info { close.x } else { ur.x };
            self.r.text(&text, Rect::new(br.x + 40.0 * s, br.y, text_end - br.x - 48.0 * s, bh), 12.5 * s, fg, Align::Left, false);
            if !info {
                self.r.round_rect(ur, 8.0 * s, if self.hover == Some(Hit::Undo) { with_alpha(accent, 0.45) } else { with_alpha(accent, 0.25) });
                self.r.text("Desfazer", ur, 12.5 * s, fg, Align::Center, true);
            }
            if self.hover == Some(Hit::UndoClose) {
                self.r.round_rect(close, 8.0 * s, hover_c);
            }
            self.r.icon(G_CLOSE, close, 8.0 * s, dim);
            // quanto tempo falta
            let left = 1.0 - (since.elapsed().as_secs_f32() / UNDO_SECS as f32).clamp(0.0, 1.0);
            self.r.round_rect(Rect::new(br.x + 12.0 * s, br.y + bh - 3.0 * s, (br.w - 24.0 * s) * left, 2.0 * s), 1.0 * s, with_alpha(accent, 0.6));
            if !info {
                hits.push((ur, Hit::Undo));
            }
            hits.push((close, Hit::UndoClose));
        }

        // no fim: por cima de tudo, menos da prévia do Windows, que é outra janela
        let dir = if l.preview.w > 0.0 { filtros_dir.min(l.card.x + l.card.w - 8.0 * s) } else { filtros_dir };
        if let Some(p) = self.desenhar_painel_filtros(dir, l.cmd.y + l.cmd.h, &mut hits) {
            // soltar em cima do painel não pode cair na pasta escondida embaixo dele
            drop_map.retain_mut(|(r, _)| {
                if r.x < p.x + p.w && r.x + r.w > p.x && r.y < p.y + p.h && r.y + r.h > p.y {
                    r.w = p.x - r.x; // sobra a parte à esquerda, se houver
                }
                r.w > 0.0
            });
        }
        self.publicar_alvos(drop_map, self.path.clone().map(|p| (l.content, p)));
        self.hits = hits;
    }

    pub(super) fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        // o último que cabe ganha: os itens específicos vêm depois de "Content"
        self.hits
            .iter()
            .rev()
            .find(|(r, h)| r.contains(x, y) && *h != Hit::Content)
            .map(|(_, h)| *h)
            .or_else(|| self.hits.iter().find(|(r, h)| r.contains(x, y) && *h == Hit::Content).map(|(_, h)| *h))
    }
}

/// Botões da janela (minimizar, maximizar, fechar) no canto da faixa das abas,
/// para uma janela de `w` px de largura na escala `s`.
pub(super) fn caption_buttons(w: f32, s: f32) -> [(Rect, Hit); 3] {
    let cap_w = 46.0 * s;
    let h = (TABS_H - 4.0) * s;
    let at = |k: usize| Rect::new(w - cap_w * (3 - k) as f32, 0.0, cap_w, h);
    [(at(0), Hit::WinMin), (at(1), Hit::WinMax), (at(2), Hit::WinClose)]
}

pub(super) fn icon_key(e: &Entry) -> String {
    // pastas personalizadas (somente leitura/sistema) e .exe/.lnk têm ícone próprio
    let custom_dir = e.is_dir && e.attrs & 0x5 != 0;
    if (custom_dir || shell::has_own_icon(&e.ext)) && e.cloud != Cloud::Online {
        format!("p:{}", e.path.display())
    } else if e.is_dir {
        "dir".into()
    } else {
        format!("e:{}", e.ext)
    }
}

/// Tipos que costumam ter miniatura de verdade (os outros ficam com o ícone).
fn wants_thumb(ext: &str) -> bool {
    matches!(
        ext,
        "jpg" | "jpeg" | "png" | "gif" | "bmp" | "webp" | "heic" | "heif" | "tif" | "tiff" | "ico" | "svg" | "avif" | "jfif" | "mp4" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "m4v" | "pdf" | "psd" | "docx" | "xlsx" | "pptx" | "mp3" | "flac" | "m4a"
    )
}

/// "OneDrive - Pessoal › Documentos › Faturas" (ou caminho com ›).
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_edit(r: &mut Renderer, text: &str, caret: usize, rect: Rect, size: f32, fg: Color, accent: Color, tudo: bool) {
    let s = r.scale;
    let before: String = text.chars().take(caret).collect();
    let tw = r.text_width(&before, size, false);
    let shift = (tw - rect.w + 4.0 * s).max(0.0);
    r.push_clip(rect);
    if tudo {
        // tudo selecionado (cursor no fim): fundo atrás do texto, sem cursor
        r.round_rect(Rect::new(rect.x - shift, rect.y + rect.h * 0.2, tw, rect.h * 0.6), 0.0, with_alpha(accent, 0.35));
    }
    r.text_raw(text, rect.x - shift, rect.y, rect.h, size, fg, false);
    if !tudo {
        r.round_rect(Rect::new(rect.x - shift + tw, rect.y + rect.h * 0.25, 1.5 * s, rect.h * 0.5), 0.0, accent);
    }
    r.pop_clip();
}

/// Oito pontinhos em roda, um mais forte girando: o "carregando" do explorador.
fn girando(r: &mut Renderer, cx: f32, cy: f32, raio: f32, col: Color) {
    let passo = (crate::platform::filetime_now() / 900_000) as usize;
    for i in 0..8 {
        let ang = i as f32 * std::f32::consts::FRAC_PI_4;
        let fase = (i + 8 - passo % 8) % 8;
        let a = 0.2 + 0.8 * (1.0 - fase as f32 / 8.0);
        r.circle(cx + raio * ang.cos(), cy + raio * ang.sin(), (raio * 0.22).max(1.2), with_alpha(col, a));
    }
}
