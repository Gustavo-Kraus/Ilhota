//! Efeitos em HLSL: compilar, os prontos (dentro do exe) e o desenho de um deles.

use std::path::PathBuf;

use windows::core::{s, PCSTR};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
use windows::Win32::Graphics::Direct3D11::*;

use super::modelo::{self, Ajuste, Papel, Propriedade, Tipo, TipoProp, Valor};
use super::motor::{Fonte, Quadro};

const COMUM: &str = include_str!("efeitos/comum.hlsl");
/// (id, fonte) dos prontos.
const PRONTOS: [(&str, &str); 10] = [
    ("chuva", include_str!("efeitos/chuva.hlsl")),
    ("aurora", include_str!("efeitos/aurora.hlsl")),
    ("neve", include_str!("efeitos/neve.hlsl")),
    ("estrelas", include_str!("efeitos/estrelas.hlsl")),
    ("ondas", include_str!("efeitos/ondas.hlsl")),
    ("vagalumes", include_str!("efeitos/vagalumes.hlsl")),
    ("nebulosa", include_str!("efeitos/nebulosa.hlsl")),
    ("grade", include_str!("efeitos/grade.hlsl")),
    ("fumaca", include_str!("efeitos/fumaca.hlsl")),
    ("relevo", include_str!("efeitos/relevo.hlsl")),
];
const MAX_PROPS: usize = 16;

fn bytes(b: &ID3DBlob) -> &[u8] {
    unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()) }
}

fn compilar_como(fonte: &str, entrada: PCSTR, alvo: PCSTR) -> Result<Vec<u8>, String> {
    let (mut cod, mut erros) = (None, None);
    // sem tratador de include: o D3DCompile recusa qualquer #include que escape da checagem de `compilar`
    let r = unsafe { D3DCompile(fonte.as_ptr() as _, fonte.len(), s!("efeito.hlsl"), None, None, entrada, alvo, 0, 0, &mut cod, Some(&mut erros)) };
    match (r, cod) {
        (Ok(()), Some(c)) => Ok(bytes(&c).to_vec()),
        (r, _) => Err(erros.map(|e| sem_pasta(&String::from_utf8_lossy(bytes(&e)))).unwrap_or_else(|| format!("{r:?}"))),
    }
}

/// O compilador cola a pasta atual na frente do nome do arquivo; a pessoa só precisa da linha.
fn sem_pasta(erros: &str) -> String {
    let linhas = erros.trim_end_matches(['\0', '\n']).lines();
    linhas.map(|l| l.find("efeito.hlsl(").map_or(l, |i| &l[i..])).collect::<Vec<_>>().join("\n")
}

/// Compila o `main` de um efeito (`ps_5_0`), com o `comum.hlsl` colado antes. O erro cita a linha do arquivo da pessoa.
pub fn compilar(fonte: &str) -> Result<Vec<u8>, String> {
    let fonte = fonte.trim_start_matches('\u{feff}');
    if let Some(n) = fonte.lines().position(|l| l.trim_start().strip_prefix('#').is_some_and(|r| r.trim_start().starts_with("include"))) {
        return Err(format!("efeito.hlsl({},1): #include não é permitido", n + 1));
    }
    compilar_como(&format!("{COMUM}\n#line 1\n{fonte}"), s!("main"), s!("ps_5_0"))
}

/// O triângulo de tela cheia, igual para todos.
pub fn compilar_vertices() -> Result<Vec<u8>, String> {
    compilar_como(COMUM, s!("vs"), s!("vs_5_0"))
}

fn prop(id: &str, nome: &str, tipo: TipoProp, padrao: Valor) -> Propriedade {
    Propriedade { id: id.into(), nome: nome.into(), tipo, padrao }
}

fn cor(id: &str, nome: &str, padrao: [f32; 3]) -> Propriedade {
    prop(id, nome, TipoProp::Cor, Valor::Cor(padrao))
}

