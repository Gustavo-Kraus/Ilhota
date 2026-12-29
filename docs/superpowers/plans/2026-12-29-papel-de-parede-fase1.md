# Papel de parede, fase 1: plano

> **Para quem executa:** use superpowers:subagent-driven-development (ou executing-plans), tarefa por tarefa. Os passos
> usam caixas (`- [ ]`).

**Meta:** galeria de papéis de parede animados com motor próprio, funcionando sem outro programa.

**Arquitetura:** `ilhota.exe --papel` é um processo filho que só desenha atrás dos ícones. A ilha guarda o que foi
escolhido em `papeis/estado.json`, avisa o motor por mensagem e o reabre se cair. A galeria é uma janela da ilha.

**Tecnologia:** Rust, `windows` 0.58 (Direct3D 11, D3DCompile, Media Foundation, WIC), serde_json. Nenhuma crate nova.

**Spec:** `docs/superpowers/specs/2026-12-29-papel-de-parede-design.md` (ler "Medido na prova" antes da tarefa 3).

## Regras gerais
- Só Windows. Alvo `x86_64-pc-windows-gnu`, sem compilador C nem `dlltool`.
- Textos, comentários e commits em português. Cada arquivo novo ganha uma linha no `CLAUDE.md`.
- Testes manuais com `ILHOTA_DIR=target/testes/config`; nunca em `%APPDATA%\Ilhota`. Não tocar na área de transferência.
- O papel de parede do Windows nunca é alterado. Nenhum outro programa é fechado.
- Nada baixa sem clique. Só HTTPS. Conteúdo do Wallpaper Engine nunca sai do PC.
- Rodar `scripts\testar.ps1 -Rapido` no fim de cada tarefa; completo nas tarefas 6, 8 e 11.
- Imagem nova só é aprovada (`-AceitarImagens`) depois de alguém olhar o PNG.

## Foco da revisão
1. Arquivo do papel sumiu ou foi movido (vídeo da Steam desinstalado): o monitor volta ao papel do Windows, e a galeria
   mostra "arquivo não encontrado". Teste na tarefa 5.
2. `estado.json` cortado ou editado à mão: volta ao padrão sem cair e guarda o ruim como `estado.json.ruim`. Tarefa 1.
3. Vídeo com codec ausente ou só com som: aviso claro, sem contar como queda. Tarefa 4.
4. Monitor desligado e religado, ou resolução trocada: o papel volta no monitor certo. Tarefa 3.
5. Internet cai no meio do download ou disco cheio: nada pela metade aparece em Instalados. Tarefa 9.

## Arquivos (`src/papel/`)
| Arquivo | Papel |
|---|---|
| `mod.rs` | módulos |
| `modelo.rs` | tipos, ler e gravar `papel.json` e `estado.json` (puro) |
| `regras.rs` | o que fazer em cada situação (puro) e a leitura das janelas |
| `camada.rs` | achar o `WorkerW`, janelas por monitor, reancorar |
| `motor.rs` | processo `--papel`: laço, dispositivo, trocar de papel |
| `efeito.rs`, `efeitos/*.hlsl` | compilar e desenhar efeitos |
| `video.rs` | duas cópias do `IMFMediaEngine` |
| `imagem.rs` | imagem e GIF pelo WIC |
| `guarda.rs` | na ilha: abrir, avisar e reabrir o motor |
| `acervo.rs` | instalados, adicionar, remover, trazer da Steam |
| `catalogo.rs` | listar, conferir assinatura, baixar |
| `janela.rs`, `desenho.rs` | galeria |

---

### Tarefa 0: ponto de partida

- [ ] Rodar `testar.ps1` completo com o trabalho que está sem commit (zip em Rust e seletor de arquivos). Se falhar: parar e
  contar ao usuário.
- [ ] **Com o ok do usuário:** commit desse trabalho em `paginas-fase3`, com o `CLAUDE.md`, que ainda não está no git.
- [ ] Criar a branch `papel-de-parede` dali e fazer commit da spec e deste plano.

### Tarefa 1: modelo

**Arquivos:** criar `src/papel/{mod,modelo}.rs`; mexer em `src/main.rs`, `CLAUDE.md`.

