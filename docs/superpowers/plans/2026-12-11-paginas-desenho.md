# Páginas de desenho (estilo Excalidraw): desenho e plano

**Pedido:** "um Excalidraw", escolhendo o tipo da página (texto ou desenho), tudo junto nas Páginas.
Nativo, 100% Rust, no mesmo executável, sem dependências novas, só Windows.

**Primeira versão:** retângulo, elipse, losango, linha, seta, caneta livre, texto; selecionar,
mover, redimensionar, apagar; cores; desfazer; zoom e arrastar a tela; traço "à mão" (ligado,
com opção "limpo"); grava sozinha. **Fora:** rotação, copiar formas, exportar, imagens.

## Global Constraints
- Ler `C:\Users\Kraus\Desktop\AverAinda\ilhota\CLAUDE.md` (não versionado). Português.
- **Sem commit, stash, checkout nem reset.** Sem `cargo fmt`/`clippy --fix` no crate. Sem `Get-Content`/`Set-Content` para gravar.
- Testes sem área de transferência nem `%APPDATA%\Ilhota`. Nunca `-AceitarImagens`; 18, 42 e 43 já diferem por data.

## Decisões
1. `Pagina` ganha `#[serde(default)] tipo: Tipo` (`enum Tipo { #[default] Texto, Desenho }`) e
   `#[serde(default, skip_serializing_if = "Vec::is_empty")] formas: Vec<Forma>`. Teste: JSON da fase 1 abre como texto
   com os blocos intactos, e regravar uma página de texto não escreve `formas`.
2. Página de desenho **nunca** passa pelo `Editor` da página (ele cria bloco vazio e o desfazer contaria texto).
   Na janela: `enum Aberta { Texto(Editor), Desenho(..) }`; `salvar`, `vazia`, título da barra e cursor fazem `match`.
   Nada de `_ =>` sobre `Acao`.
3. Toda figura vira polilinha (elipse amostrada conforme o tamanho na tela; seta = haste + 2 segmentos):
   uma primitiva de desenho, um hit-test (distância a segmentos).
4. Zoom e pan calculados na CPU (`tela = (mundo - origem)*zoom*s + canto`), sem `SetTransform`.
   Alças e tolerância de clique em pixels de tela. Ctrl+roda dá zoom em torno do mouse.
5. Clique: figura sem preenchimento só perto do traço; preenchida, também dentro. A de cima primeiro.
6. Desfazer: um passo por interação (botão/tecla apertada), descartado se nada mudou; teto por tamanho.
   Caneta ignora pontos a menos de 1,5 unidade do anterior.

## Tarefas
### A (paralela): `src/paginas/quadro.rs` — modelo puro, TDD
Mexe também em `modelo.rs` (campos de `Pagina`), `mod.rs` e nos literais de `Pagina` dos testes e de `dados_falsos`.
**Produces:**
```rust
pub enum Figura { Retangulo, Elipse, Losango, Linha, Seta, Caneta, Texto }
pub struct Forma { pub id: u64, pub figura: Figura, pub pontos: Vec<(f32, f32)>, pub cor: u32 /*0xRRGGBB*/,
    pub fundo: Option<u32>, pub espessura: f32, pub texto: String, pub rabisco: bool }
// pontos: figuras de caixa e Texto = [canto, canto oposto]; Linha/Seta = [a, b]; Caneta = todos
pub struct Camera { pub origem: (f32, f32), pub zoom: f32 }   // tela(), mundo(), zoom_em(ponto_de_tela, fator)
pub struct Quadro { pub formas: Vec<Forma>, pub sel: Vec<u64>, /* histórico */ }
// novo(formas), comecar(), terminar(), criar(modelo_de_forma) -> u64, esticar(id, a, b, shift), acrescentar_ponto(id, p),
// em(p, tol) -> Option<u64>, marcar_area(a, b), mover_sel(dx, dy), caixa_sel() -> Option<((f32,f32),(f32,f32))>,
// redimensionar_sel(de, para), apagar_sel(), desfazer(), refazer()
pub fn contorno(f: &Forma, zoom: f32) -> Vec<(Vec<(f32, f32)>, bool /*fechado*/)>;
pub fn rabisco(pontos: &[(f32, f32)], semente: u64) -> Vec<(f32, f32)>; // estável: mesma semente, mesmo traço
```
### B (paralela): `src/render_d2d.rs` — `pub fn stroke_poly(&self, pts: &[(f32, f32)], fechado: bool, largura: f32, cor: Color)`
Path geometry + `DrawGeometry`, `ID2D1StrokeStyle` em cache com pontas e juntas redondas. Testes com `end_pixels`:
polilinha translúcida grossa que se cruza tem o mesmo alfa no cruzamento; quadrado fechado sem falha no último canto.