fn barra(id: &str, nome: &str, min: f32, max: f32, padrao: f32) -> Propriedade {
    prop(id, nome, TipoProp::Deslizante { min, max, passo: 0.05 }, Valor::Numero(padrao))
}

/// Os papéis que vêm dentro do exe. A ordem das propriedades é a dos `prop[n]` do `.hlsl`.
pub fn embutidos() -> Vec<Papel> {
    let papel = |id: &str, titulo: &str, propriedades| Papel {
        id: id.into(),
        titulo: titulo.into(),
        tipo: Tipo::Efeito,
        arquivo: PathBuf::from(format!("embutido:{id}.hlsl")),
        autor: "Ilhota".into(),
        licenca: String::new(),
        origem: String::new(),
        propriedades,
    };
    vec![
        papel("chuva", "Chuva no vidro", vec![cor("cor", "Cor das luzes", [0.2, 0.75, 0.85]), barra("chuva", "Quantidade de chuva", 0.0, 1.0, 0.65), barra("embacado", "Vidro embaçado", 0.0, 1.0, 0.6)]),
        papel(
            "aurora",
            "Aurora",
            vec![cor("cor-baixo", "Cor de baixo", [0.15, 0.95, 0.55]), cor("cor-alto", "Cor do alto", [0.45, 0.25, 0.85]), barra("intensidade", "Intensidade", 0.2, 2.0, 1.0), prop("estrelas", "Estrelas", TipoProp::Chave, Valor::Chave(true))],
        ),
        papel("neve", "Neve", vec![cor("ceu", "Cor do céu", [0.07, 0.12, 0.26]), barra("quantidade", "Quantidade de neve", 0.0, 1.0, 0.7), barra("vento", "Vento", -1.0, 1.0, 0.25)]),
        papel("estrelas", "Viagem pelas estrelas", vec![cor("cor", "Cor da poeira", [0.35, 0.4, 0.95]), barra("quantidade", "Quantidade de estrelas", 0.2, 1.0, 0.7), barra("brilho", "Brilho", 0.3, 1.5, 1.0)]),
        papel("ondas", "Ondas ao entardecer", vec![cor("cor", "Cor do entardecer", [0.95, 0.45, 0.35]), barra("altura", "Altura das ondas", 0.2, 2.0, 1.0), prop("sol", "Sol", TipoProp::Chave, Valor::Chave(true))]),
        papel("vagalumes", "Vagalumes", vec![cor("cor", "Cor da luz", [0.78, 0.95, 0.3]), barra("quantidade", "Quantidade", 0.0, 1.0, 0.55), barra("vento", "Vento no capim", 0.0, 1.0, 0.5)]),
        papel("nebulosa", "Nebulosa", vec![cor("cor", "Cor do gás", [0.9, 0.22, 0.55]), barra("densidade", "Densidade", 0.0, 1.0, 0.55), prop("estrelas", "Estrelas", TipoProp::Chave, Valor::Chave(true))]),
        papel("grade", "Horizonte neon", vec![cor("cor", "Cor da grade", [0.95, 0.15, 0.7]), cor("sol", "Cor do sol", [1.0, 0.45, 0.25]), prop("montanhas", "Montanhas", TipoProp::Chave, Valor::Chave(true))]),
        papel("fumaca", "Fumaça de seda", vec![cor("cor", "Primeira cor", [0.1, 0.65, 0.9]), cor("cor2", "Segunda cor", [0.85, 0.2, 0.65]), barra("intensidade", "Intensidade", 0.3, 1.8, 1.0)]),
        papel("relevo", "Curvas de nível", vec![cor("cor", "Cor das linhas", [0.2, 0.75, 0.7]), barra("curvas", "Quantidade de curvas", 8.0, 40.0, 22.0), prop("sombreado", "Sombreado", TipoProp::Chave, Valor::Chave(true))]),
    ]
}