**Entrega:**
```rust
pub enum Tipo { Efeito, Video, Imagem, Gif }
pub enum Valor { Chave(bool), Cor([f32; 3]), Numero(f32), Opcao(u32) }
pub struct Propriedade { pub id: String, pub nome: String, pub tipo: TipoProp, pub padrao: Valor }
pub enum TipoProp { Chave, Cor, Deslizante { min: f32, max: f32, passo: f32 }, Opcoes(Vec<String>) }
pub struct Papel { pub id: String, pub titulo: String, pub tipo: Tipo, pub arquivo: PathBuf, pub autor: String,
                   pub licenca: String, pub origem: String, pub propriedades: Vec<Propriedade> }
pub enum Alinhamento { Cobrir, Ajustar, Esticar, Centralizar, Livre { zoom: f32, x: f32, y: f32 } }
pub struct Ajuste { pub velocidade: f32, pub volume: f32, pub alinhamento: Alinhamento, pub inverter: bool, pub brilho: f32,
                    pub contraste: f32, pub saturacao: f32, pub matiz: f32, pub movimento: bool, pub valores: BTreeMap<String, Valor> }
pub struct Estado { pub ligado: bool, pub monitores: BTreeMap<String, String>, pub ajustes: BTreeMap<String, Ajuste>,
                    pub geral: Geral, pub regras: Regras, pub problemas: BTreeSet<String> }
pub struct Geral { pub fps: u32, pub escala: f32, pub suavizar: bool, pub volume: f32, pub mudo: bool, pub com_a_ilha: bool,
                   pub reabrir: bool, pub prioridade_baixa: bool, pub pausado: bool }
pub fn pasta() -> PathBuf;                       // config_dir()/papeis
pub fn ler_estado(dir: &Path) -> Estado;         // nunca falha
pub fn gravar_estado(dir: &Path, e: &Estado) -> io::Result<()>;   // temporário + rename
pub fn ler_papel(dir: &Path) -> Result<Papel, String>;
pub fn id_ok(id: &str) -> bool;                  // [a-z0-9-]{1,64}
pub fn encaixe(tela: (f32, f32), midia: (f32, f32), a: &Alinhamento) -> Rect;
```
`monitores`: caminho estável do monitor (`DISPLAYCONFIG_TARGET_DEVICE_NAME.monitorDevicePath`) para id do papel.
`Acao` e `Regras` (campos na tarefa 2) também nascem aqui, com os padrões da spec.
Padrões: fps 30 (15 a 240), escala 1,0 (0,25 a 1,0), velocidade 1,0 (0,1 a 4,0), volume 0,5, brilho/contraste/saturação 1,0
(0 a 2), matiz 0 (-180 a 180). Valor fora da faixa é puxado para ela; NaN vira o padrão.

- [ ] Testes: `estado_ida_e_volta`; `estado_cortado_vira_padrao_e_guarda_o_ruim` (existe `estado.json.ruim`);
  `faixas_sao_corrigidas` (fps 0 → 15, velocidade NaN → 1,0); `arquivo_nao_sai_da_pasta` (`"../x.mp4"` e caminho absoluto em
  `papel.json` → `Err`, menos quando `origem` começa com `steam:`, caso em que só absoluto vale); `ids_ruins`
  (`""`, `"a/b"`, `"CON"`, 65 letras); `encaixe_cobrir` (tela 1920x1080, mídia 1000x1000 → 1920x1920, y = -420);
  `encaixe_ajustar` (mesma mídia → 1080x1080, x = 420).
- [ ] Rodar `cargo test papel::modelo`: falham. Implementar. Rodar: passam.
- [ ] Commit: "Papel de parede: modelo e estado".

### Tarefa 2: regras de reprodução

**Arquivos:** criar `src/papel/regras.rs`. **Usa:** `Acao` e `Regras`, do modelo.

**Entrega** (`Acao` e `Regras` em `modelo.rs`):
```rust
#[derive(PartialOrd, Ord)] pub enum Acao { Continuar, Silenciar, Pausar, Parar }   // nesta ordem: a maior vence
pub struct Regras { pub foco: Acao, pub maximizado: Acao, pub tela_cheia: Acao, pub audio: Acao, pub tela_apagada: Acao, pub bateria: Acao }
pub struct Situacao { pub foco: bool, pub maximizado: bool, pub tela_cheia: bool, pub audio: bool, pub tela_apagada: bool, pub bateria: bool }
pub fn decidir(r: &Regras, s: &Situacao) -> Acao;
pub fn observar(monitores: &[(isize, RECT)]) -> Vec<Situacao>;   // uma por monitor
```
Padrões da spec: continuar, pausar, pausar, continuar, parar, pausar. `observar` usa `EnumWindows` (visível, não
"cloaked", sem ser da ilhota nem do shell), `IsZoomed` e `dock_win::covers_monitor`; bateria por `stats`; áudio pelas
sessões que `audio.rs` já lista, sem contar os nossos processos.

