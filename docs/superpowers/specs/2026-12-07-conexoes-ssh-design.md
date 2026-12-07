# Conexões SSH na Ilhota (gerenciador tipo Remmina)

Data: 2026-12-07 · Status: rascunho para aprovação

## Por que

Hoje, para entrar num servidor, o usuário abre um terminal e digita
`ssh usuario@ip` de novo toda vez, e depois digita a senha. O Windows não
guarda nada disso. Ele quer cadastrar cada cliente uma vez ("Cliente tal, IP
tal, senha tal") e conectar com dois cliques, sem digitar mais nada.

Sucesso = depois de cadastrar, conectar num cliente leva dois cliques (ou
digitar o nome no lançador + Enter) e cai direto no shell do servidor.

## Objetivos

- Cadastrar, editar e apagar conexões SSH: nome, endereço, porta, usuário,
  senha ou chave.
- Conectar com dois cliques na lista: abre uma aba do Windows Terminal já
  logada, sem pedir senha.
- Senha guardada com segurança (Cofre de Credenciais do Windows), nunca em
  arquivo de texto, log, linha de comando ou variável de ambiente.
- Estrutura pronta para outros tipos de conexão (RDP é o próximo).

## Fora do escopo (agora)

- RDP, VNC, SFTP/transferência de arquivo, túneis/port forwarding.
- Terminal desenhado pela própria Ilhota (abordagem B, descartada).
- Importar/exportar `~/.ssh/config`, sincronizar entre PCs.
- Linux: o código fica separado por plataforma e o `cargo check` de Linux
  continua passando, mas a função só existe no Windows por enquanto.

## Anti-objetivos (seria fracasso mesmo funcionando)

- Senha aparecendo em qualquer lugar legível: arquivo de config, log da
  Ilhota, `ps`/Gerenciador de Tarefas (argumentos), variáveis de ambiente,
  histórico do terminal.
- Aceitar sozinho uma chave de servidor desconhecida ou trocada (abriria a
  porta para alguém se passar pelo servidor).
- Testes mexendo no Cofre de Credenciais real ou nas conexões do usuário.

## Abordagens consideradas

| | Como | Prós | Contras |
|---|---|---|---|
| **A (escolhida)** | Janela da Ilhota gerencia as conexões; conectar abre o Windows Terminal rodando o `ssh.exe` do Windows; a Ilhota responde a senha pelo `SSH_ASKPASS`. | Terminal perfeito (copiar/colar, cores, vim, abas); sem bibliotecas novas; dias de trabalho; RDP segue o mesmo modelo (`mstsc`). | O terminal é uma janela separada. |
| B | SSH e emulador de terminal dentro da Ilhota (russh + alacritty_terminal). | Tudo num lugar, com o visual da Ilhota. | Semanas; bibliotecas novas para baixar; todo detalhe de terminal vira nosso. |
| C | Só gravar no `~/.ssh/config`, sem senha. | Mínimo. | Não guarda senha, que é o que ele quer. |

O usuário escolheu **A**.

Verificado no PC dele (2026-12-07): `ssh.exe` é OpenSSH_for_Windows 9.5p2,
Windows Terminal (`wt.exe`) instalado, e o `ssh.exe` chama o programa de
`SSH_ASKPASS` quando `SSH_ASKPASS_REQUIRE=force` (testado contra github.com:
o askpass recebeu `Please type 'yes', 'no' or the fingerprint:`).

## Design

### Dados

- `conexoes.toml` na pasta de config da Ilhota (`crate::config::dir()`), sem
  segredo nenhum. Por conexão: `id` (gerado, estável), `tipo = "ssh"`,
  `nome`, `grupo` (opcional, texto livre — ex.: nome do cliente), `host`,
  `porta` (padrão 22), `usuario`, `auth = "senha" | "chave" | "nenhuma"`,
  `chave` (caminho do arquivo, se `auth = "chave"`), `obs` (opcional),
  `ultimo_uso` (para ordenar). *Decisão minha:* TOML como o resto da config.
- Segredo (senha, ou a frase da chave) no Cofre de Credenciais do Windows,
  tipo `CRED_TYPE_GENERIC`, alvo `Ilhota/ssh/<id>`, persistência
  `CRED_PERSIST_LOCAL_MACHINE`. Apagar a conexão apaga a credencial.
  Precisa da feature `Win32_Security_Credentials` do crate `windows` (já
  usado; nada novo para baixar).

### Conectar

1. A Ilhota (processo da janela, que já está rodando) monta a linha do
   `ssh` e abre uma aba:
   `wt.exe new-tab --title "<nome>" --suppressApplicationTitle cmd.exe /d /c "set SSH_ASKPASS=<ilhota.exe>&& set SSH_ASKPASS_REQUIRE=force&& set DISPLAY=ilhota&& set ILHOTA_SSH_ID=<id>&& set ILHOTA_SSH_TOKEN=<token>&& ssh.exe -p <porta> [-i <chave>] <usuario>@<host>"`.
   Sem Windows Terminal: o mesmo `cmd.exe /d /c ...` com `CREATE_NEW_CONSOLE`.
   Atualiza `ultimo_uso`.
   - *Por que `cmd.exe` e não o `ilhota.exe` na aba:* o `ilhota.exe`
     publicado é de subsistema janela (`src/main.rs:1`) e não ganha console
     dentro da aba; o `cmd.exe` é de console. *Por que as variáveis dentro do
     `cmd` e não herdadas:* se o Windows Terminal já está aberto, a aba nova é
     criada pelo processo dele e não herda o ambiente da Ilhota. Assim fica
     um executável só, sem mudar atualizador, assinatura nem instalação.
   - Nada secreto passa por aí: só id, token, host, usuário, porta e caminho
     da chave. A senha só sai pelo askpass.
   - **Segurança da linha de comando:** host, usuário e caminho da chave são
     validados ao salvar e de novo ao conectar (host: letras, números, `.`,
     `-`, `:` e `[]` de IPv6; usuário: letras, números, `.`, `_`, `-`;
     chave: caminho de arquivo existente sem `"`, `&`, `|`, `<`, `>`, `^`,
     `%`). Qualquer outro caractere é recusado no formulário, para ninguém
     injetar comando no `cmd`.
2. (removido: não há processo intermediário; o `ssh.exe` roda direto no
   console da aba.)
3. O `ssh.exe` chama `ilhota.exe "<pergunta>"` (o askpass funciona com o
   exe de janela: o `ssh` lê a resposta por um pipe herdado; confirmar isso
   no primeiro passo da implementação). A Ilhota reconhece o modo
   askpass pelo `ILHOTA_SSH_ID` no ambiente + 1 argumento, e responde
   conforme a pergunta:
   - **senha** (`...password:`) ou **frase da chave** (`Enter passphrase`):
     escreve o segredo do cofre na saída padrão. Só na **primeira** vez da
     sessão (contador num arquivo temporário com o token); na segunda vez é
     senha errada: sai com erro para o `ssh` desistir, em vez de repetir a
     senha errada três vezes.
   - **chave do servidor desconhecida** (`yes/no/fingerprint`): mostra uma
     caixa da Ilhota com o servidor e a impressão digital, "Confiar e
     conectar?". Sim → `yes`; Não → `no`. Nunca responde `yes` sozinha.
     (Chave trocada o próprio `ssh` recusa sem perguntar; a mensagem dele
     aparece no terminal.)
   - **qualquer outra** (código 2FA etc.): caixa de texto da Ilhota com a
     pergunta; o que o usuário digitar vai para o `ssh`.
4. Sem senha salva (`auth = "nenhuma"`, ou chave sem frase): o askpass só
   entra para as perguntas que aparecerem.

### Janela "Conexões"

Janela própria, no visual do explorador (mesmo renderizador e tema).

```
┌ Conexões ───────────────────────────────── [+ Nova] ┐
│ 🔍 buscar                                            │
│ Cliente Fafa                                         │
│   ▸ servidor web     fafa@14.141.0.10      há 2 h    │
│   ▸ banco            root@14.141.0.11:2222 ontem     │
│ Sem grupo                                            │
│   ▸ raspberry        pi@192.168.0.50       há 5 dias │
└──────────────────────────────────────────────────────┘
```

- Dois cliques ou Enter: conecta. Clique direito: Conectar, Editar,
  Duplicar, Copiar comando ssh (sem senha), Apagar (com confirmação).
- "+ Nova" / Editar: formulário com os campos acima; o campo de senha
  mostra `••••` quando já existe senha salva e só troca se o usuário digitar.
- Agrupado por `grupo`, ordem alfabética; dentro do grupo, mais usado
  recente primeiro. *Decisão minha.*
- Abre por: menu da bandeja ("Conexões"), lançador (abaixo) e um atalho no
  menu da dock/Ilhota se couber. *Decisão minha.*

### Lançador

Cada conexão vira um resultado (`Kind::Connection`) buscável por nome, grupo
e host: digitar "fafa" mostra "servidor web · fafa@14.141.0.10", Enter
conecta. "conexões" abre a janela.

### Logs

Log só registra "ssh: conectando em <nome>" e erros; nunca senha, nunca o
texto que o askpass respondeu.

## Testes

- Unidade: ler/gravar `conexoes.toml` (ida e volta), montar a linha de
  comando do `ssh` (porta, chave, usuário com caracteres especiais),
  classificar a pergunta do askpass (senha / frase / host desconhecido /
  outra), contador de tentativas, busca do lançador.
- Cofre: atrás de um trait; os testes usam um cofre em memória. Um teste
  `#[ignore]` grava e apaga uma credencial `Ilhota/ssh/teste-...` no cofre
  real, só rodado à mão.
- Imagem de teste da janela Conexões com dados falsos (como as outras
  janelas no `testar.ps1`), sem ler o `conexoes.toml` do usuário.
- Ponta a ponta com servidor real: à mão, pelo usuário (não há servidor SSH
  de teste aqui).

## Deixado para quem construir

Layout exato da janela e do formulário seguindo o explorador; nomes de
módulos; onde exatamente entra no menu da bandeja; mensagens de erro (sem
`wt`, sem `ssh.exe`, conexão inexistente).
