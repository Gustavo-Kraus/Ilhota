# Ilhota: mapa do projeto

**Leia este arquivo antes de explorar o código.** Ache aqui o arquivo certo, procure o símbolo com busca (grep) e leia só o trecho. Não leia arquivos grandes inteiros. Ao criar, apagar ou mudar a função de um arquivo, atualize a linha dele aqui (limite: 200 linhas).

Ilha dinâmica (notch) em Rust para Windows e Linux (KDE/Wayland), com dock, explorador de arquivos, lançador e bandeja. Textos, comentários e commits em português. Redesenha só por evento (sem loop de render).
Windows: `src/win_app.rs` + `src/win_app/`. Linux: `src/linux/`. Módulos comuns servem aos dois (`#[cfg]` em `src/main.rs`).
Só Windows: `audio capture ocr layouts games dock_win corsair explorer fps github spotify frames privacy shelf transfer icon install tray tarefas paginas papel`.
Grandes (mais de 1000 linhas, busque e leia só o trecho): `ui launcher phone settings dock_win explorer/desenho win_app dock_win/painel win_app/avisos`.

## Comandos e regras
- Testar tudo: `powershell -ExecutionPolicy Bypass -File scripts\testar.ps1` (build, testes, `cargo check` Linux se o alvo estiver instalado, imagens). Leia o bloco RESUMO; log completo em `target\testes\ultimo.log`, imagens em `target\testes\imagens`. `-AceitarImagens` aprova imagens novas (olhe-as antes), `-Rapido` pula release e imagens, `-AoVivo` roda também os testes com internet/hardware.
- Testes no Linux de verdade (o testar.ps1 não roda): `cargo test --release` no WSL Ubuntu-24.04, com `CARGO_TARGET_DIR` e `ILHOTA_DIR` próprios.
- Testes manuais usam `ILHOTA_DIR=target/testes/config`. Não toque na área de transferência nem em `%APPDATA%\Ilhota` (dados reais do usuário).
- Instalar: `cargo build --release` e `target\release\ilhota.exe --install` (fecha a que está rodando e reabre).
- Publicar (só se o usuário pedir): subir `version` no `Cargo.toml`, testar (Windows e Linux), commit "Versão x.y.z", `git tag vX.Y.Z`, push. `release.yml` compila, assina e publica.
- Não grave arquivos do projeto com `Get-Content`/`Set-Content` do PowerShell 5.1 (estraga os acentos). Arquivos podem estar em CRLF.
- Dados do app em `%APPDATA%\Ilhota` (Linux: `~/.config/ilhota`; `ILHOTA_DIR` troca a pasta, ver `platform.rs`): `config.toml`, `conexoes.toml`, `notas.json`, `reminders.json`, `lancador.json`, `janelas.json`, `ilhota.log`, `quedas.txt`, listas `*.txt`, `paginas/`, `tarefas/` (`ajustes.json` e `historico/AAAA-MM-DD.jsonl`), `extensoes/` e tokens `*.token` (segredos: não ler nem copiar).

## Receitas
- **Opção nova:** `config.rs` (campo, padrão, correção) + `config.default.toml` + `ITEMS` em `settings.rs`; aplicar em `win_app/ajustes.rs::apply_config` (e `linux/mod.rs` se valer lá); `README.md` se o usuário vê a opção.
- **Aba/tela da ilha:** `Tab`, `Action` e `draw_*` em `ui.rs`; estado em `win_app.rs`; cliques em `win_app/ponteiro.rs`; ligar/desligar em `list_tabs` (`config.rs`) e `settings.rs`; Linux em `linux/mod.rs`; imagem de teste.
- **Campo novo em `ui::Frame`:** preencher nos 4 lugares que o montam: `win_app.rs`, `win_app/retrato.rs`, `linux/mod.rs`, `linux/snapshot.rs` (o `cargo check` Linux pega o esquecido).
- **Imagem de teste:** caso novo em `cases` de `win_app/retrato.rs` (subir o tamanho do array); rodar `testar.ps1`, olhar o PNG e aprovar com `-AceitarImagens` (grava `tests/imagens.sha256`).
- **Comando do lançador:** `Cmd` e `builtin()` em `launcher.rs`; trabalho de sistema em `launcher_sys.rs`; execução em `win_app/lancador.rs`.
- **Módulo novo:** `mod` em `main.rs` e uma linha neste mapa; se for só Windows, `#[cfg(windows)]` e o nome na linha "Só Windows" acima.
- **Timers/mensagens:** `T_*` no arquivo da janela (`win_app.rs`, `dock_win.rs`, `explorer/mod.rs`), tratados no `janela.rs` dela. `WM_APP + N` fica no módulo que manda; N único por janela de destino (a ilha recebe quase todas): antes, `grep -rn "WM_APP + " src`.

