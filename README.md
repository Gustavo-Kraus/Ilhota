# Ilhota

Notch / ilha dinâmica leve para Windows 10 (2004+) e 11, em Rust.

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
- CPU, RAM, bateria e relógio
- Modo `island` (flutuante) ou `notch` (preso ao topo, com curvas), tamanhos, cantos, cores e fonte configuráveis
- Esconde em tela cheia; modo auto-ocultar
- ~11 MB no Gerenciador de Tarefas, 0% de CPU parada (só redesenha quando algo muda)

Se a música do Spotify não aparecer: Spotify → Configurações → Exibição → ligar
"Mostrar sobreposição na área de trabalho ao usar as teclas de mídia".
`ilhota.exe --media-test` mostra o que o Windows está informando;
`ilhota.exe --volume [id-do-app]` mostra o volume atual e se o brilho é controlável;
`ilhota.exe --sys-test` mostra Bluetooth, rede e notificações.

Notificações: se a aba ficar vazia, confira se as notificações estão ligadas em
Configurações → Sistema → Notificações.

## Rodar

```
cargo build --release
target\release\ilhota.exe
```

Configuração: `%APPDATA%\Ilhota\config.toml` (ícone na bandeja → *Editar configuração*). Salvou, recarregou.

`ilhota.exe --snapshot <pasta>` salva alguns estados da ilha em PNG (para testar o visual).
