# Páginas, fase 1: plano

> **For agentic workers:** execução com superpowers:subagent-driven-development, agentes Sonnet, um por vez.

**Goal:** escrever e guardar páginas numa janela nativa aberta pela dock.
**Architecture:** `src/paginas/` como `src/tarefas/`: `modelo.rs` e `armazem.rs` puros, `desenho.rs` puro, `janela.rs` Win32.
**Tech Stack:** Rust, `windows` 0.58, Direct2D/DirectWrite. Nenhuma dependência nova.
**Spec:** `docs/superpowers/specs/2026-12-11-paginas-design.md`

## Global Constraints
- Ler `CLAUDE.md` antes. Textos, comentários e nomes em português.
- **Não fazer commit, stash, checkout nem reset:** há trabalho do usuário sem commit na pasta. Só acrescentar.
- Testar com `powershell -ExecutionPolicy Bypass -File scripts\testar.ps1` e ler o RESUMO. Antes da fase 1: 278 testes passando.
- Testes não tocam na área de transferência nem em `%APPDATA%\Ilhota`; manual usa `ILHOTA_DIR=target/testes/config`.
- Não gravar arquivos com `Get-Content`/`Set-Content`. Módulo novo: `#[cfg(windows)] mod`, linha no mapa e na lista "Só Windows".
- Não mudar `Renderer::text` e afins (mudaria as imagens aprovadas).

## Review Focus
1. Backspace/Delete em emoji composto (`❤️`, `👨‍👩‍👧`, `👍🏽`) apaga o conjunto inteiro (tarefa 1).
2. Colar texto com `\r\n` e tabs: vira vários blocos, sem caracteres de controle (tarefa 1).
3. JSON corrompido ou `indice.json` sumido: as outras páginas abrem; o ruim vira `.bak` (tarefa 1).
4. Clique em tela com escala 150% cai na letra certa (tarefa 3).
5. Fechar a janela ou desligar logo após digitar não perde texto (tarefa 3).

---

### Tarefa 1: modelo e armazenamento
**Files:** criar `src/paginas/{mod.rs,modelo.rs,armazem.rs}`; mexer em `src/main.rs`, `CLAUDE.md`.

**Produces:**
```rust
// modelo.rs — "linha" 0 = título, linha n = blocos[n-1]; `car` conta chars
pub struct Bloco { pub texto: String }            // fase 2 acrescenta o tipo com #[serde(default)]
pub struct Pagina { pub id: String, pub titulo: String, pub blocos: Vec<Bloco> }
pub struct Pos { pub linha: usize, pub car: usize }   // Copy, Ord
pub enum Mov { Esq, Dir, Inicio, Fim, PalavraEsq, PalavraDir }
pub struct Editor { pub pagina: Pagina, pub cursor: Pos, /* âncora e histórico privados */ }
impl Editor {
    pub fn novo(pagina: Pagina) -> Editor;              // garante ao menos um bloco
    pub fn linhas(&self) -> usize;
    pub fn texto(&self, linha: usize) -> &str;
    pub fn selecao(&self) -> Option<(Pos, Pos)>;        // em ordem
    pub fn texto_selecionado(&self) -> String;          // linhas unidas por \n
    pub fn inserir(&mut self, s: &str);                 // substitui a seleção; \n divide
    pub fn enter(&mut self);
    pub fn apagar_atras(&mut self);                     // no começo, junta com a anterior
    pub fn apagar_frente(&mut self);
    pub fn mover(&mut self, m: Mov, selecionando: bool);
    pub fn ir_para(&mut self, p: Pos, selecionando: bool);  // limita p ao texto
    pub fn selecionar_tudo(&mut self);
    pub fn desfazer(&mut self) -> bool;
    pub fn refazer(&mut self) -> bool;
}
// armazem.rs
pub fn listar(dir: &Path) -> Vec<Pagina>;               // ordem do indice.json; fora dele, no fim
pub fn salvar(dir: &Path, p: &Pagina) -> std::io::Result<()>;
pub fn salvar_indice(dir: &Path, ids: &[String]) -> std::io::Result<()>;
pub fn pasta() -> PathBuf;                              // crate::config::dir().join("paginas")
```
Ids: reusar `conexoes::modelo::novo_id` se a assinatura servir. Desfazer: letras seguidas contam como um passo (espaço, Enter, colar e apagar começam outro); no máximo 200 passos.

- [ ] Testes primeiro: digitar/Enter/Backspace unindo linhas; Enter no título vai para o corpo; apagar seleção de várias linhas; `inserir("a\r\nb\tc")` dá duas linhas sem controle; os três emojis do Review Focus 1; desfazer/refazer; salvar+listar numa pasta temporária; corrompido vira `.bak`; sem índice ainda lista.
- [ ] Implementar até passar.

### Tarefa 2: layout de texto no renderer
**Files:** mexer em `src/render_d2d.rs` (se passar de ~100 linhas, criar `src/paginas/texto.rs` com `impl` à parte).