## Núcleo e desenho (`src/`)
- `main.rs` lista de módulos, `fn main` do Linux, `log()`, `edit_char` (digitação, emoji)
- `win_app.rs` (entra no `main.rs` por `include!`) struct `App`, timers, mensagens, inclui os `win_app/*`
- `ui.rs` layout e desenho da ilha: `draw`, `Frame`, `Theme`, `Tab`, `Action`, `draw_<aba>`, `draw_strip`
- `settings.rs` painel de configurações: `CATS` (13 abas), `ITEMS`, busca, salvar no config.toml
- `config.rs` struct `Config`, padrões, leitura do config.toml
- `tema.rs` temas e código `ilhota-tema:` | `tour.rs` tour da 1ª execução
- `compose.rs` painel "Novo evento" | `face.rs` rostinho | `confete.rs` confete
- `render.rs` tipos de desenho | `render_d2d.rs` Windows (Direct2D) | `render_skia.rs` Linux (tiny-skia)
- `frames.rs` relógio de quadros no vsync | `icon.rs` ícone desenhado em código
- `platform.rs` camada Windows/Linux (avisos à janela, hora, abrir) | `queda.rs` log de pânico e reabrir
- `http.rs` HTTP (WinHTTP / rustls; `baixar` para arquivo, só Windows) | `update.rs` atualização assinada pelos Releases
- `install.rs` instalação no usuário | `tray.rs` ícone na bandeja

## App Windows (`src/win_app/`)
- `inicio.rs` arranque, ganchos, vigia da config, `main` | `janela.rs` wndproc
- `ponteiro.rs` mouse e cliques | `vivo.rs` animações, abrir/fechar
- `ajustes.rs` configurações na ilha, `apply_config`, atalhos globais
- `avisos.rs` pop-ups (volume, brilho, notificação, pausas, reunião, carregador, OCR e captura, conta-gotas, layouts, perfis)
- `servicos.rs` API, bateria, celular, update, Discord, GitHub, câmera/mic
- `lancador.rs` busca, teclas e ações do lançador, área de transferência, perguntas ao Claude, moeda e tradução
- `agenda.rs` eventos, lembretes, formulário Meet | `foco.rs` pomodoro, timer, cronômetro
- `jogo.rs` tela cheia e modo jogo | `musica.rs` letras, Spotify, letreiro
- `prateleira.rs` prateleira, downloads/cópias | `ssh.rs` aba SSH
- `retrato.rs` `--snapshot`: casos das imagens de teste

## Lançador, atividades e integrações
- `launcher_painel.rs` painel solto ao lado do lançador: mais usados, sugeridos e prévia (`Painel`, `Leitor` em threads, `desenhar`; `lado_livre` decide o lado, `set_lat` em `win_app.rs` abre o espaço)
- `launcher.rs` busca, contas, conversões, comandos | `launcher_sys.rs` apps, índice, abrir, ícones
- `activity.rs` atividades ao vivo de scripts | `api.rs` HTTP local 127.0.0.1:`api_port` (padrão 47821) e cliente do `--notify`
- `extensoes.rs` extensões por pasta (`extensao.toml`) | `claude.rs` avisos do Claude Code
- `ask.rs` "? pergunta" via API do Claude
- `phone.rs` KDE Connect | `discord.rs` call pelo RPC local | `obs.rs` modo live seguro
- `gcal.rs` Google Agenda | `github.rs` Actions | `spotify.rs` curtir e fila
- `home.rs` Home Assistant | `weather.rs` clima | `football.rs` placar | `quotes.rs` cotações
- `lyrics.rs` letras (LRCLIB) | `countdown.rs` contagem regressiva | `notes.rs` notas e lembretes

