//! Tipos do papel de parede e leitura/gravação de `papel.json` e `estado.json`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf, Prefix};

use serde::{Deserialize, Deserializer, Serialize};

use crate::render::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tipo {
    Efeito,
    Video,
    Imagem,
    Gif,
}

// com etiqueta de propósito: sem ela `Opcao(3)` voltaria como `Numero(3.0)`
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Valor {
    Chave(bool),
    Cor([f32; 3]),
    Numero(f32),
    Opcao(u32),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TipoProp {
    Chave,
    Cor,
    Deslizante { min: f32, max: f32, passo: f32 },
    Opcoes(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Propriedade {
    pub id: String,
    pub nome: String,
    pub tipo: TipoProp,
    pub padrao: Valor,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Papel {
    /// Nome da pasta do papel (o que estiver no arquivo é ignorado).
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub titulo: String,
    pub tipo: Tipo,
    /// Caminho completo depois de `ler_papel`; nos efeitos prontos, `embutido:<nome>.hlsl`.
    pub arquivo: PathBuf,
    #[serde(default)]
    pub autor: String,
    #[serde(default)]
    pub licenca: String,
    #[serde(default)]
    pub origem: String,
    #[serde(default)]
    pub propriedades: Vec<Propriedade>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Alinhamento {
    #[default]
    Cobrir,
    Ajustar,
    Esticar,
    Centralizar,
    /// `zoom` sobre o tamanho de "cobrir"; `x`/`y` deslocam o centro em frações da tela.
    Livre { zoom: f32, x: f32, y: f32 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ajuste {
    pub velocidade: f32,
    pub volume: f32,
    pub alinhamento: Alinhamento,
    pub inverter: bool,
    pub brilho: f32,
    pub contraste: f32,
    pub saturacao: f32,
    pub matiz: f32,
    pub movimento: bool,
    pub valores: BTreeMap<String, Valor>,
}

impl Default for Ajuste {
    fn default() -> Self {
        Self { velocidade: 1.0, volume: 0.5, alinhamento: Alinhamento::Cobrir, inverter: false, brilho: 1.0, contraste: 1.0, saturacao: 1.0, matiz: 0.0, movimento: false, valores: BTreeMap::new() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Estado {
    pub ligado: bool,
    /// Caminho estável do monitor (`monitorDevicePath`) → id do papel.
    pub monitores: BTreeMap<String, String>,
    pub ajustes: BTreeMap<String, Ajuste>,
    pub geral: Geral,
    pub regras: Regras,
    /// Papéis marcados depois de derrubar o motor.
    pub problemas: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Geral {
    #[serde(deserialize_with = "ler_fps")]
    pub fps: u32,
    pub escala: f32,
    pub suavizar: bool,
    pub volume: f32,
    pub mudo: bool,
    pub com_a_ilha: bool,
    pub reabrir: bool,
    pub prioridade_baixa: bool,
    pub pausado: bool,
}

impl Default for Geral {
    fn default() -> Self {
        Self { fps: 30, escala: 1.0, suavizar: true, volume: 0.5, mudo: false, com_a_ilha: true, reabrir: true, prioridade_baixa: true, pausado: false }
    }
}

/// Aceita qualquer número: um `fps` torto não pode zerar o resto do estado.
fn ler_fps<'de, D: Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    Ok(f64::deserialize(d)?.clamp(15.0, 240.0) as u32)
}

/// O que fazer numa situação. A ordem importa: a maior vence.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Acao {
    Continuar,
    Silenciar,
    Pausar,
    Parar,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Regras {
    pub foco: Acao,
    pub maximizado: Acao,
    pub tela_cheia: Acao,
    pub audio: Acao,
    pub tela_apagada: Acao,
    pub bateria: Acao,
}

impl Default for Regras {
    fn default() -> Self {
        use Acao::*;
        Self { foco: Continuar, maximizado: Pausar, tela_cheia: Pausar, audio: Continuar, tela_apagada: Parar, bateria: Pausar }
    }
}

/// Puxa para a faixa (infinito vai para a ponta); NaN vira o padrão.
fn faixa(v: &mut f32, min: f32, max: f32, padrao: f32) {
    *v = if v.is_nan() { padrao } else { v.clamp(min, max) };
}

/// Vale na leitura e na gravação: NaN viraria `null` no JSON e estragaria o arquivo.
fn corrigir(e: &mut Estado) {
    e.monitores.retain(|_, id| id_ok(id));
    e.ajustes.retain(|id, _| id_ok(id));
    e.problemas.retain(|id| id_ok(id));
    let g = &mut e.geral;
    g.fps = g.fps.clamp(15, 240);
    faixa(&mut g.escala, 0.25, 1.0, 1.0);
    faixa(&mut g.volume, 0.0, 1.0, 0.5);
    for a in e.ajustes.values_mut() {
        faixa(&mut a.velocidade, 0.1, 4.0, 1.0);
        faixa(&mut a.volume, 0.0, 1.0, 0.5);
        faixa(&mut a.brilho, 0.0, 2.0, 1.0);
        faixa(&mut a.contraste, 0.0, 2.0, 1.0);
        faixa(&mut a.saturacao, 0.0, 2.0, 1.0);
        faixa(&mut a.matiz, -180.0, 180.0, 0.0);
        if let Alinhamento::Livre { zoom, x, y } = &mut a.alinhamento {
            faixa(zoom, 0.1, 10.0, 1.0);
            faixa(x, -1.0, 1.0, 0.0);
            faixa(y, -1.0, 1.0, 0.0);
        }
        // o padrão de uma propriedade mora no papel: valor inválido é só descartado
        a.valores.retain(|_, v| match v {
            Valor::Numero(n) => n.is_finite(),
            Valor::Cor(c) => {
                c.iter_mut().for_each(|n| *n = n.clamp(0.0, 1.0));
                c.iter().all(|n| !n.is_nan())
            }
            _ => true,
        });
    }
}

pub fn pasta() -> PathBuf {
    crate::platform::config_dir().join("papeis")
}

/// Editores do Windows gravam UTF-8 com BOM, que o serde_json recusa.
pub(super) fn sem_bom(b: &[u8]) -> &[u8] {
    b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b)
}

/// Nunca falha: sem arquivo (ou ilegível) é o padrão; o estragado fica em `estado.json.ruim`.
#[cfg(test)]
pub fn ler_estado(dir: &Path) -> Estado {
    tentar_ler_estado(dir).unwrap_or_else(|erro| {
        crate::log(&format!("papel: não consegui ler estado.json ({erro})"));
        Estado::default()
    })
}

/// Como `ler_estado`, mas uma leitura que falhou (arquivo preso por instantes) é erro:
/// o motor fica com o que tinha e tenta de novo, em vez de desligar tudo.
pub fn tentar_ler_estado(dir: &Path) -> io::Result<Estado> {
    let caminho = dir.join("estado.json");
    let bytes = match fs::read(&caminho) {
        Ok(b) => b,
        Err(erro) if erro.kind() == io::ErrorKind::NotFound => return Ok(Estado::default()),
        Err(erro) => return Err(erro),
    };
    let mut e = serde_json::from_slice(sem_bom(&bytes)).unwrap_or_else(|erro| {
        crate::log(&format!("papel: estado.json ilegível ({erro}); guardado em estado.json.ruim"));
        let _ = fs::rename(&caminho, dir.join("estado.json.ruim"));
        Estado::default()
    });
    corrigir(&mut e);
    Ok(e)
}

pub fn gravar_estado(dir: &Path, e: &Estado) -> io::Result<()> {
    let mut e = e.clone();
    corrigir(&mut e);
    gravar_atomico(dir, "estado.json", &serde_json::to_vec_pretty(&e)?)
}

/// Arquivo temporário e troca: quem lê nunca vê metade.
pub fn gravar_atomico(dir: &Path, nome: &str, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{nome}.tmp"));
    let r = fs::File::create(&tmp)
        .and_then(|mut f| {
            f.write_all(bytes)?;
            f.sync_all() // sem isso, desligar logo depois pode deixar o arquivo vazio
        })
        .and_then(|()| fs::rename(&tmp, dir.join(nome)));
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r
}

/// Lê `dir/papel.json`. Não exige que a mídia exista: a galeria mostra "arquivo não encontrado".
pub fn ler_papel(dir: &Path) -> Result<Papel, String> {
    let id = dir.file_name().and_then(|n| n.to_str()).filter(|n| id_ok(n)).ok_or("nome de pasta inválido")?;
    let bytes = fs::read(dir.join("papel.json")).map_err(|e| format!("papel.json: {e}"))?;
    let mut p: Papel = serde_json::from_slice(sem_bom(&bytes)).map_err(|e| format!("papel.json: {e}"))?;
    p.id = id.to_string();
    if p.titulo.is_empty() {
        p.titulo = p.id.clone();
    }
    let texto = p.arquivo.to_string_lossy().to_ascii_lowercase();
    let permitido = if texto.starts_with("embutido:") {
        false
    } else if p.origem.starts_with("steam:") {
        // vídeo da pessoa, fora da pasta: só disco local (nada de \\servidor)
        p.arquivo.is_absolute() && matches!(p.arquivo.components().next(), Some(Component::Prefix(x)) if matches!(x.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
    } else {
        !texto.is_empty() && !texto.contains(':') && p.arquivo.components().all(|c| matches!(c, Component::Normal(_)))
    };
    // "con.mp4" ou "nul" abririam o aparelho, não um arquivo
    let de_aparelho = p.arquivo.components().any(|c| matches!(c, Component::Normal(n) if aparelho(n.to_string_lossy().split('.').next().unwrap_or("").trim_end())));
    if !permitido || de_aparelho {
        return Err(format!("caminho de arquivo não permitido: {}", p.arquivo.display()));
    }
    p.arquivo = dir.join(&p.arquivo);
    for prop in &mut p.propriedades {
        match (&prop.tipo, &mut prop.padrao) {
            (TipoProp::Chave, Valor::Chave(_)) => {}
            (TipoProp::Cor, Valor::Cor(c)) => c.iter_mut().for_each(|n| *n = n.clamp(0.0, 1.0)),
            (TipoProp::Deslizante { min, max, .. }, Valor::Numero(n)) if min <= max => *n = n.clamp(*min, *max),
            (TipoProp::Opcoes(o), Valor::Opcao(i)) if (*i as usize) < o.len() => {}
            _ => return Err(format!("propriedade \"{}\": padrão não combina com o tipo", prop.id)),
        }
    }
    Ok(p)
}

/// `[a-z0-9-]{1,64}`, fora os nomes de aparelho do Windows (vira nome de pasta).
pub fn id_ok(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !aparelho(id)
}

fn aparelho(nome: &str) -> bool {
    let n = nome.to_ascii_lowercase();
    matches!(n.as_str(), "con" | "prn" | "aux" | "nul") || (n.len() == 4 && (n.starts_with("com") || n.starts_with("lpt")) && n.ends_with(|c: char| c.is_ascii_digit()))
}

/// Onde a mídia é desenhada na tela (pode sobrar para fora dela).
pub fn encaixe(tela: (f32, f32), midia: (f32, f32), a: &Alinhamento) -> Rect {
    let ((tw, th), (mw, mh)) = (tela, midia);
    if mw <= 0.0 || mh <= 0.0 {
        return Rect::new(0.0, 0.0, tw, th);
    }
    let cobrir = (tw / mw).max(th / mh);
    let (w, h, x, y) = match *a {
        Alinhamento::Cobrir => (mw * cobrir, mh * cobrir, 0.0, 0.0),
        Alinhamento::Ajustar => {
            let e = (tw / mw).min(th / mh);
            (mw * e, mh * e, 0.0, 0.0)
        }
        Alinhamento::Esticar => (tw, th, 0.0, 0.0),
        Alinhamento::Centralizar => (mw, mh, 0.0, 0.0),
        Alinhamento::Livre { zoom, x, y } => (mw * cobrir * zoom, mh * cobrir * zoom, x, y),
    };
    Rect::new((tw - w) / 2.0 + x * tw, (th - h) / 2.0 + y * th, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pasta temporária limpa; o nome serve de id do papel.
    fn pasta_de(nome: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ilhota-papel-{}", std::process::id())).join(nome);
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn estado_cheio() -> Estado {
        let mut valores = BTreeMap::new();
        for (k, v) in [("a", Valor::Chave(true)), ("b", Valor::Cor([0.1, 0.5, 1.0])), ("c", Valor::Numero(3.0)), ("d", Valor::Opcao(3))] {
            valores.insert(k.to_string(), v);
        }
        let ajuste = Ajuste { alinhamento: Alinhamento::Livre { zoom: 2.0, x: 0.1, y: -0.2 }, matiz: 30.0, valores, ..Default::default() };
        Estado {
            ligado: true,
            monitores: BTreeMap::from([("\\\\?\\DISPLAY#A".to_string(), "chuva".to_string())]),
            ajustes: BTreeMap::from([("chuva".to_string(), ajuste)]),
            geral: Geral { fps: 60, pausado: true, ..Default::default() },
            regras: Regras { bateria: Acao::Parar, ..Default::default() },
            problemas: BTreeSet::from(["ruim".to_string()]),
        }
    }

    #[test]
    fn estado_ida_e_volta() {
        let d = pasta_de("ida");
        assert_eq!(ler_estado(&d), Estado::default());
        let e = estado_cheio();
        gravar_estado(&d, &e).unwrap();
        gravar_estado(&d, &e).unwrap(); // por cima de um que já existe
        assert_eq!(ler_estado(&d), e);
        assert!(!d.join("estado.json.tmp").exists());
    }

    #[test]
    fn leitura_que_falha_nao_vira_padrao() {
        let d = pasta_de("preso");
        assert_eq!(tentar_ler_estado(&d).unwrap(), Estado::default()); // sem arquivo
        fs::create_dir(d.join("estado.json")).unwrap(); // existe, mas não dá para ler
        assert!(tentar_ler_estado(&d).is_err());
    }

    #[test]
    fn estado_cortado_vira_padrao_e_guarda_o_ruim() {
        let d = pasta_de("cortado");
        fs::write(d.join("estado.json"), "{\"ligado\": tr").unwrap();
        assert_eq!(ler_estado(&d), Estado::default());
        assert!(d.join("estado.json.ruim").exists());
        assert!(!d.join("estado.json").exists());
    }

    #[test]
    fn campos_desconhecidos_e_ausentes() {
        let d = pasta_de("futuro");
        fs::write(d.join("estado.json"), r#"{"ligado":true,"novidade":1,"geral":{"fps":24},"regras":{"foco":"pausar"}}"#).unwrap();
        let e = ler_estado(&d);
        assert!(e.ligado);
        assert_eq!(e.geral, Geral { fps: 24, ..Default::default() });
        assert_eq!(e.regras, Regras { foco: Acao::Pausar, ..Default::default() });
    }

    #[test]
    fn faixas_sao_corrigidas() {
        let d = pasta_de("faixas");
        fs::write(d.join("estado.json"), r#"{"geral":{"fps":0,"escala":9},"ajustes":{"a":{"matiz":-999,"brilho":5}}}"#).unwrap();
        let e = ler_estado(&d);
        assert_eq!((e.geral.fps, e.geral.escala, e.ajustes["a"].matiz, e.ajustes["a"].brilho), (15, 1.0, -180.0, 2.0));
        // NaN viraria null no JSON e estragaria o arquivo
        let mut e = estado_cheio();
        let a = e.ajustes.get_mut("chuva").unwrap();
        a.velocidade = f32::NAN;
        a.alinhamento = Alinhamento::Livre { zoom: f32::NAN, x: f32::INFINITY, y: 0.0 };
        a.valores.insert("c".into(), Valor::Numero(f32::NAN));
        e.geral.volume = f32::NAN;
        gravar_estado(&d, &e).unwrap();
        let e = ler_estado(&d);
        let a = &e.ajustes["chuva"];
        assert_eq!((a.velocidade, e.geral.volume), (1.0, 0.5));
        assert_eq!(a.alinhamento, Alinhamento::Livre { zoom: 1.0, x: 1.0, y: 0.0 }); // infinito vai para a ponta da faixa
        assert!(!a.valores.contains_key("c"));
        assert!(!d.join("estado.json.ruim").exists());
    }

    #[test]
    fn fps_esquisito_nao_apaga_o_resto() {
        let d = pasta_de("fps");
        for (fps, vira) in [("-1", 15), ("24.5", 24), ("1e39", 240)] {
            fs::write(d.join("estado.json"), format!(r#"{{"ligado":true,"geral":{{"fps":{fps},"mudo":true}}}}"#)).unwrap();
            let e = ler_estado(&d);
            assert_eq!((e.ligado, e.geral.mudo, e.geral.fps), (true, true, vira), "{fps}");
        }
    }

    #[test]
    fn ids_ruins_saem_do_estado() {
        let d = pasta_de("ids");
        fs::write(d.join("estado.json"), r#"{"monitores":{"a":"../../x","b":"chuva"},"ajustes":{"../../x":{},"chuva":{}},"problemas":["../../x","chuva"]}"#).unwrap();
        let e = ler_estado(&d);
        assert_eq!(e.monitores, BTreeMap::from([("b".to_string(), "chuva".to_string())]));
        assert_eq!(e.ajustes.keys().collect::<Vec<_>>(), ["chuva"]);
        assert_eq!(e.problemas, BTreeSet::from(["chuva".to_string()]));
    }

    #[test]
    fn bom_e_cores() {
        let d = pasta_de("bom");
        fs::write(d.join("estado.json"), "\u{feff}{\"ligado\":true,\"ajustes\":{\"a\":{\"brilho\":1e39,\"valores\":{\"c\":{\"cor\":[-1,2,1e39]}}}}}").unwrap();
        let e = ler_estado(&d);
        assert!(e.ligado);
        assert_eq!((e.ajustes["a"].brilho, e.ajustes["a"].valores["c"]), (2.0, Valor::Cor([0.0, 1.0, 1.0])));
        fs::write(d.join("papel.json"), "\u{feff}{\"tipo\":\"efeito\",\"arquivo\":\"e.hlsl\",\"propriedades\":[{\"id\":\"c\",\"nome\":\"C\",\"tipo\":\"cor\",\"padrao\":{\"cor\":[-1,0.5,9]}}]}").unwrap();
        assert_eq!(ler_papel(&d).unwrap().propriedades[0].padrao, Valor::Cor([0.0, 0.5, 1.0]));
    }

    fn papel(dir: &Path, arquivo: &str, origem: &str) -> Result<Papel, String> {
        let j = serde_json::json!({"tipo": "video", "arquivo": arquivo, "origem": origem});
        fs::write(dir.join("papel.json"), j.to_string()).unwrap();
        ler_papel(dir)
    }

    #[test]
    fn arquivo_nao_sai_da_pasta() {
        let d = pasta_de("meu-video");
        let p = papel(&d, "a.mp4", "").unwrap();
        assert_eq!((p.id.as_str(), p.titulo.as_str(), p.arquivo), ("meu-video", "meu-video", d.join("a.mp4")));
        for ruim in ["../x.mp4", "C:\\x.mp4", "\\x.mp4", "C:x.mp4", "a.mp4:fluxo", "nul", "con.mp4", "sub/COM1.mp4", "", "embutido:chuva.hlsl"] {
            assert!(papel(&d, ruim, "").is_err(), "{ruim}");
        }
        assert_eq!(papel(&d, "D:\\Steam\\v.mp4", "steam:123").unwrap().arquivo, PathBuf::from("D:\\Steam\\v.mp4"));
        for ruim in ["v.mp4", "\\\\servidor\\pasta\\v.mp4", "embutido:chuva.hlsl"] {
            assert!(papel(&d, ruim, "steam:123").is_err(), "{ruim}");
        }
    }

    #[test]
    fn propriedades_do_papel() {
        let d = pasta_de("efeito");
        let ler = |props: &str| {
            fs::write(d.join("papel.json"), format!(r#"{{"tipo":"efeito","arquivo":"e.hlsl","propriedades":[{props}]}}"#)).unwrap();
            ler_papel(&d)
        };
        let p = ler(r#"{"id":"v","nome":"V","tipo":{"deslizante":{"min":0,"max":2,"passo":0.1}},"padrao":{"numero":9}}"#).unwrap();
        assert_eq!(p.propriedades[0].padrao, Valor::Numero(2.0));
        assert!(ler(r#"{"id":"c","nome":"C","tipo":"cor","padrao":{"chave":true}}"#).is_err());
        assert!(ler(r#"{"id":"o","nome":"O","tipo":{"opcoes":["a"]},"padrao":{"opcao":1}}"#).is_err());
    }

    #[test]
    fn ids_ruins() {
        for ruim in ["", "a/b", "CON", "con", "com1", "a.b", &"a".repeat(65)] {
            assert!(!id_ok(ruim), "{ruim}");
        }
        for bom in ["chuva-2", "console", &"a".repeat(64)] {
            assert!(id_ok(bom), "{bom}");
        }
    }

    #[test]
    fn encaixe_cobrir() {
        assert_eq!(encaixe((1920.0, 1080.0), (1000.0, 1000.0), &Alinhamento::Cobrir), Rect::new(0.0, -420.0, 1920.0, 1920.0));
    }

    #[test]
    fn encaixe_ajustar() {
        assert_eq!(encaixe((1920.0, 1080.0), (1000.0, 1000.0), &Alinhamento::Ajustar), Rect::new(420.0, 0.0, 1080.0, 1080.0));
    }

    #[test]
    fn encaixe_outros() {
        let (t, m) = ((1920.0, 1080.0), (960.0, 540.0));
        assert_eq!(encaixe(t, m, &Alinhamento::Esticar), Rect::new(0.0, 0.0, 1920.0, 1080.0));
        assert_eq!(encaixe(t, m, &Alinhamento::Centralizar), Rect::new(480.0, 270.0, 960.0, 540.0));
        assert_eq!(encaixe(t, m, &Alinhamento::Livre { zoom: 0.5, x: 0.25, y: 0.0 }), Rect::new(960.0, 270.0, 960.0, 540.0));
        // mídia ainda sem tamanho: a tela toda, sem dividir por zero
        assert_eq!(encaixe(t, (0.0, 0.0), &Alinhamento::Cobrir), Rect::new(0.0, 0.0, 1920.0, 1080.0));
    }
}
