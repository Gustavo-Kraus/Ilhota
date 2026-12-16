# Gerenciador de tarefas no visual e nas funções do Argus

Pedido: ficar igual ao Argus (github.com/Ray-lea/Argus) em funções e visual.
Abordagem escolhida pelo usuário: recriar dentro da Ilhota (a outra opção era abrir o próprio Argus).

**Regra de licença:** o Argus é AGPL. Nada de código, ícone, logo ou tradução dele entra aqui; só o comportamento, as medidas e as cores como referência.

## Fases
1. Moldura: barra de título com busca (Ctrl+F) e fixar no topo, 9 abas, rodapé; Processos e Desempenho atuais no estilo novo.
2. Processos: PID, leitura e gravação de disco, rede e GPU por processo; visões Apps, Árvore e Lista; calor âmbar; painel lateral; finalizar árvore; prioridade, suspender, abrir local, copiar.
3. Desempenho: lista de dispositivos (CPU com tempo do núcleo tracejado, memória, cada disco, cada rede, GPU, bateria) e detalhes.
4. Serviços, Inicialização, Conexões (listar e agir, com confirmação).
5. Histórico (5 s por ponto, 30 dias, em `<config>/tarefas/`), Componentes, Ajustes, Sobre.

## Fora por enquanto (pedem driver, serviço privilegiado ou projeto próprio)
Temperatura e energia da CPU, SMART estendido, ações em processos protegidos, rede por processo (ETW, se exigir administrador), MCP para IA, substituir o Gerenciador do Windows, monitores na área de trabalho e na barra, atualizador próprio, idiomas além do português.

## Segurança
- Parar, excluir ou mudar serviço, desligar item de inicialização, encerrar conexão e mudar prioridade mexem no sistema real: sempre com confirmação, nunca em teste.
- Testes e imagens usam só dados falsos; teste ao vivo é `#[ignore]` e só leitura.
