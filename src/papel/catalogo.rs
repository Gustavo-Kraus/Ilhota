//! Catálogo de papéis: lista assinada, última cópia boa em disco e instalação com SHA-256 conferido.

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::modelo::{self, Papel, Tipo};

/// Chave do catálogo (própria, não a dos releases). Vazia até o repositório existir.
pub const CHAVE_CATALOGO_HEX: &str = "";
const BASE: &str = "https://github.com/Gustavo-Kraus/Ilhota-papeis/releases/download/catalogo/";
const MAX_BYTES: u64 = 300 * 1024 * 1024;
const SEM_AR: &str = "O catálogo ainda não está no ar.";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub titulo: String,
    pub tipo: Tipo,
    pub autor: String,
    pub licenca: String,
    pub origem: String,
    pub url: String,
    pub bytes: u64,
    pub sha256: String,
    pub previa: String,
}

/// Nome do arquivo de um endereço do nosso release; qualquer outra forma é recusada.
fn nome_no_release(url: &str) -> Option<&str> {
    let n = url.strip_prefix(BASE)?;
    let simples = !n.starts_with('.') && !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    simples.then_some(n)
}

/// Extensão aceita para o tipo. Efeito não vem de fora: seria HLSL remoto.
fn extensao(tipo: Tipo, nome: &str) -> Option<String> {
    let e = nome.rsplit_once('.')?.1.to_ascii_lowercase();
    let aceitas: &[&str] = match tipo {
        Tipo::Video => &["mp4"],
        Tipo::Imagem => &["jpg", "jpeg", "png"],
        Tipo::Gif => &["gif"],
        Tipo::Efeito => &[],
    };
    aceitas.contains(&e.as_str()).then_some(e)
}

fn conferir(i: &Item) -> Result<(), String> {
    let ok = modelo::id_ok(&i.id)
        && !super::acervo::embutido(&i.id)
        && i.origem.starts_with("https://")
        && (1..=MAX_BYTES).contains(&i.bytes)
        && crate::update::parse_sha(&i.sha256).is_some()
        && nome_no_release(&i.url).and_then(|n| extensao(i.tipo, n)).is_some()
        && nome_no_release(&i.previa).is_some();
    ok.then_some(()).ok_or_else(|| format!("item do catálogo recusado: {}", i.id))
}

/// A assinatura vale sobre os bytes exatos. Item ruim (ou de um tipo futuro) é pulado.
pub fn ler(json: &[u8], sig: &[u8], chave: &[u8]) -> Result<Vec<Item>, String> {
    if chave.is_empty() {
        return Err(SEM_AR.into());
    }
    if !crate::update::verify_sig(chave, json, sig) {
        return Err("assinatura do catálogo inválida".into());
    }
    let itens: Vec<serde_json::Value> = serde_json::from_slice(json).map_err(|e| format!("catálogo ilegível: {e}"))?;
    Ok(itens.into_iter().filter_map(|v| serde_json::from_value::<Item>(v).ok()).filter(|i| conferir(i).is_ok()).collect())
}

/// Lista do catálogo; sem internet vale a última cópia boa. Bloqueante.
pub fn carregar() -> Result<Vec<Item>, String> {
    let chave = crate::update::unhex(CHAVE_CATALOGO_HEX).unwrap_or_default();
    carregar_com(&modelo::pasta(), &chave, &|url| {
        let r = crate::http::get(url, &[])?;
        if r.ok() { Ok(r.body) } else { Err(format!("o servidor respondeu {}", r.status)) }
    })
}

/// A cópia é um arquivo só (assinatura em hex, quebra de linha, JSON): nunca fica um sem o outro.
fn carregar_com(dir: &Path, chave: &[u8], buscar: &dyn Fn(&str) -> Result<Vec<u8>, String>) -> Result<Vec<Item>, String> {
    if chave.is_empty() {
        return Err(SEM_AR.into());
    }
    let novo = (|| {
        let json = buscar(&format!("{BASE}catalogo.json"))?;
        let sig = buscar(&format!("{BASE}catalogo.json.sig"))?;
        let itens = ler(&json, &sig, chave)?;
        let mut copia: Vec<u8> = sig.iter().flat_map(|b| format!("{b:02x}").into_bytes()).collect();
        copia.push(b'\n');
        copia.extend_from_slice(&json);
        if let Err(e) = modelo::gravar_atomico(dir, "catalogo.copia", &copia) {
            crate::log(&format!("papel: não guardei o catálogo ({e})"));
        }
        Ok::<_, String>(itens)
    })();
    novo.or_else(|erro| {
        let copia = fs::read(dir.join("catalogo.copia")).map_err(|_| erro.clone())?;
        let fim = copia.iter().position(|&b| b == b'\n').ok_or_else(|| erro.clone())?;
        let sig = std::str::from_utf8(&copia[..fim]).ok().and_then(crate::update::unhex).ok_or_else(|| erro.clone())?;
        ler(&copia[fim + 1..], &sig, chave)
    })
}

