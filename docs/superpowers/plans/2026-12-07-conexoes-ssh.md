# Conexões SSH Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Gerenciador de conexões SSH na Ilhota: salvar clientes (nome, grupo, host, porta, usuário, senha/chave) e conectar com dois cliques numa aba do Windows Terminal, com a senha respondida pela Ilhota via `SSH_ASKPASS`.

**Architecture:** Módulo novo `src/conexoes/`. Dados em `conexoes.toml` (sem segredos); segredos no Cofre de Credenciais do Windows atrás de um trait. Conectar = `wt.exe new-tab ... cmd.exe /d /c "set ...&& ssh.exe ..."`; o `ssh.exe` chama `ilhota.exe "<pergunta>"` como askpass. Janela própria no estilo do explorador, mais itens no lançador e no menu da bandeja.

**Tech Stack:** Rust, crate `windows` 0.58 (adicionar feature `Win32_Security_Credentials`), `toml`/`serde` (já usados), renderizador D2D da Ilhota.

**Spec:** `docs/superpowers/specs/2026-12-07-conexoes-ssh-design.md`

## Global Constraints

- Nada de crate novo (sem downloads); só a feature `Win32_Security_Credentials` do `windows` já presente.
- Senha/frase nunca em: `conexoes.toml`, log (`crate::log`), argumentos de processo, variáveis de ambiente, linha do `cmd`. Só sai pela saída padrão do askpass.
- Alvo da credencial: `Ilhota/ssh/<id>`, `CRED_TYPE_GENERIC`, `CRED_PERSIST_LOCAL_MACHINE`.
- Variáveis na aba: `SSH_ASKPASS=<ilhota.exe>`, `SSH_ASKPASS_REQUIRE=force`, `DISPLAY=ilhota`, `ILHOTA_SSH_ID=<id>`, `ILHOTA_SSH_TOKEN=<token>`.
- Nunca responder `yes` à chave de servidor sem o usuário clicar "Confiar".
- Validação: host `[A-Za-z0-9.\-:\[\]]+`; usuário `[A-Za-z0-9._\-]+`; caminho da chave existente e sem `"`, `&`, `|`, `<`, `>`, `^`, `%`. Porta 1–65535.
- Só Windows tem a função; tudo de Win32 sob `#[cfg(windows)]`; `cargo check` de Linux (no `testar.ps1`) continua passando.
- Testes não tocam o cofre real nem o `conexoes.toml` do usuário (usar `MemCofre` e caminhos temporários; snapshots com dados falsos).
- Textos da interface em português, como o resto da Ilhota.
- Commits terminam com `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. Senha com `%`, `"`, `&`, `!`, espaço, `ç`/emoji → o askpass escreve exatamente esses bytes + `\n` (teste em Task 4).
2. `conexoes.toml` ausente → lista vazia; corrompido → lista vazia, arquivo renomeado para `conexoes.toml.bak-<unix>` e nunca sobrescrito em silêncio (teste em Task 1).
3. Nome com aspas/acentos (`Cliente "Fafa" Ltda`) no título da aba → aspas tiradas do título, acentos mantidos, nada quebra a linha do `wt` (teste em Task 3).
4. Host IPv6 `[fe80::1]` ou digitado como `1.2.3.4:2222` → IPv6 aceito; `ip:porta` separado em host e porta no formulário (teste em Task 1).
5. Renomear/editar conexão mantém a senha (id estável); apagar remove a credencial (teste em Task 2).

---

### Task 1: Modelo, validação e arquivo `conexoes.toml`

**Files:**
- Create: `src/conexoes/mod.rs` (declara os submódulos; `pub use modelo::*;`)
- Create: `src/conexoes/modelo.rs`
- Modify: `src/main.rs` (`mod conexoes;`)