## Sistema
- `media.rs` tocando agora | `audio.rs` volume, brilho, saídas | `sys.rs` Bluetooth, rede, notificações
- `battery.rs` bateria Bluetooth | `corsair.rs` headset Corsair | `stats.rs` CPU/RAM/bateria
- `netspeed.rs` velocidade da rede | `gputemp.rs` GPU | `cputemp.rs` temperatura do processador (Core Temp ou zona térmica; Linux hwmon) | `fps.rs` FPS via ETW | `ping.rs` ping do jogo
- `games.rs` downloads Steam/Epic | `transfer.rs` downloads e cópias | `shelf.rs` caminhos guardados na prateleira
- `capture.rs` recorte para PNG | `ocr.rs` texto da tela | `layouts.rs` layouts de janelas
- `privacy.rs` câmera/microfone em uso

## Dock (`src/dock.rs`, `src/dock_win.rs`, `src/dock_win/`)
- `dock.rs` parte comum: tamanho dos ícones e desenho | `dock/icones.rs` ícones dos botões da Ilhota (busca, Páginas, papel de parede, tarefas) | `dock_win.rs` janela e estado no Windows
- `apps.rs` fixados, apps abertos, nomes, ícones, lançar | `lista.rs` montagem dos itens, tela cheia, selos
- `desenho.rs` pintura, lupa, animações, mini player | `janela.rs` mensagens das janelas
- `painel.rs` painel acima (segundo plano, calendário, miniaturas, pilhas, pastas de apps, áudio)
- `menus.rs` menus de contexto, bandeja, fechar à força | `arrastar.rs` arrastar e soltar
- `ilha.rs` o que a ilha manda para a dock | `vidro.rs` desfoque atrás

## Explorador (`src/explorer/`, Alt+X)
- `mod.rs` estado e tipos | `janela.rs` janela e wndproc | `desenho.rs` layout e hit test
- `entrada.rs` mouse e teclado | `navegar.rs` abas, navegação e leitura das pastas em thread | `selecao.rs` seleção e rolagem
- `fs.rs` listar pastas, discos, formatação, aparelhos | `busca.rs` busca, filtro, ordem, vigia
- `filtros.rs` filtros da busca: o que `tipo:`, `data:` e `tamanho:` aceitam, painel e etiquetas
- O que toca disco ou rede na thread da janela passa por `em_fundo` (`navegar.rs`): servidor desligado não pode travar a ilha
- `shell.rs` shell do Windows (menu, abrir, miniaturas) | `comandos.rs` verbos, renomear, marcadores
- `editar.rs` excluir, colar, desfazer | `pares.rs` origem↔destino para o desfazer
- `arquivos.rs` compactar/extrair: `Formato` (formato novo entra aqui e o menu acompanha), nomes seguros, limpeza | `arquivos/zip.rs` zip em paralelo | `arquivos_linux.rs` o mesmo no Linux, pelos programas do sistema
- `batch.rs` lote, converter, marcadores coloridos, pastas recentes/fixadas | `dnd.rs` arrastar e soltar
- Depois de `navigate`/`refresh` a lista pode ainda não ter chegado (pasta lenta): selecionar algo nela é por `quando_listar`. Trocou `all`? `marcas` antes, `reordena` + `remarca` depois (índice de `view` não sobrevive)
- `grade.rs` grade por data | `previa.rs` painel de prévia | `icones.rs` ícones em segundo plano
- `mapa.rs` modo mapa (blocos do tamanho do que ocupam; `no_mapa` diz se está à mostra, `grid()` falso não quer dizer lista)
- `sizes.rs` tamanho das pastas | `seletor.rs` modo de escolha no lugar de Abrir/Salvar de outros programas e do "Mostrar na pasta" (opção `own_file_dialog`) | `seletor_linux.rs` versão vazia dele

## Conexões SSH/RDP (`src/conexoes/`)
- `mod.rs` módulos | `modelo.rs` validação e `conexoes.toml` | `cofre.rs` senhas no Credential Manager
- `conectar.rs` monta o `ssh` (terminal) ou o `mstsc` (RDP) e abre | `askpass.rs` entrega a senha ao ssh
- `janela.rs` janela Win32 | `desenho.rs` desenho puro (lista e formulário)

