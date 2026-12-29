# Papel de parede animado (motor próprio)

**Pedido:** o nosso próprio "Wallpaper Engine", todo em Rust, sem depender de outro programa: galeria com wallpapers já
prontos, trazidos de fontes gratuitas, uma listagem onde dá para adicionar novos, e as mesmas configurações.
**Estado:** aprovado pelo usuário em 2026-12-29. Prova curta feita: passou. Só Windows.

## Caminhos considerados
1. **Motor próprio dentro da ilhota, em processo separado (escolhido).** O mesmo `ilhota.exe` se abre de novo como
   `--papel` e só desenha o fundo. Se um vídeo ou driver quebrar, a ilha e a dock continuam.
2. Motor no processo da ilha: menos código, mas o release usa `panic = "abort"`; uma falha derrubaria tudo.
3. Controlar o Wallpaper Engine instalado: descartado pelo usuário em 2026-12-29.

Tecnologia (decisão nossa): Direct3D 11, efeitos em HLSL, vídeo pelo Media Foundation, GIF e imagem pelo WIC. Tudo vem
com o Windows. Nenhuma crate nova; só features novas do `windows` 0.58.

## Metas e limites
- Parado ou coberto por um jogo, não gasta GPU. A ilha continua desenhando só por evento.
- O papel de parede do Windows nunca é alterado: nossa janela só fica por cima dele. Fechou ou caiu, o original aparece.
- **Não abre as cenas da Workshop por inteiro** (`scene.pkg`; ver "Trazer do Wallpaper Engine"): o formato não tem documentação pública e os termos da Steam não dão
  licença para usar esse conteúdo fora dela. Vídeo e imagem que a pessoa tenha direito de usar abrem normalmente.
- Nada é baixado sem clique da pessoa. Nada de conteúdo da Steam, do Pexels (os termos proíbem app de wallpaper) ou do
  Shadertoy no catálogo.