**Interfaces:**
- Produces:
  - `#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)] pub struct Conexao { pub id: String, pub tipo: String /* "ssh" */, pub nome: String, #[serde(default)] pub grupo: String, pub host: String, #[serde(default = "porta_padrao")] pub porta: u16, pub usuario: String, #[serde(default)] pub auth: Auth, #[serde(default)] pub chave: String, #[serde(default)] pub obs: String, #[serde(default)] pub ultimo_uso: i64 }`
  - `#[derive(Clone, Copy, Debug, PartialEq, Default, Serialize, Deserialize)] #[serde(rename_all = "lowercase")] pub enum Auth { #[default] Senha, Chave, Nenhuma }`
  - `pub fn novo_id() -> String` (16 hex, de tempo + contador; único na lista)
  - `pub fn arquivo() -> PathBuf` = `crate::config::dir().join("conexoes.toml")`
  - `pub fn carregar_de(path: &Path) -> Vec<Conexao>`; `pub fn salvar_em(path: &Path, v: &[Conexao]) -> Result<(), String>` (TOML com `[[conexao]]`, gravação atômica: escreve `.tmp` e renomeia); `pub fn carregar() / salvar(v)` usam `arquivo()`.
  - `pub fn validar(c: &Conexao) -> Result<(), String>` (mensagem em português para o formulário)
  - `pub fn separar_host_porta(s: &str) -> (String, Option<u16>)`
  - `pub fn ordenar(v: &mut [Conexao])` — grupo (alfabético, vazio por último como "Sem grupo"), dentro do grupo `ultimo_uso` desc, depois nome.

- [ ] **Step 1: Testes que falham** em `modelo.rs`:
  - `ida_e_volta_toml`: 2 conexões → `salvar_em(tmp)` → `carregar_de(tmp)` igual.
  - `arquivo_ausente_da_vazio`: caminho inexistente → `vec![]`.
  - `arquivo_corrompido_vira_bak`: grava `"isso [não é toml"` → `carregar_de` devolve `vec![]`, o original não existe mais e existe um `conexoes.toml.bak-*` com o mesmo conteúdo.
  - `validacao`: aceita host `14.141.0.10`, `srv.exemplo.com`, `[fe80::1]`; recusa `a b`, `x&calc`, `"x"`; usuário `fafa`, `deploy.bot` ok, `a;b` e `` recusados; porta 0 recusada; `auth=Chave` com caminho contendo `%` recusado.
  - `separa_host_porta`: `"1.2.3.4:2222"` → `("1.2.3.4", Some(2222))`; `"[fe80::1]:22"` → `("[fe80::1]", Some(22))`; `"fe80::1"` → `("fe80::1", None)`; `"host"` → `("host", None)`.
  - `ordem`: grupos `"B"`, `""`, `"A"` → `A`, `B`, sem grupo; dentro, maior `ultimo_uso` primeiro.
- [ ] **Step 2:** `cargo test -q --release conexoes::modelo` → FAIL (não compila).
- [ ] **Step 3:** Implementar as funções acima.
- [ ] **Step 4:** `cargo test -q --release conexoes::modelo` → todos passam.
- [ ] **Step 5: Commit** "Conexões: modelo e conexoes.toml".

### Task 2: Cofre de senhas

**Files:**
- Create: `src/conexoes/cofre.rs`
- Modify: `Cargo.toml` (feature `"Win32_Security_Credentials"` na lista do `windows`)

**Interfaces:**
- Consumes: `Conexao`, `carregar/salvar` (Task 1).
- Produces:
  - `pub trait Cofre { fn ler(&self, id: &str) -> Option<String>; fn gravar(&self, id: &str, segredo: &str) -> Result<(), String>; fn apagar(&self, id: &str); }`
  - `pub fn alvo(id: &str) -> String` = `format!("Ilhota/ssh/{id}")`
  - `#[cfg(windows)] pub struct WinCofre;` (`CredReadW`/`CredWriteW`/`CredDeleteW`, `CredFree`; segredo em UTF-16 no `CredentialBlob`)
  - `pub struct MemCofre(RefCell<HashMap<String, String>>)` com `Default` (só para testes e snapshot)
  - `pub fn apagar_conexao(lista: &mut Vec<Conexao>, id: &str, cofre: &dyn Cofre)` (remove da lista e do cofre)

