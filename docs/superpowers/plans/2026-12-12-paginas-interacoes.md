# Páginas: apagar página e interações de bloco (plano)

Pedido do usuário: "não consigo apagar uma página, e preciso ter mais interações, igual no Notion".
Decisões (do controlador; o usuário não detalhou): lixeira recuperável em vez de apagar de vez; alça de bloco ao passar o mouse com menu; arrastar para reordenar; atalhos de teclado. Fora desta rodada: negrito/itálico/link no texto, subpáginas, colunas, busca.

## Tarefa A: apagar página, duplicar e lixeira (armazem.rs, janela.rs `Doc`, parte da barra lateral de desenho.rs)
- `armazem`: `apagar(id)` MOVE `<id>.json` e `<id>.imagens/` para `<config>/paginas/lixeira/` (nunca apaga de vez sem a lixeira), tira do `indice.json`; `listar_lixeira()`, `restaurar(id)`, `esvaziar_item(id)` (só este apaga de vez, com confirmação na tela). Nome repetido na lixeira: sufixo.
- Barra lateral: clique direito (e botão "⋯" ao passar o mouse sobre o item) abre menu pequeno: Duplicar, Excluir. Excluir da página aberta abre outra (ou cria uma nova vazia se era a última). Rodapé da barra: "Lixeira"; ao abrir, lista as apagadas com Restaurar e "Excluir de vez" (pede confirmação: segundo clique no mesmo botão em 3 s ou botão "Confirmar").
- Tecla Delete com a barra lateral... não: sem atalho que apague página.
- Tudo com testes de armazém em pasta temporária (ida e volta, nome repetido, imagens movidas), testes puros de hits da barra, imagem de teste nova (93: menu da página; 94: lixeira) e hashes editados à mão.
## Tarefa B: operações de bloco (modelo.rs, só puro)
- `Editor::apagar_bloco(linha)`, `duplicar_bloco(linha)` (cópia logo abaixo, cursor no fim da cópia, `marcado` copiado), `mover_bloco(linha, destino_linha) -> bool` (destino é o índice final do bloco depois de mover; cursor acompanha o bloco movido), `mover_para_cima/baixo(linha)`. Linha 0 (título) nunca muda nem é destino. Um passo de desfazer cada. Cursor, âncora e `agrupa` coerentes; testes com emoji, divisória, numeração (`numero` depois de mover), desfazer/refazer.
## Tarefa C (depois de A e B): alça de bloco
- Ao passar o mouse sobre um bloco aparecem à esquerda "+" (insere parágrafo abaixo) e a alça "⋮⋮"; clique na alça abre menu: Excluir, Duplicar, Virar… (os 9 tipos). Arrastar a alça reordena, com linha de inserção azul. Atalhos: Ctrl+D duplica, Ctrl+Shift+Cima/Baixo move, Esc seleciona o bloco do cursor (Delete apaga, Ctrl+D duplica).