- [ ] Testes: `padroes_da_spec`; `vence_a_que_gasta_menos` (maximizado Pausar + bateria Parar → Parar); `nada_acontece_continua`;
  `maximizada_so_vale_no_monitor_dela` (função pura `situacao_de(janelas, monitor)` com janelas falsas).
- [ ] Falham, implementar, passam. Commit: "Papel de parede: regras de reprodução".

### Tarefa 3: motor, camada e três efeitos

**Arquivos:** criar `camada.rs`, `motor.rs`, `efeito.rs`, `efeitos/{comum,chuva,aurora,neve}.hlsl`; mexer em `Cargo.toml`
(`Win32_Graphics_Direct3D`, `_Direct3D11`, `_Direct3D_Fxc`, `Win32_Media_MediaFoundation`, `Win32_System_RemoteDesktop`)
e em `win_app/inicio.rs`.

**Entrega:**
```rust
pub fn motor::rodar(args: &[String]) -> i32;     // --papel <pid da ilha> <hwnd da ilha> | --papel-previa <hwnd> <id> | --papel-foto <id> <png>
pub enum Lugar { Monitor { id: String, area: RECT }, Janela(HWND) }
pub fn camada::monitores() -> Vec<(String, RECT)>;
pub fn camada::encaixar(l: &Lugar) -> Result<HWND, Falha>;       // Falha::{SemCamada, Ocupada, Windows(Error)}
pub trait Fonte { fn quadro(&mut self, c: &Quadro) -> windows::core::Result<bool>; fn pausar(&mut self, p: bool); fn volume(&mut self, v: f32); }
pub struct Quadro<'a> { pub ctx: &'a ID3D11DeviceContext, pub alvo: &'a ID3D11RenderTargetView, pub tam: (u32, u32), pub t: f32, pub ajuste: &'a Ajuste }
pub fn efeito::compilar(fonte: &str) -> Result<Vec<u8>, String>;  // sem #include; erro com a linha do arquivo da pessoa
pub const WM_RELER: u32 = WM_APP + 1;             // ilha → janela "IlhotaPapelControle"
```
Decisões:
- Em `inicio.rs`, tratar `--papel*` **antes** de `queda::comecar`: o gancho de quedas reabriria a ilha, não o motor.
- Janela: criar `WS_POPUP`, trocar para `WS_CHILD`, `SetParent`, `SetWindowPos`. Só `WS_EX_NOACTIVATE`. Criar direto como
  filha falha. `Ocupada` se o `WorkerW` já tem filha visível de outro programa. Se for a nossa classe (motor antigo saindo),
  esperar até 5 s.
- Duas threads: uma só cria janelas e trata mensagens; a outra desenha, compila e abre mídia. `SetParent` entre processos
  liga a nossa fila de mensagens à do Explorer, então a thread das janelas nunca pode esperar. Desenho sem responder por
  10 s, fora de pausa: sair com 5, que conta como queda.
- Desenhar numa textura do tamanho da tela vezes `escala`. Um passo final único aplica encaixe, inverter, brilho, contraste,
  saturação e matiz, igual para todos os tipos. `suavizar`: filtro linear nesse passo; desligado, ponto a ponto.
- O motor chama `observar` e `decidir` a cada 500 ms, também pausado, para notar quando a janela maximizada fecha.
- Uma janela de controle solta (não "message-only") recebe `TaskbarCreated`, `WM_DISPLAYCHANGE`, `WM_DPICHANGED` e a sessão
  bloqueada. Sem camada: tentar a cada 300 ms. `TaskbarCreated` só recria se a janela não estiver viva no `WorkerW` atual.
- A thread do desenho espera o próximo quadro, um pedido ou o fim da ilha. Pausado: não desenha. Parado: solta fontes e texturas. Ilha morreu: sai com 0.
- Registradores do efeito: `b0` = tempo, largura, altura; `b1` = até
  16 `float4`, um por propriedade, na ordem do `papel.json`. `comum.hlsl` é colado antes da fonte, com `#line 1`.
