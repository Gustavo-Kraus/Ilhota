# PC remoto: de Ilhota para Ilhota

Ver e controlar o PC com Windows pela Ilhota do Linux, para jogar e trabalhar, com o menor atraso possível.
O **anfitrião** (Windows) captura, comprime e envia; o **visitante** (Linux) mostra e manda a entrada.

## Regras
- Um socket UDP só, porta 47810. Pacotes de até 1200 bytes (cabem em qualquer rede, inclusive VPN).
- Anfitrião desligado por padrão. Ligado, não responde a quem não estiver pareado.
- Quadro velho não interessa: o que atrasou é descartado, nunca posto em fila.

## Cifra (`cifra.rs`)
Noise (crate `snow`), X25519 + AES-256-GCM + SHA-256, prólogo `ilhota-remoto-1`.
- **Parear:** `XXpsk0`. O anfitrião mostra um código de 12 caracteres (60 bits), válido por 2 minutos e um uso;
  ele vira o PSK. Os dois guardam a chave pública um do outro. Código errado: silêncio.
- **Conectar:** `IK`. O visitante já conhece a chave do anfitrião; a 1ª mensagem leva a dele, cifrada.
  Chave desconhecida: silêncio. A sessão só vale depois do primeiro pacote cifrado do visitante, então
  repetir uma 1ª mensagem gravada não derruba nem abre nada.
- Cada pacote leva o contador usado como nonce; repetido ou velho demais (janela de 1024) é descartado.

Pacote: `tipo u8 | sessão u32 | contador u64 | cifrado`. Tipos: 1 e 2 = aperto IK; 3, 4 e 5 = parear; 6 = dados.
Nos apertos não há contador: `tipo u8 | sessão u32 | mensagem Noise`. Inteiros em little-endian.

## Dentro dos dados (`mensagens.rs`)
| 1º byte | Conteúdo | Perda |
|---|---|---|
| 1 Vídeo | `quadro u32, parte u16, partes u16, chave u8, captura_us u32, bytes` | pede de novo (4) ou quadro-chave |
| 2 Som | `seq u32, s16le` (48 kHz estéreo, 5 ms = 960 bytes, sem compressão: 1,5 Mbps e nenhum atraso) | silêncio |
| 3 Confiável | `confirmado u32, primeiro u32, (tamanho u16, bytes)*` | reenviado até confirmar, em ordem |
| 4 Faltou | `quadro u32, parte u16*` | a próxima verificação pede outra vez |
| 5 Ping / 6 Pong | `t_us u64` (o pong devolve o mesmo) | tanto faz |

O canal confiável leva **entrada** e **controle**, em ordem: tudo que ainda não foi confirmado vai junto em cada
pacote, então uma tecla perdida chega no pacote seguinte, sem esperar uma volta inteira.
Cada item é `Item` em JSON (controle) ou binário curto (entrada); ver `mensagens.rs`.

## Vídeo no anfitrião
- Captura: DXGI Desktop Duplication (textura fica na GPU). Só captura quando a tela muda.
- NVENC direto na textura: HEVC (H.264 se o visitante não tiver), preset P3, `ULTRA_LOW_LATENCY`, CBR,
  VBV de 1 quadro, sem B-frames, GOP infinito, quadro-chave só quando pedido.
- Cores: BT.709, faixa limitada (é como o compositor do visitante lê NV12). A NVENC converte ARGB em BT.601 se não for avisada:
  converta para NV12 antes, ou marque `colourMatrix` = BT.709 no VUI, e confira o vermelho puro.
- Fluxo aceito: HEVC Main 8 bits 4:2:0, só I e P, sem listas de escala, sem pesos, sem referências longas, sem tiles nem WPP;
  VPS, SPS e PPS junto de cada quadro-chave (`repeatSPSPPS`).
- Teclas e botões chegam com o código do evdev, pela posição física; a repetição já vem do visitante. O mouse vem sem aceleração.
- Cursor: enviado à parte seria melhor; na primeira versão vai desenhado no quadro.

## Vídeo no visitante
- VA-API decodifica para dmabuf; o quadro vai para o compositor sem passar pela CPU (`zwp_linux_dmabuf_v1`).
- `wp_tearing_control` em assíncrono: não espera o V-Sync.
- Mouse relativo e preso (`zwp_relative_pointer`, `zwp_pointer_constraints`), teclas do sistema
  (`zwp_keyboard_shortcuts_inhibit`). Ctrl+Alt+Shift+Q sai; Ctrl+Alt+Shift+S solta o mouse e o teclado.

## Pela internet
1. IPv6 direto, se os dois lados tiverem. 2. UPnP abre a porta no roteador. 3. Endereço de VPN funciona sem nada a mais.
Taxa: 50 Mbps em casa e 20 Mbps fora a 1080p60, ajustada pela perda e pelo atraso medidos.

## Quem faz o quê
- Comum (`src/remoto/{cifra,confiavel,mensagens,video,enlace,servidor,cliente}.rs`): sem dependência de sistema.
  `servidor::Servidor` é a rede inteira do anfitrião (escuta, pareamento, sessão, reenvio); quem captura só chama
  `quadro()` e `som()` e recebe `Evento`.
- Visitante (`src/remoto/visitante*.rs`, Linux): conexão, VA-API, janela, entrada e som.
- Anfitrião (`src/remoto/anfitriao*.rs`, Windows): captura, NVENC, `SendInput` e som (WASAPI loopback). Roda no processo `--anfitriao`,
  que a ilha abre com `remote_host = true`. Ficou de fora: H.264, UPnP, IPv6, controle de jogo e tela girada.
  Teste ao vivo: `cargo test transmissao_ao_vivo -- --ignored --nocapture` (só em 127.0.0.1).
  Só crates em Rust puro: a máquina não tem compilador C nem dlltool; `nvEncodeAPI64.dll` é carregada em tempo de execução.
- Máquinas: anfitrião RTX 3050, 1920x1080 a 180 Hz; visitante Radeon Vega 8 (HEVC e H.264), 1920x1080 a 60 Hz.
  O anfitrião captura na frequência do visitante, pegando sempre o quadro mais novo.
