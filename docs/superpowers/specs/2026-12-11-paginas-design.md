# Páginas: um Notion dentro da Ilhota

## O pedido
Botão na dock, ao lado da lixeira, que abre uma janela para escrever como no Notion
(referência: print do notion.so em tema claro). Nativo, 100% Rust, no mesmo executável,
entregue aos poucos.

## Fora do escopo
Colaboração, membros, compartilhamento, "All Updates", nuvem, importar do Notion/Obsidian, Linux.

## Caminhos considerados
- **A. Nativo (escolhido pelo usuário):** exe único e leve; o editor é feito do zero.
- B. WebView2 com editor pronto: mais rápido de ficar parecido, mas traz dependência e memória.
- Aba dentro da ilha: pequena demais para barra lateral e página.

## Rota
1. **Escrever e guardar:** janela, lista de páginas, título, parágrafos, editor de verdade
   (cursor, seleção, copiar/colar, desfazer), salvamento automático, botão na dock.
2. **Blocos:** títulos H1–H3, marcadores, numerada, caixas de marcar, citação, divisória,
   atalhos de markdown e menu `/`.
3. **Organização:** emoji da página, árvore de subpáginas, links, busca rápida, lixeira.
4. **Layout:** arrastar blocos, duas colunas, negrito/itálico/link no texto.
5. **Bancos de dados:** primeiro tabela, depois quadro.

Cada fase termina usável e ganha o próprio plano.

## Desenho da fase 1
- Módulo `src/paginas/` (só Windows), no molde de `src/tarefas/`: modelo puro, desenho puro, janela Win32.
- Janela 1100×720: barra lateral de 240 (lista de páginas, "+ Nova página") e a página numa
  coluna central de até 700.
- Tema claro do print: barra `#F7F6F3`, selecionado `#EBEAE7`, texto `#37352F`, apagado `#9B9A97`,
  fundo branco; destaque = cor da Ilhota. (Escolha minha; tema escuro depois é trocar a paleta.)
- Título 40 negrito (vazio: "Sem título"); texto 16; bloco vazio com cursor: "Digite algo…".
- Guardado em `<config>/paginas/<id>.json` + `indice.json` (ordem). Gravação por tmp + rename;
  arquivo ilegível vira `.bak` e não é sobrescrito.
- Grava 800 ms depois da última tecla, ao trocar de página, ao perder o foco, ao fechar e no logoff.
- Sem apagar página na fase 1 (a lixeira vem na fase 3).

**Pronto quando:** o usuário clica no botão da dock, cria uma página, escreve com acento e emoji,
fecha, reabre e está tudo lá.