/// Pronto de dentro do exe; senão, a pasta do papel.
pub fn papel(id: &str) -> Result<Papel, String> {
    if let Some(p) = embutidos().into_iter().find(|p| p.id == id) {
        return Ok(p);
    }
    if !modelo::id_ok(id) {
        return Err("nome de papel inválido".into());
    }
    modelo::ler_papel(&modelo::pasta().join(id))
}

fn fonte_de(p: &Papel) -> Result<String, String> {
    if let Some(nome) = p.arquivo.to_str().and_then(|a| a.strip_prefix("embutido:")) {
        return PRONTOS.iter().find(|(id, _)| nome.strip_suffix(".hlsl") == Some(id)).map(|(_, f)| f.to_string()).ok_or_else(|| "efeito pronto desconhecido".into());
    }
    std::fs::read_to_string(&p.arquivo).map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { "arquivo não encontrado".into() } else { e.to_string() })
}

/// Os `prop[n]` do efeito: o que a pessoa mudou, se for do tipo certo; senão o padrão do papel.
fn valores(props: &[Propriedade], a: &Ajuste) -> [[f32; 4]; MAX_PROPS] {
    let mut v = [[0.0; 4]; MAX_PROPS];
    for (destino, p) in v.iter_mut().zip(props) {
        let valor = a.valores.get(&p.id).filter(|x| std::mem::discriminant(*x) == std::mem::discriminant(&p.padrao)).unwrap_or(&p.padrao);
        *destino = match *valor {
            Valor::Chave(b) => [b as u8 as f32, 0.0, 0.0, 0.0],
            Valor::Cor([r, g, b]) => [r, g, b, 1.0],
            Valor::Numero(n) => match p.tipo {
                TipoProp::Deslizante { min, max, .. } if min <= max => [n.clamp(min, max), 0.0, 0.0, 0.0],
                _ => [n, 0.0, 0.0, 0.0],
            },
            Valor::Opcao(i) => [i as f32, 0.0, 0.0, 0.0],
        };
    }
    v
}

/// Um par de sombreadores e os dois buffers (`b0` e `b1`), pronto para desenhar um triângulo de tela cheia.
pub struct Sombreador {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    b0: ID3D11Buffer,
    b1: ID3D11Buffer,
}

impl Sombreador {
    pub fn novo(dev: &ID3D11Device, fonte: &str) -> Result<Self, String> {
        let (cvs, cps) = (compilar_vertices()?, compilar(fonte)?);
        let buffer = |tamanho: usize| unsafe {
            let d = D3D11_BUFFER_DESC { ByteWidth: tamanho as u32, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
            let mut b = None;
            dev.CreateBuffer(&d, None, Some(&mut b)).map(|()| b.unwrap())
        };
        let r = || -> windows::core::Result<Self> {
            let (mut vs, mut ps) = (None, None);
            unsafe {
                dev.CreateVertexShader(&cvs, None, Some(&mut vs))?;
                dev.CreatePixelShader(&cps, None, Some(&mut ps))?;
            }
            Ok(Self { vs: vs.unwrap(), ps: ps.unwrap(), b0: buffer(16)?, b1: buffer(MAX_PROPS * 16)? })
        };
        r().map_err(|e| e.to_string())
    }

    /// Desenha em `alvo` (de tamanho `tam`). Deixa o `alvo` ligado: recursos de entrada se ligam depois.
    pub fn desenhar(&self, ctx: &ID3D11DeviceContext, alvo: &ID3D11RenderTargetView, tam: (u32, u32), t: f32, props: &[[f32; 4]; MAX_PROPS], antes: impl FnOnce()) {
        let b0 = [t, tam.0 as f32, tam.1 as f32, 0.0];
        unsafe {
            ctx.UpdateSubresource(&self.b0, 0, None, b0.as_ptr() as _, 0, 0);
            ctx.UpdateSubresource(&self.b1, 0, None, props.as_ptr() as _, 0, 0);
            ctx.OMSetRenderTargets(Some(&[Some(alvo.clone())]), None);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: tam.0 as f32, Height: tam.1 as f32, MaxDepth: 1.0, ..Default::default() }]));
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.b0.clone()), Some(self.b1.clone())]));
            antes();
            ctx.Draw(3, 0);
        }
    }
}