## Gerenciador de tarefas (`src/tarefas/`, botão da dock)
- Visual do app Argus, **sem copiar código, ícones nem textos dele** (é AGPL). Só Windows; uma página por arquivo.
- `mod.rs` módulos | `coleta.rs` processos, totais e uso por núcleo numa thread (intervalo ajustável), encerrar processos
- `coleta/dispositivos.rs` discos, rede, GPU, bateria e ficha do PC (PDH, DXGI, IOCTL, SMBIOS) | `coleta/processo.rs` detalhes de um processo e suspender, prioridade, eficiência
- `base.rs` paleta `cor`, `Ui` (renderer + áreas clicáveis + hover), `Id`, `Rolagem` e componentes (`tabela`, `grafico`, `segmentado`, `botao_icone`, `botao`, `pilula`, `alterna`, `celula_calor`, `estatistica`, `cartao`), números em pt-BR
- `pagina.rs` trait `Pagina`, `Efeito` (menu, pergunta, ação no sistema, trocar de aba, `Ajustar`), `Dados` compartilhados e `AVISAR`/`WM_PAGINA` (thread de página avisa a janela)
- `janela.rs` janela com barra de título própria, busca (Ctrl+F), abas, barra de estado, execução dos `Efeito`s, grava o histórico, dados falsos e imagens 80–89
- `ajustes.rs` opções salvas (`tarefas/ajustes.json`); mudar só por `ajustes::mudar` | `gravacao.rs` histórico em disco (um ponto a cada 5 s, um arquivo por dia, retenção)
- `monitor.rs` monitor na área de trabalho (janela em camadas na thread da interface, thread de amostra própria; `restaurar` é chamado no arranque da ilha)
- `comum.rs` `Vigia` (thread de coleta de uma página), rodapé, filtro e erros do Windows; entra por `#[path]` em `paginas/servicos.rs`
- `sis_servicos.rs` (por `#[path]` em `paginas/servicos.rs`), `sis_inicializacao.rs` e `sis_conexoes.rs` (idem nas páginas deles): chamadas ao Windows
- `paginas/mod.rs` lista e ordem das abas | `paginas/`: `processos desempenho servicos inicializacao conexoes historico componentes ajustes sobre`
- **Fazer uma página:** edite o arquivo dela; dados de teste em `Pagina::dados_falsos` (o `--snapshot` não chama `amostra`, e `Default` não pode ler o sistema).

## Páginas (`src/paginas/`, botão da dock)
- `mod.rs` módulos | `cores.rs` paleta `Pal` tirada do tema da ilha (cores e fonte; `no_quadro` adapta as cores dos desenhos ao fundo, `papel` é a do PNG exportado; `mudar_tema` da janela troca ao vivo) | `modelo.rs` página, editor (cursor, seleção, desfazer) e `limites` de emoji/acento
- `quadro.rs` modelo puro do desenho: `Forma`, `Camera`, `Quadro` (hit-test, laço, mover, redimensionar, girar (`angulo`, `girar_sel`, `caixa_girada`), setas presas, desfazer, grupos, duplicar, alinhar, `para_texto`/`de_texto`), `contorno`, `rabisco`
- `campo.rs` campo de texto puro (`Campo`: uma `String`, cursor, seleção, desfazer)
- `quadro_desenho.rs` desenho puro da página de desenho (barra, painel, `desenhar`, `alcas`, texto nas formas: `Edicao`, `lugar_texto` (com `ao_local`/`na_tela` por causa do giro), `medir_texto`, imagem 91; o giro usa `Renderer::push_rotacao`/`pop_rotacao`) | `quadro_gesto.rs` mouse e teclado do desenho (puro)
- imagens: `Figura::Imagem` e `nome_de_imagem_ok` em `quadro.rs`, `exportar` em `quadro_desenho.rs`, cópias em `<id>.imagens/`, diálogos Abrir/Salvar em `janela.rs`
- `blocos.rs` tipos de bloco, menu e prefixos markdown | `blocos_ui.rs` visíveis, recuo, barra aninhada (puro) | `menu_blocos.rs` "+", alça, menu de blocos e de ações, arrastar
- `armazem.rs` um `<id>.json` por página e `indice.json` em `<config>/paginas/`
- `desenho.rs` desenho puro (barra lateral com ícone do tipo e página de texto), clique→posição, linhas visuais, rolagem, imagem de teste
- `janela.rs` janela Win32: `Doc` (páginas, gravação), `Aberta` (texto ou desenho, que usa `Gesto`), aninhar páginas (`mover_pagina`, `adicionar_subpagina`, `mudar_links`: o `pai` vale, o bloco `Página` acompanha), menu do tipo, teclado, mouse, caret, edição de texto nas formas (`editar`/`terminar_edicao`: um passo de desfazer); `ilhota --paginas` abre só ela (testes, sem o mutex)