- Triângulo de tela cheia em ordem horária.
- Códigos de saída: 0 normal, 3 camada ocupada, 4 sem dispositivo de vídeo, 5 travado. Problema de um papel só: `PostMessage` à ilha.

- [ ] Testes: `efeitos_compilam` (todos os `.hlsl` embutidos); `erro_mostra_a_linha_da_pessoa` (erro na linha 3 → texto contém
  `(3,`); `include_e_recusado`; `efeito_desenha` (WARP, 64x64, t = 1,0: menos de 95% dos pixels iguais);
  `monitor_trocado_acha_o_mesmo` (casar por id, com áreas novas).
- [ ] Falham, implementar, passam.
- [ ] À mão: `--papel` com `ILHOTA_DIR` de teste. Conferir pela miniatura do DWM (como na prova) com controle.
- [ ] Commit: "Papel de parede: motor e primeiros efeitos".

### Tarefa 4: vídeo, imagem e GIF

**Arquivos:** criar `video.rs`, `imagem.rs`. **Usa:** `Fonte`, `Quadro`, `encaixe`.

**Entrega:** `Video::abrir(dev, &Path) -> Result<Video, String>`, `Imagem::abrir(dev, &Path, lado_max: u32) -> Result<Imagem, String>`;
as duas implementam `Fonte`. `pub fn compor(tela: &mut [u32], w: u32, quadro: &QuadroGif)` (puro).

Decisões:
- Vídeo: duas cópias, a segunda parada no quadro 0. Trocar quando `IsEnded` ou faltar menos de 12 ms. Nos últimos 0,5 s
  dissolver no começo, só se o vídeo tiver mais de 3 s. Som só da cópia ativa. `OnVideoStreamTick`: comparar o HRESULT cru
  com `S_OK`. Duração infinita ou desconhecida: usar só `IsEnded`.
- Erro do Media Foundation por codec → `Err("Este vídeo precisa de um codec que o Windows não tem. Converta para MP4 (H.264).")`.
- Imagem: `IWICBitmapScaler` para o maior lado da tela antes de copiar; recusar mais de 200 Mpx ou 200 MB.
- `movimento`: zoom de 1,00 a 1,06 em 40 s, ida e volta, com partículas claras flutuando (um passo de efeito por cima).
- GIF: atraso menor que 20 ms vira 100 ms; descarte 1, 2 e 3; memória limitada a 256 MB, com quadros decodificados na hora
  acima disso.

- [ ] Testes: `gif_descarte_fundo`, `gif_descarte_anterior`, `gif_atraso_zero` (→ 100 ms); `imagem_grande_encolhe` (PNG 4000x100
  gerado no teste, `lado_max` 1920 → 1920x48); `video_sem_imagem_da_aviso` (arquivo de texto com nome `.mp4` → `Err`).
- [ ] Teste `#[ignore]` (roda com `-AoVivo`): `video_repete_sem_engasgo`, com o MP4 em `ILHOTA_VIDEO_TESTE`: maior intervalo
  entre quadros abaixo de 60 ms em 3 voltas.
- [ ] Falham, implementar, passam. Commit: "Papel de parede: vídeo, imagem e GIF".

### Tarefa 5: a ilha cuida do motor

**Arquivos:** criar `guarda.rs`; mexer em `win_app/{inicio,janela,ajustes}.rs`.

**Entrega:**
```rust
pub fn iniciar(hwnd_ilha: isize);                    // no arranque, se ligado && com_a_ilha
pub fn mudar(f: impl FnOnce(&mut Estado));            // grava (no máximo a cada 100 ms) e manda WM_RELER
pub fn estado() -> Estado;
pub fn situacao() -> SituacaoMotor;                   // Desligado, Rodando, Ocupado, ComProblema(String)
pub fn encerrar();                                    // ao sair da ilha
pub fn depois_da_queda(antes: &[u64], agora: u64) -> (Vec<u64>, bool);   // true = reabrir
```
`encerrar` também roda antes de `update::apply` e quando o `--install` fecha a ilha: o motor usa o mesmo `ilhota.exe`, e o
arquivo não pode ser trocado com ele aberto. Uma thread espera o processo. Prioridade `BELOW_NORMAL` quando pedida. Escolher `WM_PAPEL` livre com
`grep -rn "WM_APP + " src`. Duas quedas em 60 s: o papel entra em `problemas`, `ligado = false`, aviso na ilha.