pub struct Efeito {
    sombra: Sombreador,
    props: Vec<Propriedade>,
}

impl Efeito {
    pub fn abrir(dev: &ID3D11Device, p: &Papel) -> Result<Self, String> {
        Ok(Self { sombra: Sombreador::novo(dev, &fonte_de(p)?)?, props: p.propriedades.clone() })
    }
}

impl Fonte for Efeito {
    fn quadro(&mut self, c: &Quadro) -> windows::core::Result<bool> {
        self.sombra.desenhar(c.ctx, c.alvo, c.tam, c.t, &valores(&self.props, c.ajuste), || {});
        Ok(true)
    }
    // o efeito só anda quando o motor avança o tempo, e não tem som
    fn pausar(&mut self, _: bool) {}
    fn volume(&mut self, _: f32) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;

    #[test]
    fn efeitos_compilam() {
        compilar_vertices().unwrap();
        for (id, fonte) in PRONTOS.iter().copied().chain([("final", include_str!("efeitos/final.hlsl")), ("midia", include_str!("efeitos/midia.hlsl"))]) {
            compilar(fonte).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        for p in embutidos() {
            assert!(fonte_de(&p).is_ok() && modelo::id_ok(&p.id) && (2..=4).contains(&p.propriedades.len()), "{}", p.id);
            assert!(p.propriedades.iter().any(|x| x.tipo == TipoProp::Cor), "{}", p.id);
        }
        assert_eq!((embutidos().len(), PRONTOS.len()), (10, 10));
    }

    #[test]
    fn erro_mostra_a_linha_da_pessoa() {
        let e = compilar("float4 main(float4 p : SV_Position) : SV_Target {\n    float a = 1;\n    return nada;\n}\n").unwrap_err();
        assert!(e.starts_with("efeito.hlsl(3,"), "{e}");
    }

    #[test]
    fn include_e_recusado() {
        let e = compilar("\n  #  include \"x.hlsl\"\nfloat4 main() : SV_Target { return 0; }").unwrap_err();
        assert!(e.contains("(2,") && e.contains("#include"), "{e}");
    }

    #[test]
    fn efeito_desenha() {
        for p in embutidos() {
            let v = crate::papel::motor::foto(&p, 64, 64, 1.0, D3D_DRIVER_TYPE_WARP).unwrap();
            let mut vezes = std::collections::HashMap::new();
            v.chunks_exact(4).for_each(|c| *vezes.entry(<[u8; 4]>::try_from(c).unwrap()).or_insert(0) += 1);
            let mais = vezes.values().max().unwrap();
            assert!(v.len() == 64 * 64 * 4 && *mais < 64 * 64 * 95 / 100, "{}: {mais} pontos iguais", p.id);
        }
    }

    #[test]
    fn volta_do_tempo_nao_aparece() {
        // chuva, aurora e neve são anteriores a esta regra
        for p in embutidos().into_iter().skip(3) {
            let f = |t| crate::papel::motor::foto(&p, 96, 54, t, D3D_DRIVER_TYPE_WARP).unwrap();
            let difere = f(0.0).iter().zip(f(21_600.0)).filter(|(a, b)| a.abs_diff(*b) > 8).count();
            assert!(difere < 96 * 54 / 100, "{}: {difere} bytes diferentes", p.id);
        }
    }

    #[test]
    fn valores_usam_o_padrao_quando_nao_servem() {
        let p = &embutidos()[0];
        let mut a = Ajuste::default();
        a.valores.insert("cor".into(), Valor::Numero(3.0)); // tipo errado
        a.valores.insert("chuva".into(), Valor::Numero(9.0)); // fora da faixa
        let v = valores(&p.propriedades, &a);
        assert_eq!((v[0], v[1][0], v[2][0]), ([0.2, 0.75, 0.85, 1.0], 1.0, 0.6));
    }
}
