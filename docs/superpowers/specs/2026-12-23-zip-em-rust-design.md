# Zip em Rust no Explorador

**Pedido:** compactar e extrair com performance máxima, em Rust. Só zip agora, pronto para outros formatos depois.
Aprovado em 2026-12-23.

## Hoje
O menu do Explorador ("Compactar em .zip" / "Extrair aqui") chama o `tar.exe` do Windows, que usa um núcleo.
Se a extração falha no meio, sobram arquivos.

## Caminhos considerados
1. **Zip próprio em paralelo (escolhido).**
2. Zip e 7z: arquivos menores, mas compacta bem mais devagar e traz mais uma dependência. Fica para depois.

## Desenho
- `src/explorer/arquivos.rs`: `enum Formato` (extensão, `TODOS`), `compactar` e `extrair`. Cuida do que vale para
  qualquer formato: nome livre, pasta de destino, apagar o que sobrou se falhar, caminho seguro dentro da pasta.
- `src/explorer/arquivos/zip.rs`: só o formato zip. **Formato novo** = variante no enum + arquivo irmão; o `match`
  sem `_` faz o compilador apontar o que falta, e o menu sai de `TODOS`.
- **Compactar:** threads da std pegam pedaços de 1 MiB (arquivo pequeno = um pedaço), comprimem com zlib-rs e um só
  gravador escreve em ordem. Janela limitada de pedaços, para a memória não crescer. Pedaços de um arquivo grande são
  deflate com `Sync`, que se emendam num fluxo só; os CRCs se somam com `combine`. O contêiner é escrito à mão, porque
  a crate `zip` não aceita dados já comprimidos por fora. Zip64 quando precisa.
- **Já comprimidos** (jpg, mp4, zip...) entram sem compressão.
- **Extrair:** crate `zip` para ler; cada thread abre o zip e pega uma entrada. A ordem alterna as pastas, porque o NTFS
  cria um arquivo por vez em cada pasta.
- Crate `zip` fixada na 9.0.5: as seguintes puxam o `windows-sys`, que exige o `dlltool`.
- **Segurança:** `..` é recusado; `:` e outros proibidos viram `_`; links dentro do zip nunca são criados como link;
  destino sempre pasta nova; `create_new` em cada arquivo; CRC conferido.
- Datas: hora local do DOS e o campo UTC (0x5455), como o tar faz.
- Links de pasta (junções) achados dentro do que se compacta ficam de fora e vão para o log; o escolhido direto entra.
- Threads com prioridade abaixo do normal, para a ilha não engasgar.

## Fora
Senha, rar, 7z, porcentagem na tela, propagar a marca "veio da internet" (o tar.exe também não propaga).

## Prova
Testes: ida e volta, `tar.exe` lê o nosso e nós lemos o dele, zip malicioso, zip corrompido sem sobras.
Medição contra o `tar.exe` (teste `#[ignore]`): muitos arquivos pequenos e um arquivo grande.

## Medido (12 threads, contra o tar.exe, mesmo nível 6 e tamanho igual)
- Compactar: ~11x mais rápido, com 3000 arquivos pequenos ou um de 64 MiB.
- Extrair um arquivo de 64 MiB: ~3x. Extrair 3000 pequenos: ~2,5x com o exe no scratchpad, mas **mais lento que o tar**
  (~2,7 s contra 1,4 a 1,9 s) com o exe na pasta do projeto ou em `AppData\Local\Programs`. O mesmo binário muda só pelo
  lugar: o Defender (MsMpEng) passa a gastar ~9 núcleos inspecionando cada arquivo, com 1 ou 12 threads.