- [ ] **Step 1: Testes que falham:**
  - `mem_cofre_basico`: gravar/ler/apagar.
  - `apagar_remove_credencial`: lista com `a`,`b` + segredos → `apagar_conexao(.., "a", ..)` → lista só `b`, `ler("a") == None`, `ler("b")` intacto.
  - `editar_mantem_senha`: muda `nome`/`host` de `a` mantendo `id` → `ler("a")` igual.
  - `#[ignore] cofre_real_ida_e_volta`: `WinCofre` grava `Ilhota/ssh/teste-<pid>` com `"p@%!&\"ç🙂"`, lê igual, apaga, `ler == None`.
- [ ] **Step 2:** rodar → FAIL.
- [ ] **Step 3:** implementar.
- [ ] **Step 4:** `cargo test -q --release conexoes::cofre` passa; rodar o `#[ignore]` uma vez à mão (`-- --ignored cofre_real`) → passa.
- [ ] **Step 5: Commit** "Conexões: cofre de senhas".

### Task 3: Montar o comando e abrir a aba

**Files:**
- Create: `src/conexoes/conectar.rs`

**Interfaces:**
- Consumes: `Conexao`, `validar`, `salvar` (Task 1).
- Produces:
  - `pub fn ssh_args(c: &Conexao) -> Vec<String>` → `["-p", "<porta>", ("-i", "<chave>")?, "<usuario>@<host>"]`
  - `pub fn linha_cmd(c: &Conexao, exe: &Path, token: &str) -> String` → o texto depois de `cmd.exe /d /c`, exatamente: `set SSH_ASKPASS=<exe>&& set SSH_ASKPASS_REQUIRE=force&& set DISPLAY=ilhota&& set ILHOTA_SSH_ID=<id>&& set ILHOTA_SSH_TOKEN=<token>&& ssh.exe <ssh_args unidos por espaço, cada um entre aspas se tiver espaço>`
  - `pub fn titulo(c: &Conexao) -> String` (nome sem `"`, com acentos; vazio → `usuario@host`)
  - `pub enum Abrir { Terminal { args: Vec<String> }, Console { linha: String } }` e `pub fn plano(c: &Conexao, exe: &Path, token: &str, tem_wt: bool) -> Result<Abrir, String>` (chama `validar` antes; `Terminal.args` = `["new-tab", "--title", titulo, "--suppressApplicationTitle", "cmd.exe", "/d", "/c", linha_cmd]`)
  - `#[cfg(windows)] pub fn conectar(id: &str) -> Result<(), String>`: carrega, acha, `plano(..., current_exe, token aleatório 16 hex, wt existe em PATH)`, roda `wt.exe` com `Command` (ou `cmd.exe` com `CREATE_NEW_CONSOLE` via `CommandExt::creation_flags` / `raw_arg` para a linha), grava `ultimo_uso = agora`, `crate::log("ssh: conectando em <nome>")`.
- [ ] **Step 1: Testes que falham:**
  - `args_basicos`: porta 22, sem chave → `["-p","22","fafa@14.141.0.10"]`; com chave `C:\Users\x\.ssh\id_rsa` → inclui `"-i"` e o caminho.
  - `linha_exata`: compara `linha_cmd` com a string esperada literal para uma conexão de exemplo e `exe = C:\Program Files\Ilhota\ilhota.exe` (com espaço — o `set` aceita sem aspas; o `ssh.exe` chama o caminho inteiro).
  - `titulo_sem_aspas`: `Cliente "Fafa" Ltda` → `Cliente Fafa Ltda`; nome vazio → `fafa@14.141.0.10`.
  - `invalida_nao_abre`: host `x&calc` → `plano` devolve `Err`.
  - `sem_wt_usa_console`: `tem_wt=false` → `Abrir::Console { linha }` com a mesma `linha_cmd`.
  - `nada_secreto_na_linha`: `MemCofre` com senha `"segredo123"`; `linha_cmd` e `Terminal.args` não contêm `segredo123`.
- [ ] **Step 2:** rodar → FAIL.
- [ ] **Step 3:** implementar.
- [ ] **Step 4:** `cargo test -q --release conexoes::conectar` passa.
- [ ] **Step 5: Commit** "Conexões: abrir a aba do terminal".

