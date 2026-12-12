# Páginas, fase 2: blocos (plano)

Spec: docs/superpowers/specs/2026-12-11-paginas-design.md (rota, item 2).

## Decisões
- `Bloco { texto, tipo: TipoBloco, marcado }`, JSON da fase 1 abre igual (campos com default, omitidos quando padrão). `TipoBloco` desconhecido abre como parágrafo.
- Tipos: Titulo1-3, Marcador, Numerada, Tarefa, Citacao, Divisoria (+ Paragrafo). Pronto: `blocos.rs` (tipos, `MENU`, `filtrar_menu`) e leitores no `Editor` (`tipo`, `marcado`, `numero`); `definir_tipo` e `alternar_marcado` são esqueletos.
- Regras do Editor (tarefa M): Enter em item de lista não vazio cria outro do mesmo tipo (tarefa desmarcada); Enter em item vazio vira parágrafo; Enter no fim de título/citação cria parágrafo; Enter no meio parte o bloco e o novo herda tipo de lista (títulos e citação: parágrafo); Enter no car 0 de bloco com texto insere um bloco vazio ACIMA (mesmo tipo se lista, senão parágrafo) e o bloco atual mantém tipo e cursor no começo; Backspace no começo de bloco não parágrafo vira parágrafo (sem juntar); Divisória: bloco vazio onde o cursor pode parar (car 0), desenhada como linha destacada; digitar nela cria um parágrafo depois e digita lá; Enter nela cria parágrafo depois; Backspace/Delete nela a apaga; Backspace no car 0 do bloco logo depois dela a apaga; a navegação existente não muda; colar várias linhas cria parágrafos. Tudo com um passo de desfazer por ação.
- Atalhos de markdown (M): só quando `inserir` recebe um único " " digitado (nunca colar), `linha >= 1`, bloco Paragrafo e o texto antes do cursor é exatamente o prefixo; vale um passo de desfazer próprio (`guardar()` com `agrupa` zerado: Ctrl+Z volta a "# "); `definir_tipo(0, _)` não faz nada. Ao digitar espaço logo depois de `#`, `##`, `###`, `-`, `*`, `1.` (qualquer número), `[]`, `>` no começo de um parágrafo, o prefixo some e o bloco muda de tipo; `---` + Enter vira divisória. Desfazer volta ao texto digitado.
- Desenho (D): título 40; H1 30, H2 24, H3 20 negrito; marcador "•", número "N.", caixa de marcar clicável (riscado e apagado quando marcada), citação com barra à esquerda, divisória linha; texto dos itens recuado 28; layouts do cache por (texto, largura, tamanho, negrito); clique, cursor, cima/baixo e rolagem usam o recuo e a altura certos.
- Menu `/` (D): digitar `/` no começo de um bloco vazio abre a lista abaixo do cursor com `filtrar_menu(texto depois da /)`; setas e Enter escolhem, Esc ou apagar a `/` fecham; escolher troca o tipo e remove o `/filtro`; clique escolhe. Estado do menu na `Vista`; só texto, nunca no desenho.
- Janela: Acao::Marcar(bloco) para a caixa de tarefa; WM_CHAR e teclas com o menu aberto.
- Imagem de teste: 90-paginas.png passa a mostrar todos os tipos (e uma 92 com o menu aberto).

## Tarefas
- M (src/paginas/modelo.rs, blocos.rs): regras acima, testes puros.
- D (src/paginas/desenho.rs, janela.rs): desenho, cliques, menu, imagens.
Em paralelo, cada um em sua cópia; D usa os esqueletos de M.

## Acréscimos (advisor)
- M: `aplicar_menu(linha, barra, tipo)`: apaga da `/` (char `barra`) até o cursor e troca o tipo, num passo só; Divisória move o cursor para um novo parágrafo depois.
- M: `texto_selecionado` escreve prefixos markdown (`# `, `- `, `1. `, `[ ] `/`[x] `, `> `, `---`); colar várias linhas lê os mesmos prefixos; uma linha só cola literal. Teste de ida e volta.
- D: ordem dos cliques: `acao_em` usa `.iter().rev().find` e `desenhar` põe `Acao::Texto` depois da página; ponha os `Acao::Marcar` depois do Texto; teste: clique no centro da caixa marca. Clicar chama `alternar_marcado` + `mudou(true)`; sobre a caixa o cursor é seta.
- D: menu ancorado no retângulo do cursor depois da rolagem, vira para cima se não couber; fecha com clique fora, troca de página, KILLFOCUS, cursor sair do trecho `/filtro` ou Backspace passar da `/`; com o menu aberto Cima/Baixo/Enter/Esc vão ao menu antes de `tecla()`; sem resultado mostra "Nenhum resultado".
- D: `numero` calculado numa passada em `montar` (não por linha).
- D: imagem 92 nova em retrato.rs (subir o tamanho do array); olhar a 90 e editar só a linha dela em tests/imagens.sha256 (nunca -AceitarImagens).
- Divisão: D nunca edita modelo.rs nem blocos.rs; M nunca edita desenho.rs, janela.rs nem retrato.rs.
- Fora da fase 2: recuo com Tab/aninhar, toggle, código, callout, negrito/itálico/link (fase 4), Ctrl+Enter. Lista digitada como "3. " começa em 1.