- [ ] Testes: `uma_queda_reabre`; `duas_em_um_minuto_param`; `duas_em_dois_minutos_reabrem`; `codigo_3_nao_conta_como_queda`;
  `arquivo_sumido_nao_conta_como_queda`; `problema_sobrevive_ao_reinicio` (gravar, ler).
- [ ] Falham, implementar, passam. À mão: encerrar o motor no gerenciador e ver voltar; sair da ilha e ver sumir.
- [ ] Commit: "Papel de parede: a ilha abre e vigia o motor".

### Tarefa 6: galeria

**Arquivos:** criar `acervo.rs`, `janela.rs`, `desenho.rs`; mexer em `win_app/retrato.rs`.

**Usa:** `tarefas::base` (`Ui`, `cor`, `Rolagem`) e o padrão de janela de `tarefas/janela.rs`. **Entrega:**
```rust
pub fn acervo::instalados() -> Vec<Papel>;           // embutidos + pasta
pub fn acervo::adicionar(p: &Path) -> Result<Papel, String>;
pub fn acervo::remover(id: &str) -> Result<(), String>;   // Lixeira; embutido → Err
pub fn janela::abrir(accent: Color);
pub fn janela::rodar();                              // --papeis, só com ILHOTA_DIR
pub fn desenho::snapshot(dir: &str) -> Result<(), String>;   // imagens 95 a 98
```
Decisões:
- Tela como na spec. A prévia ao vivo é o próprio motor com `--papel-previa`, numa janela filha da galeria: um papel ruim não
  derruba a ilha. A galeria roda em thread própria, para uma prévia travada não congelar a ilha. Miniaturas: `previa.png`, geradas uma vez com `--papel-foto`.
- Aplicar: clique duplo, Enter ou botão. Setas andam na grade, Ctrl+F busca, Esc fecha.
- A engrenagem mostra as regras e os ajustes gerais. Mudança vale na hora, sem botão salvar.
- Motor `Ocupado`: faixa "O Wallpaper Engine está usando a área de trabalho. Feche-o e tente de novo." com [Tentar de novo].
- Adicionar `.hlsl`: compilar antes; perguntar "Este efeito roda direto na placa de vídeo. Use só arquivos em que você
  confia." Arrastar vários: adiciona os bons e lista os que falharam.

- [ ] Testes: `adicionar_copia_e_nao_toca_no_original`; `titulo_vira_id` ("Meu Vídeo (1).mp4" → `meu-video-1`; repetido →
  `meu-video-1-2`); `extensao_desconhecida`; `falha_no_meio_nao_deixa_sobra`; `remover_embutido_falha`; `busca_sem_acento`.
- [ ] Imagens: 95 instalados, 96 catálogo, 97 configurações, 98 motor ocupado.
- [ ] Falham, implementar, passam; olhar os PNGs; `testar.ps1` completo. Commit: "Papel de parede: galeria".

### Tarefa 7: entradas

**Arquivos:** `dock.rs`, `dock_win/{lista,desenho,menus}.rs`, `win_app/{janela,lancador,retrato}.rs`, `launcher.rs`, `ui.rs`, `tray.rs`,
`config.rs`, `config.default.toml`, `settings.rs`, `README.md`.

- Dock: `Kind::Papeis`, dica "Papéis de parede", opção `dock_papeis` (padrão ligada), próximo `Do::Main` livre.
- Bandeja: "Papéis de parede…". Lançador: "papel de parede" abre a galeria; "próximo papel" troca no monitor do mouse, na
  ordem da galeria; "pausar papel" alterna `geral.pausado`.

- [ ] Testes: `lancador_acha_papel` ("papel", "wallpaper", "proximo papel"); o teste que compara `config.default.toml` com o código.
- [ ] Falham, implementar, passam; aprovar as imagens da dock. Commit: "Papel de parede: dock, bandeja e lançador".

**Aqui já dá para usar no dia a dia.**

### Tarefa 8: os outros sete efeitos

**Arquivos:** `efeitos/{estrelas,ondas,vagalumes,nebulosa,grade,fumaca,relevo}.hlsl`, `efeito.rs`.

Escritos do zero; nada do Shadertoy. Cada um com 2 a 4 propriedades, sempre com cor. Sem costura visível depois de uma hora
(`t` dobra em 3600 s com dissolução de 2 s).