### Task 4: Modo askpass

**Files:**
- Create: `src/conexoes/askpass.rs`
- Modify: `src/win_app/inicio.rs` (antes do `AttachConsole` em `main()`: se `std::env::var_os("ILHOTA_SSH_ID").is_some() && args.len() == 2` → `std::process::exit(conexoes::askpass::rodar(&args[1]))`)

**Interfaces:**
- Consumes: `Cofre`/`WinCofre` (Task 2), `carregar` (Task 1).
- Produces:
  - `#[derive(Debug, PartialEq)] pub enum Pergunta { Senha, Frase, ChaveServidor, Outra }`
  - `pub fn classificar(p: &str) -> Pergunta` (minúsculas: `passphrase` → Frase; `password`/`senha` → Senha; `yes` e `no` e (`fingerprint` ou `continue connecting`) → ChaveServidor; senão Outra)
  - `pub fn tentativa(token: &str, dir: &Path) -> u32` (incrementa e devolve o contador em `dir/ilhota-ssh-<token>.n`; apaga arquivos `ilhota-ssh-*.n` com mais de 1 dia)
  - `pub fn resposta(p: Pergunta, n: u32, segredo: Option<&str>, perguntar: &dyn Fn(Pergunta, &str) -> Option<String>, prompt: &str) -> Option<String>` — Senha/Frase: `n == 1` e segredo → `Some(segredo)`; `n > 1` ou sem segredo → `None`. ChaveServidor/Outra → `perguntar(p, prompt)`.
  - `pub fn rodar(prompt: &str) -> i32`: lê id/token do ambiente, `tentativa` em `std::env::temp_dir()`, segredo do `WinCofre`, `perguntar` real (ChaveServidor: `MessageBoxW` "Primeira conexão com <host>. Impressão digital: <linha SHA256 do prompt>. Confiar e conectar?" Sim→`"yes"`/Não→`"no"`; Outra: janelinha com um campo de texto, título = prompt, OK→texto, Cancelar→`None`). `Some(s)` → escreve `s` + `\n` no stdout, `0`; `None` → `1`. Nunca loga a resposta.
  - Teste de ponta a ponta sem diálogo: se `ILHOTA_SSH_TESTE_RESPOSTA` estiver definida, `perguntar` devolve o valor dela (só para ChaveServidor/Outra).
- [ ] **Step 1: Testes que falham:**
  - `classifica`: `"fafa@14.141.0.10's password: "` → Senha; `"Enter passphrase for key 'C:\\x\\id_rsa': "` → Frase; o texto real do OpenSSH `"The authenticity of host 'github.com (140.82.121.4)' can't be established.\r\nED25519 key fingerprint is SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU.\r\nThis key is not known by any other names.\r\nAre you sure you want to continue connecting (yes/no/[fingerprint])? "` → ChaveServidor; `"Please type 'yes', 'no' or the fingerprint: "` → ChaveServidor; `"Verification code: "` → Outra.
  - `senha_so_uma_vez`: `resposta(Senha, 1, Some("x"), ..)` = `Some("x")`; com `n=2` = `None`.
  - `chave_servidor_nunca_sozinha`: `perguntar` que devolve `None` → `resposta(ChaveServidor, ..)` = `None` (nunca `"yes"`).
  - `senha_especial_intacta`: segredo `"p@%!&\"ç🙂 x"` → devolve exatamente igual.
  - `contador`: duas chamadas de `tentativa("t1", tmp)` → 1, 2; token `"t2"` → 1.
- [ ] **Step 2:** rodar → FAIL.
- [ ] **Step 3:** implementar `askpass.rs` e o desvio em `inicio.rs`.
- [ ] **Step 4:** `cargo test -q --release conexoes::askpass` passa.
- [ ] **Step 5: Verificar o pipe com o exe de janela** (o design pede confirmar): `cargo build --release`, depois em PowerShell, numa pasta do scratchpad: `$env:SSH_ASKPASS='<repo>\target\release\ilhota.exe'; $env:SSH_ASKPASS_REQUIRE='force'; $env:DISPLAY='x'; $env:ILHOTA_SSH_ID='teste'; $env:ILHOTA_SSH_TOKEN='t'; $env:ILHOTA_SSH_TESTE_RESPOSTA='no'; ssh -o UserKnownHostsFile=<scratch>\kh -o ConnectTimeout=8 git@github.com` → esperado `Host key verification failed.` e código 255 (prova que o `ssh` leu o `no` do exe de janela). Se em vez disso travar ou pedir no console, parar e reportar.
- [ ] **Step 6: Commit** "Conexões: askpass responde a senha".

