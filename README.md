<div align="center">

# 🏝️ Ilhota

**A ilha dinâmica do iPhone, uma dock de verdade e um explorador de arquivos — para o Windows.**
Leve (~11 MB de RAM, 0% de CPU parada), feita em Rust, sem anúncios e sem conta.

[![Último release](https://img.shields.io/github/v/release/Gustavo-Kraus/Ilhota?label=vers%C3%A3o&color=2ea043)](https://github.com/Gustavo-Kraus/Ilhota/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Gustavo-Kraus/Ilhota/total?color=0969da)](https://github.com/Gustavo-Kraus/Ilhota/releases)
![Windows 10 e 11](https://img.shields.io/badge/Windows-10%20%7C%2011-0078d4?logo=windows)
![Linux KDE](https://img.shields.io/badge/Linux-KDE%20Plasma-1d99f3?logo=kde)

### [⬇️ Baixar para Windows](https://github.com/Gustavo-Kraus/Ilhota/releases/latest/download/ilhota.exe)

<img src="docs/imagens/musica.png" width="560" alt="Ilha aberta tocando música">

<img src="docs/imagens/fechada.png" width="460" alt="Ilha fechada com a música e as barrinhas dançando">

<img src="docs/imagens/dock-real.png" width="640" alt="A dock da Ilhota no lugar da barra de tarefas">

</div>

---

## O que ela faz

<table>
<tr>
<td width="50%" valign="top">

### 🎵 Música de qualquer app
Spotify, YouTube, navegador… capa, controles, barra de progresso, **letra sincronizada** e o rostinho dançando no ritmo.

<img src="docs/imagens/letra.png" alt="Aba de letra sincronizada">
</td>
<td width="50%" valign="top">

### 📅 Seu dia num olhar
Clima com aviso de chuva, próximos eventos do **Google Agenda**, placar do seu time e cotações.

<img src="docs/imagens/hoje.png" alt="Aba Hoje com clima e agenda">
</td>
</tr>
<tr>
<td valign="top">

### 🎛️ Controles rápidos
Volume por app, saída de som, Bluetooth com **bateria dos fones e controles**, Wi-Fi, timer e foco.

<img src="docs/imagens/controles.png" alt="Aba de controles">
</td>
<td valign="top">

### 🔎 Lançador (Alt+Espaço)
Abre programas e arquivos, faz contas, converte unidades e guarda o histórico do copiar.

<img src="docs/imagens/lancador.png" alt="Lançador">
</td>
</tr>
<tr>
<td valign="top">

### 🎮 Modo jogo
Em tela cheia a ilha vira uma faixa fina com **FPS, CPU, GPU e temperatura**. Em vídeo, sobra só o rostinho.

<img src="docs/imagens/jogo.png" alt="Faixa de FPS no modo jogo">
</td>
<td valign="top">

### 📥 Downloads e cópias
Download do navegador, cópia do Explorer, Steam e Epic aparecem na ilha com progresso e aviso no fim.

<img src="docs/imagens/download.png" alt="Download na ilha fechada">
</td>
</tr>
<tr>
<td valign="top">

### 📱 Celular na ilha
Notificações do Android (responda o WhatsApp dali), chamadas e bateria do celular, pelo KDE Connect.

<img src="docs/imagens/celular.png" alt="Notificações do celular">
</td>
<td valign="top">

### 🖥️ Conexões SSH
Suas conexões salvas, as mais usadas primeiro: um clique e o terminal abre conectado.

<img src="docs/imagens/ssh.png" alt="Aba SSH">
</td>
</tr>
<tr>
<td valign="top">

### 📎 Prateleira
Arraste arquivos até a ilha, troque de janela e solte onde quiser.

<img src="docs/imagens/prateleira.png" alt="Prateleira de arquivos">
</td>
<td valign="top">

### 🎧 Discord e Claude Code
Quem está falando na call (mutar/ensurdecer dali) e o que o Claude Code está fazendo agora.

<img src="docs/imagens/discord.png" alt="Aba do Discord">
</td>
</tr>
</table>

**E também:** dock com lupa, miniaturas das janelas, pilhas de Downloads e mini player · explorador de arquivos próprio (Alt+X) com abas, prévia e OneDrive · pop-ups de volume e brilho · notificações do Windows · texto da tela (OCR) e conta-gotas · Home Assistant · atividades ao vivo para scripts · atualização automática e assinada.

**Escolher arquivos (opcional, desligado):** em Configurações → "Usar o explorador da Ilhota para escolher arquivos" (`own_file_dialog = true`), as janelas Abrir/Salvar de outros programas e o "Mostrar na pasta" do navegador abrem no explorador da Ilhota. Esc ou Cancelar volta para a janela do Windows. Programas como administrador continuam com a do Windows.

## Papel de parede

Papéis de parede animados atrás dos ícones, sem precisar de outro programa. Só no Windows; o
papel de parede do Windows não é alterado. Nesta fase há:

- efeitos prontos, seus vídeos, imagens e GIFs;
- uma galeria para escolher o papel de cada monitor;
- pausa sozinho quando há janela maximizada ou em tela cheia e na bateria, e para com a tela
  apagada.

No lançador, "próximo papel" troca o do monitor onde está o mouse e "pausar papel" pausa ou
continua.

## Acesso remoto
Veja e controle o PC com Windows pela Ilhota de um computador com Linux, com som. Vem desligado.

1. No Windows: Configurações → Integrações → **Permitir controlar este PC**. Se o firewall do Windows perguntar, permita só em redes privadas.
2. Clique em **Mostrar código** e digite o código na Ilhota do Linux. Ele vale por 2 minutos e uma vez só.
3. Um ponto vermelho fica na ilha enquanto alguém está usando o PC. Em **Ver lista** você desconecta ou remove um computador.

Precisa de placa NVIDIA no Windows e funciona na rede local ou por VPN (porta UDP 47810). Tudo vai cifrado, direto entre os dois. Ainda não dá para usar controle de jogo, nem mexer em programas abertos como administrador, nos avisos de permissão e na tela de bloqueio do Windows.

## Instalar

1. Baixe o [`ilhota.exe`](https://github.com/Gustavo-Kraus/Ilhota/releases/latest/download/ilhota.exe).
2. Abra e confirme: instala só para o seu usuário, **sem administrador**.
3. Pronto. Ela abre com o Windows e se atualiza sozinha.

Configure tudo pela própria ilha (engrenagem no rodapé ou botão direito no ícone da bandeja). Para desinstalar: Configurações do Windows › Aplicativos.

> **Spotify não aparece?** Spotify → Configurações → Exibição → ligue "Mostrar sobreposição na área de trabalho ao usar as teclas de mídia".

---

<details>
<summary><b>📋 Todos os recursos, em detalhe</b></summary>

- Música tocando em qualquer app: capa, título, artista, anterior / play-pause / próxima,
  barra de progresso clicável e título rolando na ilha fechada
- Cores da capa: brilho no fundo e cor de destaque
- Sombra suave (janela separada, transparente ao mouse)
- Pop-ups de volume e brilho na ilha. As teclas de volume são capturadas, então o
  pop-up do Windows não aparece (`replace_volume_keys = false` para desligar).
  Roda do mouse em cima da ilha muda o volume do app que está tocando (Spotify,
  navegador...) ou do Windows (`wheel_target`).
- Abas na ilha aberta: Música, Controles (Bluetooth e rede/Wi-Fi; botão direito abre
  as Configurações) e Notificações (central de notificações; clique remove, "Limpar").
- Avisos rápidos: aparelho Bluetooth conectou/desconectou, notificação nova.
- Aba Hoje: clima completo com os próximos 5 dias (Open-Meteo, `weather_city`; de hora em
  hora a ilha fechada mostra o clima, `weather_peek`) e próximos eventos do Google Agenda,
  com aviso antes de cada evento.
- Letras sincronizadas (LRCLIB): linha cantada na ilha fechada e aba Letra (clique pula).
- Timer de foco (aba Controles): contagem na ilha fechada, aviso ao terminar.
- Explorador de arquivos (Alt+X, configurável): Acesso rápido, contas do OneDrive
  (pessoal e corporativa, com status nuvem/local), discos; lista com ícones do Windows,
  ordenação, busca, barra de endereço; menu de contexto do próprio Windows; prévia ao
  lado com os mesmos manipuladores do Explorer (PDF, Office, imagens, texto...).
  Seleção múltipla (Ctrl/Shift+clique, Ctrl+A, Shift+setas), arrastar e soltar (para
  fora, para pastas e para dentro), lista ou grade com miniaturas, abas.
  Atalhos: Enter, Backspace, Alt+←/→, F2, F5, Del, Ctrl+C/X/V, Ctrl+A, Ctrl+Shift+N,
  Ctrl+Shift+A (inverte a seleção), Ctrl+Shift+C (copia o caminho), Ctrl+L/Alt+D, Ctrl+F, Ctrl+H (ocultos), Ctrl+P/Alt+P (prévia), Esc (fecha a prévia),
  Ctrl+T/Ctrl+W/Ctrl+Tab (abas), Ctrl+Shift+T (reabre a aba fechada), clique do meio
  abre pasta em aba nova, Alt+Enter (propriedades), Ctrl+roda (lista ou miniaturas).
  Digitar o começo de um nome pula para ele.
  Barra de endereço: Ctrl+C copia o caminho, Ctrl+V cola e abre (ou botão direito);
  `cmd`, `powershell`, `pwsh` ou `wt` abre o terminal na pasta (Windows).
  Busca nas subpastas (Enter na caixa de busca; aceita `*.pdf`) e Acesso rápido igual ao do Windows.
  Filtros (botão ao lado de "Ordenar" ou Ctrl+Shift+F): tipo, data e tamanho, nesta pasta ou
  com subpastas. Os ligados aparecem acima da lista; clicar num deles o tira. Também dá para
  digitar na busca: `tipo:imagem` (`video`, `musica`, `documento`, `compactado`, `pasta` ou a
  extensão, `tipo:pdf,docx`), `tamanho:>100mb` (`<1gb`, `1mb..5mb`) e `data:hoje` (`ontem`,
  `semana`, `mes`, `ano`, `2026`, `12/2026`, `>25/12/2026`).
  A barra de status mostra o espaço livre do disco.
  Mapa do disco (botão ao lado de "Ver em grade" ou Ctrl+Shift+M): os itens da pasta em blocos do
  tamanho do que ocupam, com os ocultos; duplo clique entra, e o mesmo botão volta ao modo normal.
  O que só está na nuvem conta zero. As abas abertas voltam quando o explorador é reaberto.
- Ilha fechada viva: as barrinhas dançam no ritmo do som que está saindo, o selo do
  Claude respira, os pontinhos fazem onda e a troca música ↔ Claude desliza. Só roda
  enquanto algo toca ou o Claude trabalha (desligue em Comportamento → "Animações na
  ilha fechada"). Os quadros seguem o vsync do monitor (60 por padrão; mude em
  "Quadros por segundo", até a taxa da sua tela).
- A ilha fechada cresce ou encolhe com o texto (música, Claude, download), até a
  "Largura máxima" em Tamanho; passou disso, o título rola.
- Bateria: fone, mouse, teclado e controle Bluetooth mostram a bateria no bloco do
  Bluetooth (aba Controles), uma linha por aparelho; ao conectar, o aviso diz a porcentagem; com 15% ou menos,
  aviso de bateria fraca. Controles Xbox também (Windows.Gaming.Input) e headsets
  Corsair sem fio pelo receptor USB (HS80, HS70, Virtuoso), sem precisar do iCUE.
- Timer e cronômetro na aba Controles: clique começa/pausa, botão direito zera; role o
  mouse em cima do timer parado para escolher os minutos. Rodando, aparecem na ilha
  fechada (o foco tem prioridade).
- Spotify mais completo: coração para curtir e "A seguir" (próxima da fila) na aba de
  música. Crie um app em developer.spotify.com com o Redirect URI
  `http://127.0.0.1:47823/callback`, cole o Client ID em Música e clique em Conectar.
  A fila só vem para contas Premium.
- GitHub Actions: coloque "dono/repo" em Avançado → "GitHub: repositórios"; workflow
  rodando aparece na ilha fechada com o tempo, e avisa quando passa ou falha. Sem token
  só repositórios públicos (usa ETag para caber no limite de 60 consultas/hora).
- Câmera e microfone: pontinho verde (câmera) ou laranja (microfone) na ponta da ilha
  enquanto algum app usa, e um aviso dizendo qual app começou a usar.
- Prateleira: arraste arquivos até a ilha e solte; eles ficam na aba Prateleira (só o
  caminho, nada é copiado). Depois arraste de lá para qualquer pasta, e-mail ou
  conversa, um por um ou com "Arrastar tudo". Clique abre; o X tira da prateleira.
- Downloads e cópias: enquanto um navegador baixa algo na pasta Downloads ou o Explorer
  copia arquivos, a ilha fechada mostra o nome, o tamanho/velocidade ou a porcentagem
  e uma barrinha; avisa quando termina.
- Avisos do Claude Code: "terminou", "pede permissão", "espera você" aparecem na ilha
  (clique abre o Claude). Ligue com hooks no `~/.claude/settings.json`:
  `{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"C:/Users/<você>/AppData/Local/Programs/Ilhota/ilhota.exe","args":["--claude-hook"],"async":true}]}],"Notification":[...mesmo...]}}`
- Enquanto o Claude trabalha, a ilha fechada mostra o que ele está fazendo ("Editando
  main.rs", "Rodando cargo build"...), alternando com a música (7 s música, 4,5 s Claude);
  sem música fica só o Claude. Precisa também dos hooks UserPromptSubmit, PreToolUse e
  SessionEnd com o mesmo comando.
- Arraste a ilha com o mouse para qualquer lugar do topo (gruda no meio); ou
  Configurações › Tamanho › Posição na tela / Travar.
- Jogos em tela cheia: a ilha vira uma faixa fina com FPS, CPU, GPU e temperatura da
  GPU (NVIDIA, pela NVML que vem no driver), temperatura do processador (quando o PC informa, como em
  muitos notebooks, ou com o Core Temp aberto), "Discord" aceso quando alguém fala na
  chamada, aparelho com bateria fraca (ex.: HS80 12%) e os avisos que chegarem
  (timer, build terminou...) por 6 s. FPS precisa de permissão uma vez:
  Configurações › Jogos › Permissão para ler o FPS (depois, sair e entrar na conta). Ou a ilha some.
- Lançador (Alt+Espaço; se o PowerToys Run já usa, fica Win+Alt+Espaço): busca
  programas (menu Iniciar e apps da Loja) e arquivos das pastas pessoais, faz contas
  (`2+3*4`, `20% de 150`), converte (`10 km em mi`, `100 f em c`, `2 gb em mb`),
  mostra o histórico do copiar (só na memória; ignora o que gerenciadores de senha
  marcam como privado) e roda comandos (`timer 10`, `foco`, `próxima`, `config`,
  `bloquear`). Enter abre, Ctrl+Enter mostra na pasta, Esc fecha.
  Ao lado abre um painel com os programas que você mais usa e alguns sugeridos (→ entra
  nele, ← volta); ao pesquisar, ele vira a prévia do item: miniatura, começo do texto, o que
  tem na pasta, o resultado da conta. Se não couber na tela, o painel não aparece.
  Também: `? pergunta` (resposta curta do Claude na própria ilha; precisa da sua
  chave da API em `claude_api_key`), `som` / `saida fone` (troca a saída de som),
  `salvar layout trabalho` e `layout trabalho` (guarda e devolve a posição das
  janelas, abrindo o que estiver fechado), `faltam` (contagens regressivas), `ocr` e `cor`.
- Texto da tela (Alt+Shift+T): recorte do Windows → reconhecimento de texto do próprio
  Windows → área de transferência. Conta-gotas (Alt+Shift+C): clique em qualquer
  ponto da tela e o `#HEX` vai para a área de transferência.
- Placar do seu time (`football_team`, placar público da ESPN): selo na ilha fechada
  durante o jogo, aviso de começo, gol e fim. Contagens regressivas (`countdowns`) na
  aba Hoje e no resumo da manhã. Lembretes de água e 20-20-20 (não aparecem em jogo,
  vídeo, reunião nem foco). Rostinho com rotina: dorme com o PC parado e comemora.
  Com música tocando, o rostinho dança no lugar das barrinhas: balança na batida, faz
  festa nas rápidas e fica calmo nas lentas (`face_music`).
- **Dock** (Windows): barra de apps flutuante embaixo, no centro, com cantos arredondados,
  fundo translúcido no estilo da ilha e ícones que crescem quando o mouse passa (lupa).
  Mostra os fixados e os apps abertos (pontinho embaixo), com divisória entre eles; o
  primeiro botão abre o lançador. Clique abre o app, traz para frente, minimiza ou alterna
  entre as janelas; botão do meio abre outra janela; botão direito: fixar/desafixar,
  fechar, configurações. Reserva o espaço embaixo (janelas maximizadas param em cima),
  some em tela cheia e pode esconder sozinha. Tudo em Configurações › Dock (tamanho,
  lupa, opacidade, cantos, posição esquerda/centro/direita, fixados em `dock_apps`).
  - Esconde a barra de tarefas do Windows (e devolve igual ao desligar).
  - Lixeira no fim (soltar arquivos manda para ela; ícone vazio/cheio; "Esvaziar" pergunta
    pelo próprio Windows), botão da bandeja (configurações rápidas, notificações, ícones da
    bandeja, Gerenciador de Tarefas) e relógio com bateria — clique abre um calendário com
    os próximos eventos da agenda.
  - No Linux, a bateria do notebook tem ícone próprio ao lado do relógio (`dock_battery`) e
    na ilha. O clique mostra quanto carregou e gastou por minuto, hora ou dia, consumo em
    watts, tempo restante e saúde. O histórico é o do UPower (até 7 dias).
  - Gerenciador de tarefas próprio, no botão ao lado da bandeja (`dock_tasks`): processos
    (apps, árvore ou lista, com painel de detalhes; finalizar, suspender, prioridade), desempenho
    (CPU geral ou por núcleo, memória, discos, rede, GPU, bateria), serviços, inicialização,
    conexões, histórico e um monitor para a área de trabalho. O histórico vem ligado, guarda
    30 dias em `%APPDATA%\Ilhota\tarefas` (pode chegar a uns 350 MB) e só grava com o
    gerenciador aberto; dá para desligar em Ajustes. Processos e serviços de administrador
    só mudam com a Ilhota como administrador.
  - Páginas, no botão logo depois da Lixeira (`dock_paginas`): uma janela para escrever,
    com a lista de páginas ao lado, título e texto. Grava sozinha enquanto você digita, em
    `%APPDATA%\Ilhota\paginas` (um arquivo por página), e tem blocos (títulos, listas, tarefas, citação, subpáginas; menu pelo "/" ou "+"), lixeira com
    restauração, desfazer (Ctrl+Z), refazer
    (Ctrl+Y ou Ctrl+Shift+Z) e copiar/colar.
  - Papéis de parede animados, no botão ao lado das Páginas (`dock_papeis`), no menu da
    bandeja ou no lançador ("papel de parede", "próximo papel", "pausar papel"): detalhes em
    [Papel de parede](#papel-de-parede). Só no Windows.
  - Ações rápidas no botão direito (janela anônima nos navegadores, pastas no Explorer,
    tocar/pular na música, abrir local do arquivo) e grupos de apps (`dock_groups`:
    "Trabalho = code, chrome") que abrem juntos.
  - Roda do mouse num app: volume dele (ou passa pelas janelas, se tiver várias).
  - Reflexo dos ícones, encolhe sozinha quando não cabe, animação "gênio" ao abrir e
    minimizar, mini player (⏮ ⏯ ⏭) em cima do disco da música e a ilha e a dock pegam a
    cor da capa enquanto toca.
  - Vidro translúcido com desfoque de verdade por trás; temas ilha, escuro, claro, vidro e
    "cor da música".
  - Miniaturas das janelas ao parar o mouse; pilhas de Downloads/Documentos com os arquivos
    recentes; arrastar para reordenar (para cima remove); soltar arquivos num app abre com ele.
  - Capa da música girando no ícone do Spotify, bolinha de notificações, barra de progresso
    (downloads, cópias, jogos), app em foco destacado, apps entrando/saindo com animação.
  - Win+1…9 abre o app da posição N; clicar num aviso de notificação traz o app para frente.
- Downloads e atualizações de jogos da **Steam** e da **Epic** viram atividades na ilha:
  barra de progresso, velocidade e aviso "pronto para jogar" (`game_downloads`; a Epic
  não informa o progresso, então a conta é pelo tamanho da pasta). Teste: `ilhota.exe --jogos`.
- Cotações em reais (dólar, euro, bitcoin; `quotes`, AwesomeAPI a cada 5 min) na aba Hoje,
  uma delas no selo da ilha fechada (`quote_badge`) e aviso quando passar de um valor
  (`quote_alerts = "USD > 5,80, BTC < 250000"`). Só informativo.
- Rostinho com o clima: guarda-chuva na chuva, gotinha de suor no calor (30°+) e cachecol
  no frio (13° ou menos) (`face_weather`).
- **Home Assistant**: botões de luzes e tomadas na aba Controles (`ha_entities`) e aviso
  "Tocaram a campainha" (`ha_doorbell`, `binary_sensor` ou `event`). Configure `ha_url` e
  um token de longa duração (`ha_token`) em Configurações › Módulos.
- Aba do Discord (Windows): quem está na call com você, quem está falando (anel verde),
  quem está mutado, e botões Mutar/Ensurdecer; aviso se te mutarem por outro lugar. Usa
  o RPC local do app do Discord aberto. Precisa de um app seu em
  discord.com/developers (em OAuth2, adicione o redirect `http://127.0.0.1`): ligue em
  Configurações › Módulos, cole Client ID e Secret, e clique em Conectar (o Discord
  pede para autorizar uma vez). Teste: `ilhota.exe --discord`.
- Atividades ao vivo: qualquer programa ou script mostra na ilha o que está fazendo,
  com barra de progresso, botões e aviso no fim (aba Atividades aparece enquanto há
  alguma). O jeito mais fácil é rodar o comando pela Ilhota:
  `ilhota.exe --run -- cargo build --release` (mostra o tempo, pega "42%" ou "12/340"
  da saída, botão Parar, aviso "terminou"/"falhou"). Ou pela API:
  `POST http://127.0.0.1:47821/activity {"id":"render","title":"Render","progress":40,"buttons":[{"id":"stop","label":"Parar"}]}`,
  depois `{"id":"render","state":"done"}` (ou `failed`, `end`); cliques nos botões
  em `GET /activity/clicks?id=render`. Pela linha de comando:
  `ilhota.exe --activity render --title Render --progress 40` … `--done`.
- Extensões por pasta: cada uma é uma pasta em `extensoes/` ao lado do `config.toml`
  (digite `extensoes` no lançador para abrir) com um `extensao.toml` e um script
  (`ps1`, `bat`/`cmd`, `exe`, `py`; `sh` no Linux). Exemplo, `extensoes/deploy/extensao.toml`:

  ```toml
  nome = "Deploy"
  descricao = "Publica o site"
  comando = "deploy"        # opcional: "deploy prod" no lançador roda com o argumento prod
  executar = "deploy.ps1"   # arquivo dentro da pasta (sem .. e sem caminho absoluto)
  a_cada = "5m"             # opcional (mínimo 1m): roda sozinha e mostra a saída na ilha
  ```

  O comando roda como `--run` (tempo, progresso, Parar, aviso de terminou/falhou). Com
  `a_cada`, a 1ª linha da saída vira aviso, ou um JSON
  `{"title":"Build","progress":40,"state":"running"}` alimenta uma atividade (limites:
  30 s e 64 KB por rodada; precisa da API local ligada). Segurança: extensão nova vem
  **desligada**; ligue em Configurações › Extensões (mostra nome e comando). Se o
  `extensao.toml` ou o script mudarem depois (SHA-256), ela desliga sozinha e avisa.
- Celular (Android, pelo app **KDE Connect**, protocolo aberto): notificações do
  celular aparecem na ilha (responder WhatsApp/Telegram direto dela), chamada
  tocando com botão de silenciar, bateria do celular junto das outras e "tocar o
  celular" para achar. Vem desligado porque escuta na rede local: Configurações ›
  Módulos › Celular (KDE Connect) (o Windows pergunta pelo firewall uma vez; permita em rede
  privada). No celular: instale o KDE Connect, abra, toque no PC e em Parear; na
  ilha aparece o mesmo código dos dois lados — confira e aceite. Para as
  notificações, o app pede o acesso a notificações do Android.
- API local para scripts: `POST http://127.0.0.1:47821/notify {"title","body","icon"}`
  ou `ilhota.exe --notify "título" "detalhe" check`. Pedidos vindos de páginas da web
  são recusados (403), para nenhum site aberto no navegador mostrar avisos na ilha;
  scripts, `curl`, PowerShell e o endereço digitado na barra do navegador funcionam.
- CPU, RAM, bateria e relógio
- Modo `island` (flutuante) ou `notch` (preso ao topo, com curvas), tamanhos, cantos, cores e fonte configuráveis
- Esconde em tela cheia; modo auto-ocultar
- ~11 MB no Gerenciador de Tarefas, 0% de CPU parada (só redesenha quando algo muda)

Se a música do Spotify não aparecer: Spotify → Configurações → Exibição → ligar
"Mostrar sobreposição na área de trabalho ao usar as teclas de mídia".
`ilhota.exe --media-test` mostra o que o Windows está informando;
`ilhota.exe --volume [id-do-app]` mostra o volume atual e se o brilho é controlável;
`ilhota.exe --sys-test` mostra Bluetooth, rede e notificações;
`ilhota.exe --weather "Cidade"` testa o clima;
`ilhota.exe --explorer-snapshot saida.png [pasta] [item]` desenha o explorador num PNG.

</details>

<details>
<summary><b>📅 Conectar o Google Agenda</b></summary>

1. https://console.cloud.google.com → crie um projeto.
2. APIs e serviços → Biblioteca → ative a **Google Calendar API**.
3. Tela de consentimento OAuth → tipo Externo; adicione seu e-mail como usuário de
   teste. (Para o login não expirar em 7 dias, publique o app: "Publicar app".)
4. Credenciais → Criar credenciais → ID do cliente OAuth → **App para computador**.
5. Copie o ID e a chave secreta para `google_client_id` / `google_client_secret`.
6. Ícone da bandeja → Conectar Google Agenda (abre o navegador).

Notificações: se a aba ficar vazia, confira se as notificações estão ligadas em
Configurações → Sistema → Notificações.

</details>

<details>
<summary><b>🔄 Instalação e atualização, em detalhe</b></summary>

Baixe o `ilhota.exe` do [último release](https://github.com/Gustavo-Kraus/Ilhota/releases/latest)
e abra: ele pergunta se instala (sem administrador). Ou, compilando:

```powershell
cargo build --release
target\release\ilhota.exe --install
```

Copia para `%LOCALAPPDATA%\Programs\Ilhota`, cria o atalho no menu Iniciar, liga o
iniciar com o Windows, aparece em Configurações › Aplicativos › Aplicativos
instalados (desinstalar por lá) e abre. Rodar de novo atualiza (fecha a aberta e
troca). `ilhota.exe --uninstall` desfaz (a configuração fica).

Atualização automática: a cópia instalada procura versão nova nos Releases a cada
12 h, baixa, confere o SHA-256 e a assinatura e avisa na ilha — clique no aviso (ou na bandeja ›
Atualizar) para trocar. Desligue em Configurações › Avançado › Atualizar sozinha;
"Procurar atualização" fica na bandeja. A assinatura (ECDSA P-256, arquivo `.sig`
junto do executável) é o que garante que o release saiu de quem tem a chave
privada; a chave pública está em `src/update.rs` e em `packaging/assinatura-publica.pem`.
Release sem `.sig` ou com assinatura que não confere é ignorado.

</details>

<details>
<summary><b>🐧 Linux (KDE Plasma)</b></summary>

É a mesma Ilhota do Windows, com o mesmo código da ilha. Feita para o **KDE Plasma 6
(Wayland)**, que é onde ela é testada; lista de janelas, atalhos globais, conta-gotas e
layouts dependem do KWin.

- A ilha inteira: música (MPRIS), letra, agenda, clima, controles, notificações, prateleira,
  notas, atividades ao vivo, celular (KDE Connect), Discord, Conexões e o painel de configurações
- Lançador, dock, explorador de arquivos, gerenciador de tarefas e Páginas
- Atualiza sozinha pelos Releases (`ilhota-linux-x86_64` + `.sha256` + `.sig`), do mesmo jeito
  do Windows
- Configuração em `~/.config/ilhota/config.toml`; salvou, recarregou

O que muda no Linux:

- Alt+Espaço costuma ser do KRunner: nesse caso o lançador fica com Win+Alt+Espaço, e a ilha avisa
- A dock não esconde o painel do Plasma: se ele fica embaixo, mude-o de lugar ou deixe-o ocultar
  sozinho nas configurações do Plasma (ou desligue a dock nas da Ilhota)
- Captura de tela usa o Spectacle; copiar texto da tela, o Tesseract (`tesseract-data-por`)
- Não existem por lá: FPS nos jogos, fones Corsair pelo iCUE, contas do OneDrive e os menus que
  programas do Windows põem no explorador

Cada sistema tem o seu executável, compilado do mesmo código: `ilhota.exe` no Windows,
`ilhota` no Linux (o código só do Windows nem entra no binário do Linux, e vice-versa).

Arch Linux — pacote (o jeito normal; o pacman cuida de atualizar e remover):

```bash
cd packaging/arch
makepkg -si
```

Instala `/usr/bin/ilhota`, o atalho no menu e o início automático da sessão.

Sem pacote, só para o seu usuário (precisa de `sudo pacman -S --needed rust base-devel`):

```bash
cargo build --release
./target/release/ilhota --install
```

Copia para `~/.local/bin/ilhota`, cria o atalho no menu e no início da sessão
(`~/.config/autostart`) e abre. `ilhota --uninstall` desfaz (a configuração fica).
Ou baixe o `ilhota-linux-x86_64` do [último release](https://github.com/Gustavo-Kraus/Ilhota/releases/latest),
`chmod +x` e rode com `--install`.

Para testar: `ilhota --snapshot <pasta>` salva PNGs; `ILHOTA_DIR=<pasta>` usa outra configuração
sem mexer na sua.

</details>

<details>
<summary><b>🛠️ Para quem desenvolve</b></summary>

### Rodar sem instalar

```
cargo build --release
target\release\ilhota.exe
```

Configuração: dentro da própria ilha (engrenagem no rodapé, botão direito no fundo da
ilha, ou bandeja → *Configurações…*). Tudo vale na hora e é salvo em
`%APPDATA%\Ilhota\config.toml` (os comentários do arquivo ficam). Editar o arquivo à
mão também funciona: salvou, recarregou.

`ilhota.exe --snapshot <pasta>` salva alguns estados da ilha em PNG (para testar o visual).

### Publicar uma versão

Publicar uma versão: suba o `version` do `Cargo.toml`, faça commit e
`git tag v0.2.0 && git push origin v0.2.0` — o GitHub Actions
(`.github/workflows/release.yml`) testa, compila, assina e publica `ilhota.exe` +
`ilhota.exe.sha256` + `ilhota.exe.sig`, com as notas montadas dos assuntos dos
commits desde a tag anterior. O repositório precisa do segredo `ILHOTA_SIGN_KEY`
com a chave privada (PEM); sem ele o job para antes de publicar. Como criar,
conferir e trocar a chave: `packaging/LEIA-ME-assinatura.md`.

</details>