- [ ] `efeitos_compilam` e `efeito_desenha` passam a cobrir os dez. Imagem 99: os dez em t = 1,0.
- [ ] Medir na RTX 3050 a 1080p30: cada um abaixo de 10% de 3D. O que passar é simplificado.
- [ ] `testar.ps1` completo. Commit: "Papel de parede: dez efeitos".

### Tarefa 9: catálogo

**Arquivos:** criar `catalogo.rs`; mexer em `http.rs`. Noutro repositório, `Gustavo-Kraus/Ilhota-papeis`:
`catalogo.json`, `previas/`, `.github/workflows/publicar.yml` e `preparar.ps1`. Nunca publicar o catálogo como release da
ilhota: `update::from_feed` lê só o primeiro item do feed. Chave de assinatura própria (`CHAVE_CATALOGO_HEX`).

**Entrega:**
```rust
pub fn http::baixar(url: &str, destino: &Path, max: u64, passo: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<u64, String>;
pub struct Item { pub id: String, pub titulo: String, pub tipo: Tipo, pub autor: String, pub licenca: String, pub origem: String,
                  pub url: String, pub bytes: u64, pub sha256: String, pub previa: String }
pub fn catalogo::ler(json: &[u8], sig: &[u8], chave: &[u8]) -> Result<Vec<Item>, String>;   // update::verify_sig
pub fn catalogo::instalar(item: &Item, passo: ...) -> Result<Papel, String>;
```
Decisões: `baixar` devolve erro se passar de `max` ou vier menos que o `Content-Length`; `passo` devolvendo `false` cancela.
Só aceita `url` e `previa` em `https://github.com/Gustavo-Kraus/Ilhota-papeis/releases/download/catalogo/`. Baixa em `.tmp` dentro
de `papeis/`, confere tamanho e SHA-256, só então renomeia. Sobras `.tmp` somem no arranque.

- [ ] Testes, com servidor local como os de `http.rs`/`api.rs`: `corte_no_meio_e_erro`; `acima_do_limite_e_erro`;
  `mais_de_32_mib_chega_inteiro`; `cancelar_apaga`; `hash_errado_apaga`; `assinatura_ruim_recusa`; `url_de_fora_recusa`;
  `sem_internet_usa_a_ultima_boa`.
- [ ] Falham, implementar, passam. Commit: "Papel de parede: catálogo".
- [ ] **Com o ok do usuário:** ele cria o repositório e guarda a chave nos segredos. Baixar os 12 originais da spec, olhar um por um, converter (MP4 H.264 sem som; imagem com no
  máximo 3840 de largura), publicar o release `catalogo`. Precisa do `ffmpeg`, que não está instalado: pedir antes.

### Tarefa 10: trazer do Wallpaper Engine

**Arquivos:** `acervo.rs`, `desenho.rs`, `games.rs` (`steam_libraries` vira `pub(crate)`).

**Entrega:** `pub fn da_steam(bibliotecas: &[PathBuf]) -> Vec<DaSteam>` com `DaSteam { titulo, arquivo: Option<PathBuf>, previa, motivo: Option<String> }`.

Só vídeos nesta fase, usados de onde estão (`origem = "steam:<id>"`). Cenas aparecem apagadas, com "Cena: ainda não dá para
trazer". Aviso na janela: "Só para uso neste PC. Os termos da Steam não deixam claro o uso fora dela."

- [ ] Testes com pasta falsa: `video_entra`; `tipo_com_maiuscula` (`"Video"`); `cena_aparece_com_motivo`; `variacao_sem_tipo`
  (só `dependency`); `biblioteca_repetida_conta_uma_vez` (`d:/steam` e `D:\Steam`); `arquivo_fora_da_pasta_recusado`.
- [ ] Falham, implementar, passam. Commit: "Papel de parede: trazer vídeos do Wallpaper Engine".

### Tarefa 11: conferência final

- [ ] À mão: ícones visíveis (o usuário os deixa ocultos; pedir) por cima do papel; clicar e arrastar ícone; reiniciar o Explorer
  (pedir); jogo em tela cheia pausa; bloquear e voltar; trocar resolução; segundo monitor, se houver.
- [ ] Uma hora ligado: memória não cresce mais de 20 MB. Anotar CPU, GPU e memória na spec.
- [ ] `README.md` e `CLAUDE.md` em dia; `testar.ps1` completo verde.
- [ ] Commit. Instalar no PC só com o ok do usuário. Publicar versão só se ele pedir.