/// Baixa e instala em `papeis/<id>/`. Bloqueante.
pub fn instalar(item: &Item, passo: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<Papel, String> {
    conferir(item)?;
    instalar_em(&modelo::pasta(), item, &item.url, passo)
}

/// Monta tudo em `<id>.tmp/` e só renomeia depois de conferido: nada pela metade aparece em Instalados.
fn instalar_em(dir: &Path, item: &Item, url: &str, passo: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<Papel, String> {
    let ext = extensao(item.tipo, &item.url).filter(|_| modelo::id_ok(&item.id)).ok_or("item do catálogo recusado")?;
    let (pronto, obra) = (dir.join(&item.id), dir.join(format!("{}.tmp", item.id)));
    // pode ser um papel da própria pessoa com o mesmo nome: nunca passa por cima
    if pronto.exists() {
        return Err(format!("já existe um papel chamado \"{}\"", item.id));
    }
    let gravar = |e: io::Error| format!("gravar: {e}");
    let _ = fs::remove_dir_all(&obra);
    fs::create_dir_all(&obra).map_err(gravar)?;
    let r = (|| {
        let midia = obra.join(format!("midia.{ext}"));
        let n = crate::http::baixar(url, &midia, item.bytes.min(MAX_BYTES), passo)?;
        if n != item.bytes {
            return Err(format!("veio com {n} bytes em vez de {}", item.bytes));
        }
        let mut h = Sha256::new();
        io::copy(&mut fs::File::open(&midia).map_err(gravar)?, &mut h).map_err(gravar)?;
        let sha: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if !sha.eq_ignore_ascii_case(item.sha256.trim()) {
            return Err("o arquivo veio diferente do esperado".into());
        }
        let p = Papel {
            id: item.id.clone(),
            titulo: item.titulo.clone(),
            tipo: item.tipo,
            arquivo: format!("midia.{ext}").into(),
            autor: item.autor.clone(),
            licenca: item.licenca.clone(),
            origem: item.origem.clone(),
            propriedades: Vec::new(),
        };
        let json = serde_json::to_vec_pretty(&p).map_err(|e| e.to_string())?;
        modelo::gravar_atomico(&obra, "papel.json", &json).map_err(gravar)?;
        fs::rename(&obra, &pronto).map_err(gravar)?;
        modelo::ler_papel(&pronto)
    })();
    if r.is_err() {
        let _ = fs::remove_dir_all(&obra);
    }
    r
}

/// Apaga o que sobrou de um download interrompido. Só pastas: `estado.json.tmp` é de `gravar_atomico`.
pub fn limpar_sobras(dir: &Path) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        // `_novo-` é uma cópia pela galeria que não terminou
        if (n.ends_with(".tmp") || n.starts_with("_novo-")) && e.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::tests::servir;
    use p256::ecdsa::signature::Signer;
    use p256::ecdsa::{Signature, SigningKey};
    use std::path::PathBuf;

    fn chaves() -> (SigningKey, Vec<u8>) {
        let k = SigningKey::from_slice(&[7; 32]).unwrap(); // descartável, só do teste
        let publica = k.verifying_key().to_encoded_point(false).as_bytes().to_vec();
        (k, publica)
    }

    fn assinar(k: &SigningKey, dados: &[u8]) -> Vec<u8> {
        let s: Signature = k.sign(dados);
        s.to_der().as_bytes().to_vec()
    }

    fn pasta_de(nome: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ilhota-catalogo-{}", std::process::id())).join(nome);
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    const MIDIA: &[u8] = b"video de mentira";

    fn item() -> Item {
        Item {
            id: "mar".into(),
            titulo: "Mar".into(),
            tipo: Tipo::Video,
            autor: "NASA".into(),
            licenca: "CC0".into(),
            origem: "https://exemplo.org/mar".into(),
            url: format!("{BASE}mar.mp4"),
            bytes: MIDIA.len() as u64,
            sha256: crate::update::sha_hex(MIDIA).to_ascii_uppercase(),
            previa: format!("{BASE}mar.jpg"),
        }
    }

    fn resposta() -> String {
        servir(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", MIDIA.len()), MIDIA.to_vec())
    }

    #[test]
    fn assinatura_ruim_recusa() {
        let (k, publica) = chaves();
        let json = serde_json::to_vec(&[item()]).unwrap();
        let sig = assinar(&k, &json);
        assert_eq!(ler(&json, &sig, &publica).unwrap(), [item()]);
        let mut outro = json.clone();
        outro.push(b' ');
        assert!(ler(&outro, &sig, &publica).unwrap_err().contains("assinatura"));
        assert_eq!(ler(&json, &sig, b"").unwrap_err(), SEM_AR);
    }

    #[test]
    fn url_de_fora_recusa() {
        let (k, publica) = chaves();
        let ruim = |f: &dyn Fn(&mut Item)| {
            let mut i = item();
            f(&mut i);
            i
        };
        let mut itens = vec![
            ruim(&|i| i.url = "https://outro.example/mar.mp4".into()),
            ruim(&|i| i.url = format!("{BASE}../../v1/mar.mp4")),
            ruim(&|i| i.url = format!("{BASE}%2e%2e.mp4")),
            ruim(&|i| i.url = format!("{BASE}mar.exe")),
            ruim(&|i| i.previa = "http://github.com/x.jpg".into()),
            ruim(&|i| i.origem = "steam:1".into()),
            ruim(&|i| i.origem = "C:\\x".into()),
            ruim(&|i| i.id = "../x".into()),
            ruim(&|i| i.tipo = Tipo::Efeito),
            ruim(&|i| i.bytes = MAX_BYTES + 1),
            ruim(&|i| i.sha256 = "ab".into()),
        ];
        itens.push(item());
        let mut valores: Vec<serde_json::Value> = itens.iter().map(|i| serde_json::to_value(i).unwrap()).collect();
        valores.push(serde_json::json!({"tipo": "holograma"})); // tipo de uma versão futura
        let json = serde_json::to_vec(&valores).unwrap();
        assert_eq!(ler(&json, &assinar(&k, &json), &publica).unwrap(), [item()]);
    }

    #[test]
    fn sem_internet_usa_a_ultima_boa() {
        let d = pasta_de("ultima");
        let (k, publica) = chaves();
        let json = serde_json::to_vec(&[item()]).unwrap();
        let sig = assinar(&k, &json);
        // sem chave: nem rede nem disco
        assert_eq!(carregar_com(&d, b"", &|_| panic!("foi à rede")).unwrap_err(), SEM_AR);
        let fora = |_: &str| -> Result<Vec<u8>, String> { Err("sem internet".into()) };
        assert_eq!(carregar_com(&d, &publica, &fora).unwrap_err(), "sem internet");
        let no_ar = |u: &str| Ok(if u.ends_with(".sig") { sig.clone() } else { json.clone() });
        assert_eq!(carregar_com(&d, &publica, &no_ar).unwrap(), [item()]);
        assert_eq!(carregar_com(&d, &publica, &fora).unwrap(), [item()]);
        // resposta adulterada não troca a cópia boa
        let falso = |u: &str| Ok(if u.ends_with(".sig") { sig.clone() } else { b"[]".to_vec() });
        assert_eq!(carregar_com(&d, &publica, &falso).unwrap(), [item()]);
        // cópia adulterada no disco é recusada
        let copia = d.join("catalogo.copia");
        let texto = fs::read_to_string(&copia).unwrap().replace("Mar", "Mau");
        fs::write(&copia, texto).unwrap();
        assert!(carregar_com(&d, &publica, &fora).is_err());
    }

    #[test]
    fn instala_e_nao_passa_por_cima() {
        let d = pasta_de("instala");
        let p = instalar_em(&d, &item(), &resposta(), &mut |_, _| true).unwrap();
        assert_eq!((p.id.as_str(), p.titulo.as_str(), p.origem.as_str()), ("mar", "Mar", "https://exemplo.org/mar"));
        assert_eq!(fs::read(&p.arquivo).unwrap(), MIDIA);
        assert!(!d.join("mar.tmp").exists());
        fs::write(&p.arquivo, b"meu").unwrap();
        assert!(instalar_em(&d, &item(), &resposta(), &mut |_, _| true).is_err());
        assert_eq!(fs::read(&p.arquivo).unwrap(), b"meu");
    }

    #[test]
    fn hash_errado_apaga() {
        let d = pasta_de("hash");
        let mut i = item();
        i.sha256 = "0".repeat(64);
        assert!(instalar_em(&d, &i, &resposta(), &mut |_, _| true).unwrap_err().contains("diferente do esperado"));
        assert_eq!(fs::read_dir(&d).unwrap().count(), 0);
    }

    #[test]
    fn sobras_somem() {
        let d = pasta_de("sobras");
        fs::create_dir(d.join("mar.tmp")).unwrap();
        fs::write(d.join("mar.tmp").join("midia.mp4"), b"x").unwrap();
        fs::write(d.join("estado.json.tmp"), b"x").unwrap();
        fs::create_dir(d.join("chuva")).unwrap();
        limpar_sobras(&d);
        assert!(!d.join("mar.tmp").exists());
        assert!(d.join("estado.json.tmp").exists() && d.join("chuva").exists());
    }
}
