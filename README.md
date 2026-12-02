# Ilhota

Notch / ilha dinâmica leve para Windows 10 (2004+) e 11, em Rust.

- Música tocando em qualquer app (capa, título, artista, anterior / play-pause / próxima)
- CPU, RAM, bateria e relógio
- Modo `island` (flutuante) ou `notch` (preso ao topo), tamanhos, cantos, cores e fonte configuráveis
- Esconde em tela cheia; modo auto-ocultar
- ~6 MB de memória privada, 0% de CPU parada (só redesenha quando algo muda)

## Rodar

```
cargo build --release
target\release\ilhota.exe
```

Configuração: `%APPDATA%\Ilhota\config.toml` (ícone na bandeja → *Editar configuração*). Salvou, recarregou.

`ilhota.exe --snapshot <pasta>` salva alguns estados da ilha em PNG (para testar o visual).
