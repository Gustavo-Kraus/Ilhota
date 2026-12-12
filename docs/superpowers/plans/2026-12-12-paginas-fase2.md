# Páginas, fase 2: blocos (plano)

Spec: docs/superpowers/specs/2026-12-11-paginas-design.md (rota, item 2).

## Decisões
- `Bloco { texto, tipo: TipoBloco, marcado }`, JSON da fase 1 abre igual (campos com default, omitidos quando padrão). `TipoBloco` desconhecido abre como parágrafo.
- Tipos: Titulo1-3, Marcador, Numerada, Tarefa, Citacao, Divisoria (+ Paragrafo). Pronto: `blocos.rs` (tipos, `MENU`, `filtrar_menu`) e leitores no `Editor` (`tipo`, `marcado`, `numero`); `definir_tipo` e `alternar_marcado` são esqueletos.
- Regras do Editor (tarefa M): Enter em item de lista não vazio cria outro do mesmo tipo (tarefa desmarcada); Enter em item vazio vira parágrafo; Enter no fim de título/citação cria parágrafo; Enter no meio parte o bloco e o novo herda tipo de lista (títulos e citação: parágrafo); Backspace no começo de bloco não parágrafo vira parágrafo (sem juntar); Divisória sem texto, o cursor passa por ela, Backspace nela a apaga; colar várias linhas cria parágrafos. Tudo com um passo de desfazer por ação.
- Atalhos de markdown (M): ao digitar espaço logo depois de `#`, `##`, `###`, `-`, `*`, `1.` (qualquer número), `[]`, `>` no começo de um parágrafo, o prefixo some e o bloco muda de tipo; `---` + Enter vira divisória. Desfazer volta ao texto digitado.
- Desenho (D): título 40; H1 30, H2 24, H3 20 negrito; marcador "•", número "N.", caixa de marcar clicável (riscado e apagado quando marcada), citação com barra à esquerda, divisória linha; texto dos itens recuado 28; layouts do cache por (texto, largura, tamanho, negrito); clique, cursor, cima/baixo e rolagem usam o recuo e a altura certos.
- Menu `/` (D): digitar `/` no começo de um bloco vazio abre a lista abaixo do cursor com `filtrar_menu(texto depois da /)`; setas e Enter escolhem, Esc ou apagar a `/` fecham; escolher troca o tipo e remove o `/filtro`; clique escolhe. Estado do menu na `Vista`; só texto, nunca no desenho.
- Janela: Acao::Marcar(bloco) para a caixa de tarefa; WM_CHAR e teclas com o menu aberto.
- Imagem de teste: 90-paginas.png passa a mostrar todos os tipos (e uma 92 com o menu aberto).

## Tarefas
- M (src/paginas/modelo.rs, blocos.rs): regras acima, testes puros.
- D (src/paginas/desenho.rs, janela.rs): desenho, cliques, menu, imagens.
Em paralelo, cada um em sua cópia; D usa os esqueletos de M.
