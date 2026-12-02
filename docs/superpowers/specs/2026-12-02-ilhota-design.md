# Ilhota — design

## Intenção
Um notch / ilha flutuante no topo da tela do Windows 10/11, gratuito, escrito em Rust,
com as funções do NotchPixel (referência de funcionalidade, não de identidade visual) e
integrações extras (Google Calendar). Visual, nome e arte são próprios.

## Metas
- Consumo: ~15 MB de RAM e 0% de CPU em repouso.
- Totalmente personalizável (forma, tamanho, cantos, cores, fontes, módulos, atalhos, regras por app).
- Máximo de integrações, entregues em etapas.

## Não-metas / anti-metas
- Copiar nome, logo, ícones ou arte do NotchPixel.
- Qualquer coisa que redesenhe continuamente sem mudança de estado (anti-meta: CPU em repouso > 0%).
- Injetar código em jogos.

## Abordagens consideradas
1. **Win32 + Direct2D (software) em janela em camadas — escolhida.** `UpdateLayeredWindow`
   com alfa por pixel: pixels transparentes deixam os cliques passarem sozinhos, sem polling.
   Direct2D em modo software evita alocar um dispositivo de GPU (dezenas de MB).
   Redesenha só em mudança de estado ou durante animação (timer ligado apenas enquanto anima).
2. egui/wgpu ou Slint: mais rápido de escrever UI, mas 40–100 MB de RAM e loop de render.
3. WebView2 (Tauri): fácil de estilizar, mas 80+ MB e processos extras.

## Arquitetura
- `windows` crate 0.58 (Win32 + WinRT), toolchain `stable-x86_64-pc-windows-gnu`.
- Thread principal (STA): janela, render, bandeja, hooks de eventos.
- Thread de mídia (MTA): `GlobalSystemMediaTransportControlsSessionManager`, eventos →
  `PostMessage` para a janela; comandos (play/pause/próxima) via canal.
- Config em `%APPDATA%\Ilhota\config.toml`, recarregada ao salvar (FindFirstChangeNotification).
- Recursos do sistema (CPU/RAM/bateria) lidos 1×/s **somente enquanto expandido**.
- Tela cheia: `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` → esconde a ilha.

## Etapas
1. **Base** — janela, notch/ilha, hover para expandir, temas, config, bandeja, tela cheia,
   música (capa + controles), CPU/RAM/bateria, relógio. Depois: pop-ups de volume/brilho,
   regras por app, GPU, janela de configurações, iniciar com o Windows.
2. **Dia a dia** — Wi-Fi/Bluetooth/luz noturna, mudo global + cronômetro de chamada,
   notificações, área de transferência, prateleira de arquivos.
3. **Widgets** — Google Calendar (OAuth do usuário), clima (Open-Meteo), timer de foco,
   letras (LRCLIB), faixa de FPS (ETW), API local para scripts.
4. **Avançado** — arquivos para o celular via QR, controle pelo celular, OBS, chat Twitch/YouTube,
   captura/gravação de tela, barra de tarefas substituta.

## Deixado ao implementador
Layout exato dos cartões, curvas de animação, valores padrão do tema.