### Task 5: Janela "Conexões"

**Files:**
- Create: `src/conexoes/janela.rs` (Win32: classe `IlhotaConexoes`, título "Conexões · Ilhota", ~760×560 lógicos, tema escuro igual ao explorador; `pub fn abrir(accent: Color)` mostra/foca, uma instância só)
- Create: `src/conexoes/desenho.rs` (puro: `pub fn desenhar(r: &mut Renderer, pal: &Pal, v: &Vista, hover: Option<Acao>) -> Vec<(Rect, Acao)>`)
- Modify: `src/win_app/inicio.rs` (`--conexoes-snapshot <pasta>`), `src/win_app/retrato.rs` (chamar o snapshot dentro de `snapshot()` com dados falsos, gerando `70-conexoes.png` e `71-conexao-editar.png`)

**Interfaces:**
- Consumes: Tasks 1–3 (`carregar`, `salvar`, `ordenar`, `validar`, `separar_host_porta`, `Cofre`, `apagar_conexao`, `conectar`).
- Produces:
  - `pub struct Vista { pub lista: Vec<Conexao>, pub busca: String, pub sel: Option<usize>, pub form: Option<Form>, pub erro: Option<String>, pub rolagem: f32 }`
  - `pub struct Form { pub c: Conexao, pub campo: usize, pub texto: Vec<String> /* um por campo */, pub caret: usize, pub tem_senha: bool, pub senha_nova: Option<String>, pub novo: bool }` — campos na ordem: Nome, Grupo, Endereço, Porta, Usuário, Autenticação (Senha/Chave/Nenhuma), Senha ou Arquivo da chave, Observação.
  - `pub enum Acao { Linha(usize), Nova, Buscar, Campo(usize), Auth(Auth), EscolherChave, Salvar, Cancelar }`
  - `pub fn filtrar(lista: &[Conexao], busca: &str) -> Vec<usize>` (por `crate::launcher::fold` em nome, grupo, host, usuário)
- Comportamento: lista agrupada (cabeçalho por grupo, "Sem grupo" por último), cada linha `nome · usuario@host[:porta] · há X`; dois cliques/Enter → `conectar(id)`; clique direito → menu Win32 `Conectar / Editar / Duplicar / Copiar comando ssh / Apagar…` (Apagar pede `MessageBoxW` de confirmação; Copiar põe `ssh <ssh_args>` sem senha na área de transferência só quando o usuário escolhe). Formulário em painel sobre a lista; senha aparece `••••••` (só bolinhas, mesmo digitando); se `tem_senha` e o usuário não digitou nada, mantém a senha; Salvar roda `validar` (erro mostrado embaixo do formulário), aplica `separar_host_porta` no Endereço, grava TOML e cofre. Esc fecha o formulário; Ctrl+N nova; digitar na lista vai para a busca. "Arquivo da chave" abre o seletor de arquivo do Windows em `%USERPROFILE%\.ssh`.
- [ ] **Step 1: Testes que falham** em `desenho.rs`/`janela.rs` (lógica pura):
  - `filtra_por_tudo`: busca `"fafa"` acha por usuário; `"cliente"` por grupo; `"14.141"` por host; `"sao"` acha `"São Paulo"` (fold).
  - `form_mantem_senha`: `Form` de edição com `tem_senha=true` e `senha_nova=None` → ao salvar, `MemCofre` mantém a senha antiga; com `senha_nova=Some("n")` → troca.
  - `form_endereco_com_porta`: Endereço `"1.2.3.4:2222"` → salva `host="1.2.3.4"`, `porta=2222`.
  - `form_invalido_nao_salva`: usuário `"a;b"` → `erro` preenchido e TOML/cofre intactos.
  (Expor a gravação do formulário como `pub fn salvar_form(f: &Form, lista: &mut Vec<Conexao>, cofre: &dyn Cofre, path: &Path) -> Result<(), String>` para testar.)