## Papel de parede (`src/papel/`)
- `guarda.rs` lado da ilha: `Estado` em memória (`mudar`, `estado`, `situacao`), abre, vigia e fecha o `--papel` (`tentar_de_novo` reabre um motor novo); duas quedas em 1 min desligam; `iniciar` limpa downloads e cópias pela metade; `no_job`/`matar` cuidam dos filhos
- Entradas: botão da dock (`dock_papeis`), bandeja e lançador (`win_app/lancador.rs`: `proximo_papel`); `WM_DOCK` 12 abre a galeria
- `mod.rs` módulos | `modelo.rs` tipos (`Papel`, `Estado`, `Ajuste`, `Regras`), ler e gravar `papel.json`/`estado.json`, `encaixe` (puro)
- `catalogo.rs` lista assinada de papéis para baixar (`ler`, `carregar` com última cópia boa em `catalogo.copia`, `instalar`, `limpar_sobras`; `CHAVE_CATALOGO_HEX` vazia até o repositório existir)
- `steam.rs` vídeos do Wallpaper Engine já baixados (`da_steam`, `papel_de`), só leitura
- `regras.rs` `decidir` (puro) e `observar`: janelas, som de outros apps e bateria, por monitor
- `camada.rs` `WorkerW` atrás dos ícones, lista de monitores, encaixar e mover as janelas
- `motor.rs` processo `--papel`, `--papel-previa`, `--papel-foto`, `--papel-compila`: thread de janelas e thread de desenho, `Fonte`/`Quadro`, abertura fora da thread do desenho (`Abrindo`), passo final, `motor.json`, `WM_RELER` e `WM_PAPEL`
- `efeito.rs` compilar HLSL e os prontos (`embutidos`, `papel(id)`) | `efeitos/`: `comum.hlsl` (colado antes), `final.hlsl` (encaixe e cores), um `.hlsl` por efeito
- `imagem.rs` imagem e GIF pelo WIC (`compor`, descarte, EXIF) e `Pintor` (mídia → alvo, `efeitos/midia.hlsl`: dissolver e `movimento`)
- `acervo.rs` instalados (embutidos + `papeis/<id>/`), adicionar (copia), trazer (só o `papel.json`, vídeo da Steam), remover (Lixeira), busca; miniaturas em `papeis/_previas/`
- `janela.rs` galeria (`ilhota --papeis`, testes): thread própria, teclado, arrastar arquivos, prévia `--papel-previa` numa janela filha, miniaturas por `--papel-foto`; lista do Wallpaper Engine e aba Catálogo (carregar, baixar, cancelar) em threads
- `desenho.rs` desenho puro da galeria, a lista de controles (`linhas_do_papel`, `linhas_gerais`, `mexer`) e as imagens 95–98
- `video.rs` vídeo em laço com duas cópias do `IMFMediaEngine` (troca, dissolução, volume, velocidade)

## PC remoto (`src/remoto/`, desenho em `docs/remoto.md`)
- Comum: `cifra confiavel mensagens video enlace servidor cliente` | só Linux: `visitante vaapi`
- `anfitriao.rs` processo `--anfitriao` (só Windows): sessão, vídeo no ritmo do visitante, `remoto.json` (pareados), chave no cofre do Windows
- `anfitriao/`: `ilha.rs` lado da ilha (`aplicar` pela opção `remote_host`, avisos por `WM_REMOTO`, menu de aparelhos) | `captura.rs` tela + cursor → NV12 | `nvenc.rs` HEVC na NVIDIA | `som.rs` WASAPI | `entrada.rs` evdev → `SendInput`

## Linux (`src/linux/`)
- `mod.rs` app (layer-shell) | `mpris.rs` música | `stats.rs` CPU/memória/bateria
- `install.rs` instalação em ~/.local | `snapshot.rs` `--snapshot`

## Fora de `src/`
- `Cargo.toml` dependências | `.cargo/config.toml` ajuste do alvo `x86_64-pc-windows-gnu`
- `build.rs` ícone, versão e manifesto do exe
- `config.default.toml` config padrão comentada | `README.md` documentação do usuário
- `scripts/testar.ps1` bateria de testes | `tests/imagens.sha256` hashes das imagens aprovadas
- `.github/workflows/release.yml` release na tag
- `packaging/` ícone, chave pública, `LEIA-ME-assinatura.md`, pacote Arch (`arch/`)
- `docs/imagens/` prints do README | `docs/superpowers/` specs e planos antigos (não precisa ler)
