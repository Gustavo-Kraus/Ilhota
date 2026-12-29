# Explorador da Ilhota para escolher arquivos

**Para quê:** ao baixar algo ou escolher um arquivo, usar o explorador da Ilhota em vez do Windows.

**Opção:** `own_file_dialog` ("Usar o explorador da Ilhota para escolher arquivos"), desligada por padrão. Só Windows.

**Abrir/Salvar:** a ilha percebe o diálogo `#32770` (com a lista de arquivos) de outro programa, abre uma janela do explorador em modo de escolha e, ao confirmar, escreve o caminho no campo de nome do diálogo original e aciona o botão dele. Fechar a nossa (Esc) deixa o diálogo do Windows como estava.

**Mostrar na pasta:** janela nova do Explorador (`CabinetWClass`) numa pasta de verdade é trocada pela nossa, com a mesma seleção. Painel de Controle, Lixeira etc. ficam como estão.

**Fora:** programas como administrador (o Windows bloqueia), diálogos antigos sem a lista nova, abas novas em janela do Explorador já aberta.

**Abordagens:** (escolhida) conduzir o diálogo do Windows por mensagens; (descartada) trocar o componente COM no registro: integra mais, mas um erro nosso quebra o "Salvar" de todo programa.