## O que a pessoa vê
Janela **Papéis de parede**, aberta pelo botão da dock, pela bandeja ou pelo lançador ("papel de parede", "próximo
papel", "pausar papel").

```
╭ Papéis de parede ───────────────────── 🔍 buscar ───── ⚙ ─ ✕ ╮
│ Instalados │ Catálogo │ Listas        [+ Adicionar]           │
│ ┌───────┐ ┌───────┐ ┌───────┐ ┌───────┐ │ Chuva no vidro      │
│ │ Chuva │ │Aurora │ │ Terra │ │  ...  │ │ [prévia ao vivo]    │
│ │  ✓    │ │       │ │  ⬇    │ │       │ │ Velocidade  ──●──   │
│ └───────┘ └───────┘ └───────┘ └───────┘ │ Cor         ■       │
│ ┌───────┐ ┌───────┐ ┌───────┐ ┌───────┐ │ Alinhamento Cobrir▾ │
│ │       │ │       │ │       │ │       │ │ Brilho      ──●──   │
│ └───────┘ └───────┘ └───────┘ └───────┘ │ [Restaurar][Aplicar]│
╰ Monitor 1 ▾ ─────────────── ⏸ Pausar   🔇 Mudo   ⏹ Desligar ──╯
```

- **Instalados:** os que vêm prontos, os baixados e os da pessoa. Um clique mostra; "Aplicar" ou clique duplo põe no fundo.
- **Catálogo:** listagem com prévia, autor, licença, tamanho e link da origem. Baixa um por um, com progresso.
- **Adicionar:** botão ou arrastar para a janela: MP4, GIF, PNG, JPG ou um efeito `.hlsl`. O arquivo é copiado para a
  pasta da ilhota; o original não é tocado.
- **Trazer do Wallpaper Engine** (pedido do usuário em 2026-12-29): botão que acha a pasta pela Steam e lista o que já
  está no PC. Só uso pessoal, no próprio PC: nada disso entra no catálogo nem sai da máquina. O uso fora da Steam é uma
  área cinzenta dos termos dela, e a janela diz isso.
  - **Vídeo:** usa o arquivo de onde ele está, sem copiar (o do usuário tem 1,4 GB).
  - **Cena:** fase 2, com prova antes. O pacote abre e lista os arquivos; falta saber ler as texturas (`.tex`). A meta é
    trazer a imagem principal com um movimento nosso, não a cena igual. Candidatas do usuário: Star Citizen "Alone", gato
    no Windows XP e Angled Waves. As de 3D, relógio ou muitas camadas ficam de fora.
- **Listas:** fase 2.

## Tipos de papel de parede
| Tipo | Como | Garantia |
|---|---|---|
| Efeito | shader HLSL compilado na hora pelo `d3dcompiler_47.dll` do Windows | os que vêm prontos e os da pessoa usam o mesmo caminho |
| Vídeo | `IMFMediaEngine` com a placa de vídeo decodificando, em laço | MP4 H.264. WebM, HEVC e AV1 só se o Windows tiver o codec; senão, aviso claro |
| | Vídeo que não foi feito para repetir: o último quadro se dissolve no começo, em meio segundo | |
| Imagem | WIC, reduzida ao tamanho da tela ao abrir, com movimento leve opcional (aproximação lenta, partículas) | PNG, JPG |
| GIF | WIC, quadro a quadro, respeitando atraso e descarte de cada quadro | GIF |

Cada um é uma pasta `%APPDATA%\Ilhota\papeis\<id>\` com o arquivo, `previa.jpg` e `papel.json`: título, tipo, arquivo,
autor, licença, origem e **propriedades**. Tipos de propriedade: chave, cor, deslizante e opções. Elas chegam ao
shader num buffer de constantes, na ordem do arquivo. O que a pessoa mudou fica em `papeis\estado.json`, separado.

## Configurações, comparadas com as do Wallpaper Engine
**Por papel (fase 1):** velocidade, volume, alinhamento (cobrir, ajustar, esticar, centralizar, livre com zoom e
posição), inverter, brilho, contraste, saturação, matiz, e as propriedades do próprio papel.

**Reprodução (fase 1),** cada situação com *continuar*, *silenciar*, *pausar* ou *parar e liberar memória*:

| Situação | Padrão |
|---|---|
| Outro app em foco | continuar |
| Outro app maximizado | pausar |
| Outro app em tela cheia | pausar |
| Outro app tocando áudio | continuar |
| Tela desligada ou PC bloqueado | parar |
| Notebook na bateria | pausar |

Maximizado e tela cheia valem só para o monitor onde o app está. Quando duas regras valem, vence a que gasta menos.

**Geral (fase 1):** quadros por segundo (padrão 30), escala de resolução, suavização, volume geral e mudo, ligar com
a ilhota, um papel por monitor (o estado é guardado por monitor; monitor novo começa sem papel), reabrir depois de falha, prioridade do processo.

**Fase 2:** listas (ordem fixa ou aleatória; trocar por tempo, hora do dia, dia da semana, dia e noite ou ao entrar),
transições, regras por aplicativo, perfis, atalhos globais, esconder os ícones, um papel esticado em todos os monitores,
reagir à música, cor da ilha e da dock tirada do papel.

**Fase 3:** editor (camadas, máscaras e movimento sobre uma imagem) e papel que reage ao mouse.

**De fora:** papéis em HTML (pediriam o WebView2, um navegador inteiro), cenas da Workshop, HDR, protetor de tela, tela de
bloqueio animada, reflexos, sombras e afins, que só existem em cenas 3D.

## Motor
- **Janela:** filha do `WorkerW` que fica dentro do `Progman`, atrás dos ícones; uma por monitor; não recebe cliques.
  Em 2026-12-29, no Windows 26300 do usuário, o Wallpaper Engine estava preso exatamente aí (`Progman > WorkerW >
  WPEDesktopDX11Window`). Se o `WorkerW` não existir, pede-se ao `Progman` com a mensagem `0x052C`, que não é
  documentada pela Microsoft. No Windows mais antigo o `WorkerW` é uma janela separada; tratar os dois casos.
- **Outro motor já na camada:** a ilhota não liga o dela; avisa e oferece tentar de novo. Nunca fecha o outro programa.
- **Reancorar** quando o Explorer reinicia (`TaskbarCreated`), muda a resolução, o DPI ou os monitores.
- **Conversa com a ilha:** a ilha grava `estado.json` (arquivo temporário e troca) e avisa a janela do motor por
  mensagem. O motor sai sozinho se a ilha morrer (espera pelo processo pai).
- **Queda:** a ilha reabre o motor. Duas quedas em um minuto com o mesmo papel: ele é marcado com problema e o motor
  fica desligado, com aviso. A marca sobrevive a reiniciar e só sai quando a pessoa clica em "Tentar de novo". Dispositivo de vídeo perdido: recria uma vez sem fechar.
- **Efeito da pessoa** é código que roda na placa de vídeo. Um efeito ruim pode travar a tela por uns segundos até o
  Windows reiniciar o driver. Ao adicionar um `.hlsl`, a janela avisa isso. Sem `#include`.

## Catálogo
- `catalogo.json` num repositório só dele (`Ilhota-papeis`), com título, autor, licença, página de origem, endereço do arquivo, tamanho e
  SHA-256. Quando ele muda na `main`, uma automação do GitHub assina com uma chave própria do catálogo e
  publica `catalogo.json` e a assinatura num release fixo, `catalogo`. Fora do repositório da ilhota porque as versões
  já instaladas leem o primeiro item do feed de releases, e um "catalogo" ali esconderia atualizações. O app lê dali e recusa assinatura inválida. Assim
  a pessoa recebe papéis novos sem atualizar o app. Sem internet, vale a última cópia boa.
- O arquivo baixado é uma cópia nossa, no mesmo release `catalogo`: vídeo em MP4 H.264 sem som, imagem reduzida para no
  máximo 3840 de largura. Assim abre em qualquer Windows, e o SHA-256 não quebra se a fonte trocar o arquivo. Autor,
  licença, link da origem e "adaptado pela Ilhota" ficam à vista. Converter é um preparo único nosso, com ferramenta à
  parte; o app não precisa dela. Só por HTTPS. Baixa direto para o disco, com progresso e cancelar; confere tamanho e
  SHA-256 antes de instalar; sobra é apagada. **O `http.rs` atual não serve**: guarda tudo na memória e corta em 32 MiB
  sem avisar. Entra uma função nova de baixar para arquivo.
- Só domínio público, CC0 ou CC BY, com autor e licença à vista, mais material da NASA sem crédito de
  terceiros. Fonte nova entra só depois de ler a licença.
- Prévia sai do próprio repositório; abrir a aba não consulta as fontes.

### Prontos, feitos por nós (dentro do exe, funcionam sem internet)
Chuva no vidro, aurora, estrelas em profundidade, ondas ao pôr do sol, neve, vaga-lumes, nebulosa, grade retrô, fumaça
colorida e relevo de linhas. Escritos do zero, cada um com cores e velocidade ajustáveis.

### Primeira leva para baixar
Licença lida na página ou no registro oficial de cada item. Nada foi baixado ainda: o codec, a duração exata, o
SHA-256 e a imagem em si são conferidos antes de publicar o catálogo.

| Papel | Autor | Licença | Tamanho |
|---|---|---|---|
| [Fases da Lua](https://science.nasa.gov/svs/moon-phases-loop) (feito para repetir) | NASA SVS, Ernie Wright | NASA (1) | 1080p, 3,4 MB |
| [Aurora vista da Estação Espacial](https://science.nasa.gov/svs/aurora-australis-as-seen-from-iss) | NASA SVS | NASA (1) | 1080p, 43 MB |
| [Correntes do oceano](https://science.nasa.gov/svs/updated-ecco-2014/) | NASA SVS, C. Henze | NASA (1) | 1080p, 199 MB |
| [Neve na cerca](https://commons.wikimedia.org/wiki/File:FluffySnowfallByFence.webm) | Extemporalist | CC0 | 1080p, 71 MB |
| [Neve em Berlim](https://commons.wikimedia.org/wiki/File:Berlin_Karow_lub_2025-01-10_Snowfall.webm) | Lukas Beck | CC BY 4.0 | 4K, 47 MB |
| [Nuvens no Novo México](https://commons.wikimedia.org/wiki/File:Cloud_timelapse_in_New_Mexico.webm) | John Fowler | CC BY 2.0 | 1080p, 21 MB |
| [Chicago à noite](https://commons.wikimedia.org/wiki/File:Night_view_of_Chicago.webm) | Julian Boed | CC BY 2.0 | 1080p, 6 MB |
| [Rodovia à noite](https://commons.wikimedia.org/wiki/File:I-355_South_from_I-55_to_I-80_Night_Timelapse_(November_2025).webm) | Illinois-Roadbuff | CC BY 4.0 | 4K, 99 MB |
| [A Grande Onda](https://commons.wikimedia.org/wiki/File:Great_Wave_off_Kanagawa2.jpg) | Hokusai | domínio público | 8242x5640 |
| [Campo de trigo com ciprestes](https://www.metmuseum.org/art/collection/search/436535) | Van Gogh, The Met | domínio público | a conferir |
| [Fogos celestes](https://commons.wikimedia.org/wiki/File:NASA_Unveils_Celestial_Fireworks_as_Official_Hubble_25th_Anniversary_Image.jpg) | NASA, ESA, Hubble Heritage Team | domínio público (2) | 8919x6683 |
| [Nebulosa da Hélice](https://commons.wikimedia.org/wiki/File:Comets_Kick_up_Dust_in_Helix_Nebula_(PIA09178).jpg) | NASA/JPL-Caltech/Univ. of Ariz. | domínio público | 4279x3559 |

(1) A página do item não traz licença própria. Vale a regra geral da NASA: em geral sem direito autoral nos EUA, com
crédito, sem usar o logotipo e sem sugerir apoio dela. (2) O Commons diz domínio público; a ESA costuma usar CC BY 4.0.
Mostrar o crédito completo atende aos dois.

Os tamanhos são os do arquivo original; a nossa cópia convertida muda. Itens com pessoa identificável, marca em destaque
ou placa legível saem na conferência visual.

## Fases
0. **Prova curta, fora do projeto:** janela atrás dos ícones, Direct3D nela, um MP4 em laço sem engasgo, e compilar com
   as features novas. Tentar primeiro o que o Wallpaper Engine usa neste PC (`ex=0x8280000`: `WS_EX_LAYERED`,
   `WS_EX_NOREDIRECTIONBITMAP` e `WS_EX_NOACTIVATE`) com `CreateSwapChainForHwnd`; só depois DirectComposition. Janela
   filha em camadas exige `supportedOS` do Windows 8 ou mais novo no manifesto, e o nosso já declara o do 10. Precisa do ok da pessoa para
   reiniciar o Explorer e baixar um MP4 de teste (Fases da Lua, 3,4 MB). O Wallpaper Engine precisa estar fechado nessa hora, e quem fecha é a pessoa. Passa se, em
   10 minutos a 1080p na RTX 3050 do usuário: a janela fica atrás dos ícones e volta depois de reiniciar o Explorer; o
   laço do vídeo não mostra quadro preto nem pausa visível; 30 quadros por segundo estáveis. Se a janela falhar, o projeto
   para e a pessoa decide. Se só o laço falhar, tenta-se o `IMFSourceReader` antes de parar.
1. Motor, os quatro tipos, dez efeitos, galeria, adicionar, catálogo, configurações da fase 1.
2. Listas, transições, regras por app, perfis, atalhos, música, cores.
3. Editor e mouse. Desenho próprio quando chegar a hora.

A cada fase, algo que dá para usar.

### Medido na prova (2026-12-29, RTX 3050, 1080p)
- As features novas compilam e ligam no alvo gnu, sem compilador C nem `dlltool`.
- Janela: criar já como filha do `WorkerW` falha. Criar como `WS_POPUP` e chamar `SetParent` funciona, com
  `CreateSwapChainForHwnd`. Conferido pela miniatura do DWM do `Progman`: 194 de 209 pontos com a cor do efeito, 0 no
  controle sem a janela. Todos os estilos testados aparecem; usar `WS_CHILD` com `WS_EX_NOACTIVATE`, o mais simples.
- Triângulo de tela cheia: ordem horária, senão o D3D11 descarta e a tela fica preta.
- Vídeo com `SetLoop`: engasgo de 217 ms em cada volta. Com **duas cópias, a segunda já carregada**, a troca leva 17 a
  23 ms. Usar as duas cópias; elas também permitem dissolver o fim no começo.
- `OnVideoStreamTick` devolve `S_FALSE` quando não há quadro novo, e o crate trata como `Ok`: olhar o HRESULT cru.
- 10 minutos de vídeo: 75 voltas, trocas de 17 a 23 ms (menos a que caiu durante o reinício do Explorer).
- Explorer reiniciado: a janela morre junto. O `WorkerW` novo só surgiu pedindo com `0x052C`, e o `TaskbarCreated`
  chega depois: tentar a cada 300 ms e não recriar de novo se a janela já está viva no `WorkerW` atual.
- Custo: vídeo 1080p30 com duas cópias, 4% de um núcleo, 123 MB, ~7% de 3D e ~9% de decodificação. Efeito simples a
  45 quadros por segundo, 2% de um núcleo, 70 MB, ~4% de 3D.
- Não conferido: a ordem em relação aos ícones com eles visíveis (o usuário os deixa ocultos) e mais de um monitor.

## Onde entra no código
Módulo novo `src/papel/` (só Windows), com a janela da galeria no padrão de `tarefas/janela.rs` e o motor à parte. Mexe
também em `Cargo.toml`, `main.rs`, `inicio.rs` (`--papel`), dock (botão), bandeja, lançador, `config.rs`,
`settings.rs`, `http.rs`, `README.md` e `CLAUDE.md`. A detecção de tela cheia de `jogo.rs` olha a janela da frente
e um aviso geral do Windows (`SHQueryUserNotificationState`), sem dizer o monitor; o motor precisa de uma por monitor.

**Atenção:** em 2026-12-29 a branch `paginas-fase3` tinha 15 arquivos alterados sem commit, alguns destes mesmos. O
trabalho começa numa branch própria, depois que essas mudanças estiverem salvas.

## Prova
- Testes puros: ler `papel.json` e `catalogo.json`, regras de reprodução, alinhamento, descarte de quadros do GIF,
  download interrompido ou com hash errado, nomes de pasta seguros, contagem de quedas.
- Imagens de teste da galeria com dados falsos; cada efeito pronto compila e desenha um quadro num tempo fixo.
- `scripts/testar.ps1` cobre tudo isso. À mão: reiniciar o Explorer, abrir um jogo, bloquear o PC, tirar um monitor.
- Medir CPU, GPU e memória de cada tipo, tocando e pausado, e anotar aqui.
