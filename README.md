# Ilhota

Notch / ilha dinâmica leve para Windows 10 (2004+) e 11, em Rust.

- Música tocando em qualquer app: capa, título, artista, anterior / play-pause / próxima,
  barra de progresso clicável e título rolando na ilha fechada
- Cores da capa: brilho no fundo e cor de destaque
- Sombra suave (janela separada, transparente ao mouse)
- CPU, RAM, bateria e relógio
- Modo `island` (flutuante) ou `notch` (preso ao topo, com curvas), tamanhos, cantos, cores e fonte configuráveis
- Esconde em tela cheia; modo auto-ocultar
- ~11 MB no Gerenciador de Tarefas, 0% de CPU parada (só redesenha quando algo muda)

Se a música do Spotify não aparecer: Spotify → Configurações → Exibição → ligar
"Mostrar sobreposição na área de trabalho ao usar as teclas de mídia".
`ilhota.exe --media-test` mostra o que o Windows está informando.

## Rodar

```
cargo build --release
target\release\ilhota.exe
```

Configuração: `%APPDATA%\Ilhota\config.toml` (ícone na bandeja → *Editar configuração*). Salvou, recarregou.

`ilhota.exe --snapshot <pasta>` salva alguns estados da ilha em PNG (para testar o visual).
