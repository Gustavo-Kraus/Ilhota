//! "? pergunta" no lançador: manda a pergunta para a API do Claude (Anthropic)
//! com a chave da config e mostra a resposta curta na ilha. Só a pergunta sai
//! do PC, e só quando você aperta Enter.

use crate::http;
use crate::platform::WM_APP;

pub const WM_ASK: u32 = WM_APP + 72;

const URL: &str = "https://api.anthropic.com/v1/messages";

const SYSTEM: &str = "Você responde perguntas rápidas dentro de uma barrinha na tela do computador. \
Responda em português do Brasil (ou no idioma da pergunta), direto ao ponto, em no máximo 6 linhas curtas. \
Texto simples: sem markdown, sem títulos, sem listas com asteriscos. \
Se for um passo a passo, numere (1. 2. 3.). Se não souber, diga que não sabe.";

/// Corpo do pedido (JSON).
pub fn body(model: &str, question: &str) -> String {
    let model = if model.trim().is_empty() { "claude-opus-5-5" } else { model.trim() };
    serde_json::json!({
        "model": model,
        "max_tokens": 2048,
        "system": SYSTEM,
        "output_config": {"effort": "low"},
        // se o filtro de segurança recusar, a própria API tenta outro modelo
        "fallbacks": "default",
        "messages": [{"role": "user", "content": question}],
    })
    .to_string()
}

/// Texto da resposta, ou o motivo de não ter resposta.
pub fn parse(status: u32, j: &serde_json::Value) -> Result<String, String> {
    if !(200..300).contains(&status) {
        let msg = j.pointer("/error/message").and_then(|v| v.as_str()).unwrap_or("");
        return Err(match status {
            401 => "Chave da API inválida".to_string(),
            429 => "Limite da API atingido · tente daqui a pouco".to_string(),
            529 | 503 => "API do Claude sobrecarregada · tente de novo".to_string(),
            _ if !msg.is_empty() => format!("Erro {status}: {}", msg.chars().take(80).collect::<String>()),
            _ => format!("Erro {status} da API"),
        });
    }
    if j.get("stop_reason").and_then(|v| v.as_str()) == Some("refusal") {
        return Err("O Claude não respondeu essa pergunta".into());
    }
    let text: Vec<&str> = j.get("content").and_then(|c| c.as_array()).map(|a| a.iter().filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("text")).filter_map(|b| b.get("text").and_then(|t| t.as_str())).collect()).unwrap_or_default();
    let text = text.join("\n").trim().to_string();
    if text.is_empty() {
        return Err("Resposta vazia".into());
    }
    Ok(clean(&text))
}

/// Tira o markdown que escapar ("**negrito**", "# título").
pub fn clean(s: &str) -> String {
    s.lines()
        .map(|l| {
            let l = l.trim_end();
            let l = l.trim_start_matches('#').trim_start();
            let l = if let Some(r) = l.strip_prefix("* ").or_else(|| l.strip_prefix("- ")) { format!("• {r}") } else { l.to_string() };
            l.replace("**", "").replace('`', "")
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// Pergunta (bloqueia: rode numa thread).
pub fn ask(key: &str, model: &str, question: &str) -> Result<String, String> {
    if key.trim().is_empty() {
        return Err("Coloque a chave da API do Claude em Configurações → Avançado".into());
    }
    let b = body(model, question);
    let headers = [
        ("x-api-key", key.trim()),
        ("anthropic-version", "2026-10-21"),
        ("anthropic-beta", "server-side-fallback-2026-07-01"),
        ("content-type", "application/json"),
    ];
    let r = http::request("POST", URL, &headers, b.as_bytes()).map_err(|e| format!("Sem conexão com a API ({e})"))?;
    let j = r.json().unwrap_or(serde_json::Value::Null);
    parse(r.status, &j)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_and_parse() {
        let b: serde_json::Value = serde_json::from_str(&body("", "quanto é 2+2?")).unwrap();
        assert_eq!(b["model"], "claude-opus-5-5");
        assert_eq!(b["messages"][0]["content"], "quanto é 2+2?");
        assert_eq!(b["output_config"]["effort"], "low");
        let ok = serde_json::json!({"stop_reason": "end_turn", "content": [{"type": "thinking", "thinking": ""}, {"type": "text", "text": "**4**. Fácil.\n- um\n- dois"}]});
        assert_eq!(parse(200, &ok).unwrap(), "4. Fácil.\n• um\n• dois");
        let refused = serde_json::json!({"stop_reason": "refusal", "content": []});
        assert!(parse(200, &refused).is_err());
        assert_eq!(parse(401, &serde_json::json!({"error": {"message": "invalid x-api-key"}})).unwrap_err(), "Chave da API inválida");
        assert!(ask("", "", "oi").is_err()); // sem chave: nem tenta
    }
}