**Produces** (unidades iguais às dos `Rect` de `Renderer::text`; índices em chars, convertendo UTF-16 só aqui):
```rust
pub struct TextoLayout;
impl Renderer {
    pub fn layout_texto(&mut self, s: &str, largura: f32, tamanho: f32, negrito: bool) -> Option<TextoLayout>; // quebra linha, sem reticências
    pub fn desenhar_layout(&self, t: &TextoLayout, x: f32, y: f32, cor: Color);  // com ENABLE_COLOR_FONT
}
impl TextoLayout {
    pub fn altura(&self) -> f32;                          // texto vazio = uma linha
    pub fn indice_em(&self, x: f32, y: f32) -> (usize, bool);   // bool = borda de trás (isTrailingHit)
    pub fn cursor(&self, i: usize, depois: bool) -> Rect;       // relativo à origem, w = 0; `depois` = fim da linha quebrada
    pub fn selecao(&self, de: usize, ate: usize) -> Vec<Rect>;
}
```
- [ ] Testes: em `"a😀b"`, `cursor(2, false).x` fica entre `cursor(1, false).x` e `cursor(3, false).x` e `indice_em` no centro de cada cursor devolve o mesmo índice; texto longo com largura 100 tem altura de várias linhas; texto vazio tem altura > 0.
- [ ] Implementar com `CreateTextLayout`, `HitTestPoint`, `HitTestTextPosition`, `HitTestTextRange`.

### Tarefa 3: desenho e janela
**Files:** criar `src/paginas/{desenho.rs,janela.rs}`. **Molde:** `src/tarefas/{desenho,janela}.rs` (instância única, `com`, `hits`, DPI, imagens de teste).
**Consumes:** tarefas 1 e 2. **Produces:** `pub fn abrir(accent: Color)` em `paginas::janela`.

- Visual e gravação: como na spec.
- Teclado: setas (Ctrl = palavra; cima/baixo pela linha visual via `cursor`/`indice_em`, atravessando blocos), Home/End da linha visual, Shift seleciona, Ctrl+A/C/X/V/Z/Y, Enter, Backspace, Delete. Mouse: clique põe o cursor, arrastar seleciona, roda rola; a rolagem segue o cursor.
- `WM_CHAR`: juntar o par UTF-16 como `edit_char` faz. Não usar `edit_char` (corta em 300 e come as quebras).
- Cursor pisca por timer só com foco; `WM_KILLFOCUS` para o timer e grava.
- [ ] Imagem de teste: página com título com emoji, três parágrafos acentuados (um longo) e uma seleção; olhar o PNG (emoji colorido) antes de `-AceitarImagens`.
- [ ] Teste manual abrindo a janela com `ILHOTA_DIR=target/testes/config`.

### Tarefa 4: botão na dock
**Files:** `src/dock.rs`, `src/dock_win/{desenho,lista,menus}.rs`, `src/win_app/retrato.rs`, `src/config.rs`, `config.default.toml`, `src/settings.rs`, `README.md`, `CLAUDE.md`, e `src/linux/` onde o `match` pedir.
Seguir cada lugar onde `Kind::Tasks` / `dock_tasks` aparecem (`grep`), com `Kind::Paginas` / `dock_paginas = true`.
- Fica logo depois da Lixeira, ícone de "folha com linhas" desenhado em código, nome "Páginas", largura como a do botão de tarefas.
- Antes de escolher o número de `Do::Main(n)`, ver onde a ilha trata o 10 das tarefas.
- [ ] `testar.ps1` inteiro; olhar as imagens da dock que mudaram antes de aceitar.

## Ajustes depois da validação
- T1: setas e `ir_para` param na borda de emoji/acento inteiro (`modelo::limites`).
- T3 vira duas: **3a** layout puro em `desenho.rs` (posições dos blocos, `pos_em`, `rect_cursor`, seleção entre blocos, cima/baixo por linha visual, imagem de teste) e **3b** a janela (mensagens, teclado, mouse, timers, gravação).
- 3b: barra de título clara (`DWMWA_USE_IMMERSIVE_DARK_MODE = 0`, legenda `#F7F6F3`); cursor do sistema escondido (`CreateCaret`/`SetCaretPos`) para o painel Win+. abrir no lugar.
- Nunca `cargo fmt`/`clippy --fix` no crate inteiro.
- Papéis: Haiku só lê, Sonnet escreve, advisor valida o código de cada tarefa.
- 3a: um `TextoLayout` em cache por bloco (chave: texto e largura); não refazer a página toda a cada piscada do cursor.
- 3b: se `salvar` falhar, a página continua suja, registra no log e tenta de novo; `WM_ENDSESSION` grava antes de retornar. Tirar o `#[allow(dead_code)]` de `mod paginas`.
- 3a: multiplicar tamanhos e larguras por `s`; cache por (texto, largura, `s`, negrito); a vista guarda `fim_de_linha: bool` (do clique e do End; zera nas outras ações) e `x_desejado` para cima/baixo (teste: descer por uma linha curta e voltar mantém a coluna); clique sempre via `Editor::ir_para`; bloco vazio dentro da seleção ganha um realce da largura de um espaço.
- 3a: aceitar só o PNG novo das páginas; se outra imagem mudar, parar e relatar.