- [ ] **Step 2:** rodar → FAIL.
- [ ] **Step 3:** implementar `desenho.rs`, `salvar_form`, `filtrar`, depois `janela.rs` (mensagens: pintura, clique, duplo clique, WM_CHAR/WM_KEYDOWN para busca e campos, rolagem, clique direito, DPI) seguindo `src/explorer/janela.rs`.
- [ ] **Step 4:** `cargo test -q --release conexoes` passa; `testar.ps1` gera `70-conexoes.png` e `71-conexao-editar.png` (dados falsos: grupo "Cliente Fafa" com 2 conexões, 1 sem grupo; formulário editando com senha salva). Abrir as duas imagens e conferir: agrupamento, linhas legíveis, senha como bolinhas, nada cortado.
- [ ] **Step 5: Commit** "Conexões: janela da lista e do formulário".

### Task 6: Lançador e bandeja

**Files:**
- Modify: `src/launcher.rs` (`Cmd::Ssh(String /* id */)`, `Cmd::Conexoes`; palavra-chave `(&["conexoes", "ssh", "servidores", "remoto"], "Conexões", "Servidores SSH salvos", Cmd::Conexoes)` na lista de comandos; `pub fn connection_items(q: &str, lista: &[crate::conexoes::Conexao]) -> Vec<Item>`)
- Modify: `src/win_app/lancador.rs` (depois de `search_with`, acrescentar `connection_items` com a lista carregada — cache recarregado quando o lançador abre; despachar `Cmd::Ssh(id)` → `conexoes::conectar` e `Cmd::Conexoes` → `conexoes::janela::abrir`)
- Modify: `src/ui.rs` (glifo dos dois comandos), `src/tray.rs` (`CMD_CONNECTIONS`, item "Conexões…" logo abaixo de "Explorador de arquivos") e o tratamento do comando onde os outros `CMD_*` são tratados.

**Interfaces:**
- Consumes: `Conexao`, `carregar` (Task 1), `filtrar` (Task 5), `conectar` (Task 3), `janela::abrir` (Task 5).
- Produces: `connection_items` → `Item { kind: Kind::Command(Cmd::Ssh(id)), title: nome, sub: "SSH · usuario@host", target: String::new() }`, até 4, só com `q` não vazio.
- [ ] **Step 1: Testes que falham** em `launcher.rs`: `conexoes_no_lancador`: lista com "servidor web" (grupo "Cliente Fafa") → `connection_items("fafa", ..)` devolve 1 item com `Cmd::Ssh(id)` e sub `"SSH · fafa@14.141.0.10"`; `connection_items("", ..)` vazio; `search("conexoes", ..)` contém `Cmd::Conexoes`.
- [ ] **Step 2:** rodar → FAIL.
- [ ] **Step 3:** implementar.
- [ ] **Step 4:** `cargo test -q --release` inteiro passa.
- [ ] **Step 5: Commit** "Conexões: lançador e bandeja".

### Task 7: Verificação final

- [ ] **Step 1:** `scripts/testar.ps1` (prioridade abaixo do normal) → RESUMO `RESULTADO: OK`, Linux ok, só as imagens novas e as já conhecidas (18, 23, 42) mudando.
- [ ] **Step 2:** `./target/release/ilhota.exe --install` até "Pronto.".
- [ ] **Step 3:** Pedir ao usuário o teste de ponta a ponta num servidor real: cadastrar, conectar com dois cliques, confirmar a impressão digital na primeira vez, conectar de novo (não pergunta), errar a senha de propósito (falha em uma tentativa), apagar a conexão. Também abrir o Gerenciador de Credenciais do Windows e ver `Ilhota/ssh/...`.
- [ ] **Step 4:** Push (`git push origin HEAD:main`); release só se o usuário pedir.