### D: tela e integração
`src/paginas/quadro_desenho.rs` (desenho puro: formas, barra de ferramentas, seleção e alças, áreas clicáveis; imagem `91-desenho.png`).
`Aberta` na janela; "+ Nova página" abre menu "Página de texto" / "Desenho" (fora do empréstimo, como o menu de tarefas);
ícone do tipo na barra lateral (`barra` recebe o título aberto como `&str`); título da página de desenho com um `Editor` próprio, só a linha 0.
### E: ferramentas e interação
Criar, selecionar, Shift, laço, mover, redimensionar, Delete, setas, pan (espaço/botão do meio), zoom, cores, limpo/à mão.
Atalhos de ferramenta só em KEYDOWN com `!ctrl && !alt` e sem texto em edição; sem texto em edição, ignorar `WM_CHAR`.
Espaço solta no KEYUP e no KILLFOCUS.
### F: texto no desenho
Editar a forma `Texto` com um `Editor` (linhas = `\n`) e `TextoLayout`; texto vazio ao sair apaga a forma.

## Referência do usuário: excalidraw.com ("com todas as funções, bem parecido"). Vale sobre o que está acima.
**Tela:** fundo branco; barra flutuante no topo, ao centro: travar ferramenta, mão (H), selecionar (V),
retângulo (R), losango (D), elipse (O), seta (A), linha (L), caneta (P), texto (T), nota (N), borracha (E);
cada botão mostra a letra (e 1-9). Dica cinza embaixo da barra. Zoom % e desfazer/refazer embaixo à esquerda.
Painel de estilo à esquerda quando há ferramenta de forma ou seleção (traço, fundo, espessura, contínuo/tracejado/pontilhado,
limpo/à mão, cantos retos/redondos, opacidade, ordem das camadas).
**Aparência:** retângulo e losango de cantos arredondados, traço à mão, letra manuscrita ("Ink Free").
**Comportamento:** texto dentro de forma (duplo clique, centralizado, vai junto); seta e linha presas à forma
nas pontas, acompanham quando ela se move; borracha apaga ao passar; nota adesiva.
**Segunda leva:** duplicar/copiar/colar formas, agrupar, alinhar, girar, imagem, exportar PNG.
**Fora:** compartilhar, colaboração, IA, biblioteca online.

### Acréscimos em A
`Figura::Nota`; `Forma` ganha `arredondado: bool`, `traco: Traco` (`enum Traco { Continuo, Tracejado, Pontilhado }`, em `quadro.rs`),
`opacidade: f32` (padrão 1.0), `liga_a: Option<u64>`, `liga_b: Option<u64>` (id da forma presa em cada ponta), todos com serde default.
`texto` vale para qualquer forma de caixa. `quadro.rs` ganha: `ligar(id_da_seta)` (prende as pontas que caem sobre uma forma),
pontas presas recalculadas na borda da forma após mover/redimensionar, `apagar_sel` solta as ligações órfãs,
`subir(frente)`/`descer(fundo)` para a ordem. Serialização: campo desconhecido ou ausente nunca derruba a página.
### Acréscimo em B
`stroke_poly(pts, fechado, largura, cor, traco: u8 /*0 contínuo, 1 tracejado, 2 pontilhado*/)`.
