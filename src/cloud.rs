use crate::config::data_dir;
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

fn guardar(provider: &str, model: &str, prompt: &str, answer: &Value) -> Option<String> {
    let epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let id = uuid::Uuid::new_v4().simple().to_string();
    let dir = data_dir()
        .join("out")
        .join("api")
        .join(provider)
        .join(format!("{epoch}_{}", &id[..8]));
    if std::fs::create_dir_all(&dir).is_err() {
        return None;
    }
    let texto = answer.as_str().unwrap_or("");
    let _ = std::fs::write(dir.join("answer.md"), texto);
    let meta = json!({"provider": provider, "model": model, "prompt": prompt, "answer": texto, "created_at": epoch});
    let _ = std::fs::write(
        dir.join("meta.json"),
        serde_json::to_string_pretty(&meta).unwrap_or_default(),
    );
    Some(dir.display().to_string())
}

/// Pregunta usando la API oficial de Gemini o Anthropic (clave en variables de entorno).
pub async fn ask(
    provider: &str,
    prompt: &str,
    model: Option<&str>,
    max_tokens: u64,
) -> Result<Value, String> {
    let prov = provider.to_ascii_lowercase();
    match prov.as_str() {
        "gemini" | "google" => {
            let key = std::env::var("GEMINI_API_KEY")
                .or_else(|_| std::env::var("GOOGLE_API_KEY"))
                .map_err(|_| "falta la variable de entorno GEMINI_API_KEY (o GOOGLE_API_KEY)".to_string())?;
            let modelo = model.unwrap_or("gemini-2.5-flash");
            let url = format!(
                "https://generativelanguage.googleapis.com/v1beta/models/{modelo}:generateContent?key={key}"
            );
            let body = json!({"contents": [{"parts": [{"text": prompt}]}]});
            let resp = reqwest::Client::new()
                .post(&url)
                .json(&body)
                .send()
                .await
                .map_err(|e| format!("no se pudo contactar con la API de Gemini: {e}"))?;
            let status = resp.status();
            let v: Value = resp.json().await.unwrap_or(Value::Null);
            if !status.is_success() {
                let msg = v
                    .pointer("/error/message")
                    .and_then(|x| x.as_str())
                    .unwrap_or("error de la API");
                return Err(format!("Gemini API: {msg}"));
            }
            let texto: String = v
                .pointer("/candidates/0/content/parts")
                .and_then(|p| p.as_array())
                .map(|parts| {
                    parts
                        .iter()
                        .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
                        .collect::<Vec<_>>()
                        .join("")
                })
                .unwrap_or_default();
            if texto.is_empty() {
                return Err("Gemini API devolvió una respuesta vacía".into());
            }
            guardar("gemini", modelo, prompt, &json!(texto));
            Ok(json!({"ok": true, "provider": "gemini", "model": modelo, "answer": texto}))
        }
        "anthropic" | "claude" => {
            let key = std::env::var("ANTHROPIC_API_KEY")
                .map_err(|_| "falta la variable de entorno ANTHROPIC_API_KEY".to_string())?;
            let modelo = model.unwrap_or("claude-sonnet-4-5");
            let body = json!({
                "model": modelo,
                "max_tokens": max_tokens,
                "messages": [{"role": "user", "content": prompt}]
            });
            let resp = reqwest::Client::new()
                .post("https://api.anthropic.com/v1/messages")
                .header("x-api-key", key)
                .header("anthropic-version", "2023-06-01")
                .json(&body)
                .send()
                .await
                .map_err(|e| format!("no se pudo contactar con la API de Anthropic: {e}"))?;
            let status = resp.status();
            let v: Value = resp.json().await.unwrap_or(Value::Null);
            if !status.is_success() {
                let msg = v
                    .pointer("/error/message")
                    .and_then(|x| x.as_str())
                    .unwrap_or("error de la API");
                return Err(format!("Anthropic API: {msg}"));
            }
            let texto: String = v
                .get("content")
                .and_then(|c| c.as_array())
                .map(|parts| {
                    parts
                        .iter()
                        .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
                        .collect::<Vec<_>>()
                        .join("")
                })
                .unwrap_or_default();
            if texto.is_empty() {
                return Err("Anthropic API devolvió una respuesta vacía".into());
            }
            guardar("anthropic", modelo, prompt, &json!(texto));
            Ok(json!({"ok": true, "provider": "anthropic", "model": modelo, "answer": texto}))
        }
        _ => Err(format!(
            "proveedor no soportado: {provider} (usa gemini o anthropic)"
        )),
    }
}
