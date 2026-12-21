//! Native Google Gemini (`generateContent` / `streamGenerateContent`) protocol
//! for `google-gemini` providers.
//!
//! Translates QuickAgent's canonical OpenAI Chat Completions request body onto
//! the native Gemini v1beta wire:
//! - `systemInstruction`
//! - alternating `user` / `model` `contents` with inline base64 images
//! - native `functionDeclarations` + `functionCall` / `functionResponse`
//! - verbatim replay of `thoughtSignature` via `_gemini_parts` across tool turns
//! - `generationConfig.thinkingConfig` (`thinkingLevel` for Gemini 3.x,
//!   `thinkingBudget` for Gemini 2.5) and `maxOutputTokens`

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use crate::model::model_stream::GEMINI_PARTS;
use crate::server::agent_service::AgentServiceState;

const GOOGLE_OFFICIAL_HOST: &str = "generativelanguage.googleapis.com";

/// Normalize a Gemini provider base URL to its versioned API root (e.g.
/// `https://generativelanguage.googleapis.com/v1beta`).
/// Strips trailing `/openai` if the user switched a Gemini provider from
/// OpenAI-compat mode to native Gemini without editing the URL.
pub fn api_root(base: &str) -> String {
    let mut trimmed = base.trim().trim_end_matches('/').to_owned();
    if let Some(stripped) = trimmed.strip_suffix("/openai") {
        trimmed = stripped.trim_end_matches('/').to_owned();
    }
    let path = reqwest::Url::parse(&trimmed)
        .map(|u| u.path().trim_end_matches('/').to_ascii_lowercase())
        .unwrap_or_default();
    if path.ends_with("/v1beta") || path.ends_with("/v1") || path.ends_with("/v1alpha") {
        trimmed
    } else {
        format!("{trimmed}/v1beta")
    }
}

/// Streaming `generateContent` endpoint for a specific model ID.
pub fn stream_endpoint(base: &str, model: &str) -> String {
    let root = api_root(base);
    let model = model.trim().trim_start_matches("models/");
    format!("{root}/models/{model}:streamGenerateContent?alt=sse")
}

/// Model directory listing endpoint (`GET {root}/models`).
pub fn models_endpoint(base: &str) -> String {
    format!("{}/models", api_root(base))
}

/// Whether `base` targets Google's official Generative Language host.
pub fn is_google_official_host(base: &str) -> bool {
    reqwest::Url::parse(base.trim())
        .ok()
        .and_then(|u| u.host_str().map(|h| h.eq_ignore_ascii_case(GOOGLE_OFFICIAL_HOST)))
        .unwrap_or(false)
}

/// Build an authenticated `reqwest::RequestBuilder` for a native Gemini request.
/// Uses standard `x-goog-api-key` (never sends `Authorization: Bearer` with an
/// API key to Google's official host, which rejects non-OAuth bearer tokens).
pub fn send(
    state: &AgentServiceState,
    model: &str,
    body: &Value,
) -> reqwest::RequestBuilder {
    let mut req = state
        .model_client
        .post(stream_endpoint(&state.provider_url, model))
        .header("accept", "text/event-stream");
    if !state.api_key.is_empty() {
        req = req.header("x-goog-api-key", state.api_key.as_str());
    }
    req.json(body)
}

fn plain_text(content: &Value) -> String {
    match content {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        other => other.to_string(),
    }
}

fn parse_data_uri(uri: &str) -> Option<(String, String)> {
    let rest = uri.strip_prefix("data:")?;
    let (meta, data) = rest.split_once(',')?;
    let mime = meta
        .split(';')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("application/octet-stream");
    if meta.contains(";base64") {
        Some((mime.to_owned(), data.to_owned()))
    } else {
        None
    }
}

fn convert_user_parts(content: &Value, name_prefix: Option<&str>) -> Vec<Value> {
    let mut parts = Vec::new();
    if let Some(name) = name_prefix.filter(|n| !n.is_empty()) {
        parts.push(json!({"text": format!("[{name}]")}));
    }
    match content {
        Value::String(s) => {
            if !s.is_empty() {
                parts.push(json!({"text": s}));
            }
        }
        Value::Array(items) => {
            for item in items {
                match item.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(t) = item.get("text").and_then(Value::as_str)
                            && !t.is_empty()
                        {
                            parts.push(json!({"text": t}));
                        }
                    }
                    Some("image_url") => {
                        let url = item
                            .pointer("/image_url/url")
                            .or_else(|| item.get("image_url"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        if let Some((mime, data)) = parse_data_uri(url) {
                            parts.push(json!({
                                "inlineData": {
                                    "mimeType": mime,
                                    "data": data,
                                }
                            }));
                        } else if !url.is_empty() {
                            parts.push(json!({
                                "fileData": {
                                    "fileUri": url,
                                }
                            }));
                        }
                    }
                    _ => {
                        let fallback = item.to_string();
                        if !fallback.is_empty() {
                            parts.push(json!({"text": fallback}));
                        }
                    }
                }
            }
        }
        Value::Null => {}
        other => parts.push(json!({"text": other.to_string()})),
    }
    if parts.is_empty() {
        parts.push(json!({"text": ""}));
    }
    parts
}

/// Sanitize an OpenAI JSON Schema object into Gemini's OpenAPI 3.0 Schema subset.
/// Strips `$schema`, `strict`, boolean `additionalProperties`, and normalizes
/// nullable array types (`["string", "null"]` -> `"type": "string", "nullable": true`).
pub fn sanitize_schema(schema: &Value) -> Value {
    let Some(obj) = schema.as_object() else {
        return schema.clone();
    };
    let mut out = Map::new();
    for (k, v) in obj {
        match k.as_str() {
            "$schema" | "strict" | "additionalProperties" | "title" | "default" => continue,
            "type" => {
                if let Some(arr) = v.as_array() {
                    let mut primary = None;
                    let mut nullable = false;
                    for item in arr {
                        match item.as_str() {
                            Some("null") => nullable = true,
                            Some(t) if primary.is_none() => primary = Some(t.to_owned()),
                            _ => {}
                        }
                    }
                    if let Some(t) = primary {
                        out.insert("type".into(), json!(t));
                    }
                    if nullable {
                        out.insert("nullable".into(), json!(true));
                    }
                } else {
                    out.insert("type".into(), v.clone());
                }
            }
            "properties" => {
                if let Some(props) = v.as_object() {
                    let mut clean = Map::new();
                    for (pk, pv) in props {
                        clean.insert(pk.clone(), sanitize_schema(pv));
                    }
                    out.insert("properties".into(), Value::Object(clean));
                }
            }
            "items" => {
                out.insert("items".into(), sanitize_schema(v));
            }
            "anyOf" | "oneOf" => {
                if let Some(arr) = v.as_array() {
                    let cleaned: Vec<Value> = arr.iter().map(sanitize_schema).collect();
                    out.insert(k.clone(), Value::Array(cleaned));
                }
            }
            _ => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    // Gemini requires `type: "object"` schema nodes with empty properties to omit `properties`
    // only if not needed, or keep `type: "object"`.
    Value::Object(out)
}

fn push_content(contents: &mut Vec<Value>, role: &str, mut parts: Vec<Value>) {
    if parts.is_empty() {
        return;
    }
    if let Some(last) = contents.last_mut()
        && last.get("role").and_then(Value::as_str) == Some(role)
        && let Some(existing) = last.get_mut("parts").and_then(Value::as_array_mut)
    {
        existing.append(&mut parts);
        return;
    }
    contents.push(json!({
        "role": role,
        "parts": parts,
    }));
}

fn build_thinking_config(model: &str, effort: &str) -> Option<Value> {
    let effort = effort.trim().to_ascii_lowercase();
    if effort.is_empty() {
        return None;
    }
    let normalized = model
        .trim()
        .to_ascii_lowercase()
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_owned();
    let is_gemini_3 = normalized.starts_with("gemini-3");
    if effort == "none" || effort == "off" || effort == "false" {
        return Some(json!({
            "thinkingBudget": 0,
            "includeThoughts": false,
        }));
    }
    if is_gemini_3 {
        let level = match effort.as_str() {
            "minimal" | "low" => "LOW",
            "medium" => "MEDIUM",
            "high" | "xhigh" | "max" => "HIGH",
            _ => return None,
        };
        Some(json!({
            "thinkingLevel": level,
            "includeThoughts": true,
        }))
    } else {
        let budget = match effort.as_str() {
            "minimal" | "low" => 2048,
            "medium" => 8192,
            "high" => 16384,
            "xhigh" | "max" => 24576,
            _ => return None,
        };
        Some(json!({
            "thinkingBudget": budget,
            "includeThoughts": true,
        }))
    }
}

/// Convert QuickAgent's canonical OpenAI Chat Completions body into a native
/// Google Gemini `generateContent` request body.
pub fn wire_body(chat: &Value) -> Value {
    let mut system_chunks: Vec<String> = Vec::new();
    let mut contents: Vec<Value> = Vec::new();
    let mut call_names: HashMap<String, String> = HashMap::new();

    for msg in chat["messages"].as_array().into_iter().flatten() {
        let role = msg["role"].as_str().unwrap_or("");
        match role {
            "system" | "developer" => {
                let text = plain_text(&msg["content"]);
                if !text.trim().is_empty() {
                    system_chunks.push(text);
                }
            }
            "user" => {
                let name = msg.get("name").and_then(Value::as_str);
                let parts = convert_user_parts(&msg["content"], name);
                push_content(&mut contents, "user", parts);
            }
            "assistant" => {
                // Record call_id -> name mapping for subsequent tool results.
                for call in msg["tool_calls"].as_array().into_iter().flatten() {
                    if let (Some(id), Some(name)) = (
                        call.get("id").and_then(Value::as_str),
                        call.pointer("/function/name").and_then(Value::as_str),
                    ) {
                        call_names.insert(id.to_owned(), name.to_owned());
                    }
                }
                if let Some(raw_parts) = msg
                    .get(GEMINI_PARTS)
                    .and_then(Value::as_array)
                    .filter(|arr| !arr.is_empty())
                {
                    // Also capture functionCall ids from raw Gemini parts if present.
                    for p in raw_parts {
                        if let Some(fc) = p.get("functionCall")
                            && let (Some(id), Some(name)) = (
                                fc.get("id").and_then(Value::as_str),
                                fc.get("name").and_then(Value::as_str),
                            )
                        {
                            call_names.insert(id.to_owned(), name.to_owned());
                        }
                    }
                    push_content(&mut contents, "model", raw_parts.clone());
                } else {
                    let mut parts = Vec::new();
                    let text = plain_text(&msg["content"]);
                    if !text.is_empty() {
                        parts.push(json!({"text": text}));
                    }
                    for call in msg["tool_calls"].as_array().into_iter().flatten() {
                        let Some(name) = call.pointer("/function/name").and_then(Value::as_str)
                        else {
                            continue;
                        };
                        let raw_args = call
                            .pointer("/function/arguments")
                            .and_then(Value::as_str)
                            .unwrap_or("{}");
                        let args: Value = serde_json::from_str(raw_args)
                            .ok()
                            .filter(Value::is_object)
                            .unwrap_or_else(|| json!({}));
                        parts.push(json!({
                            "functionCall": {
                                "name": name,
                                "args": args,
                            }
                        }));
                    }
                    push_content(&mut contents, "model", parts);
                }
            }
            "tool" => {
                let call_id = msg
                    .get("tool_call_id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let name = msg
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|n| !n.is_empty())
                    .map(str::to_owned)
                    .or_else(|| call_names.get(call_id).cloned())
                    .unwrap_or_else(|| "run_js".to_owned());
                let output = plain_text(&msg["content"]);
                let mut fr = json!({
                    "name": name,
                    "response": {
                        "output": output,
                    }
                });
                if !call_id.is_empty() && call_id.starts_with("gemini_call_") {
                    // Only attach `id` if it originated from Gemini's wire; synthetic IDs
                    // are omitted for broad v1beta compatibility.
                } else if !call_id.is_empty() && !call_id.starts_with("call_") {
                    fr["id"] = json!(call_id);
                }
                push_content(&mut contents, "user", vec![json!({"functionResponse": fr})]);
            }
            _ => {}
        }
    }

    let mut body = Map::new();
    if !system_chunks.is_empty() {
        body.insert(
            "systemInstruction".into(),
            json!({
                "parts": [{ "text": system_chunks.join("\n\n") }]
            }),
        );
    }
    body.insert("contents".into(), Value::Array(contents));

    let declarations: Vec<Value> = chat["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| {
            let func = tool.get("function")?;
            let name = func.get("name").and_then(Value::as_str)?;
            let mut decl = Map::new();
            decl.insert("name".into(), json!(name));
            if let Some(desc) = func.get("description").and_then(Value::as_str) {
                decl.insert("description".into(), json!(desc));
            }
            if let Some(params) = func.get("parameters") {
                decl.insert("parameters".into(), sanitize_schema(params));
            }
            Some(Value::Object(decl))
        })
        .collect();
    if !declarations.is_empty() {
        body.insert(
            "tools".into(),
            json!([{ "functionDeclarations": declarations }]),
        );
    }

    let mut gen_cfg = Map::new();
    if let Some(max_tok) = chat
        .get("max_completion_tokens")
        .or_else(|| chat.get("max_tokens"))
        .and_then(Value::as_u64)
    {
        gen_cfg.insert("maxOutputTokens".into(), json!(max_tok));
    }
    if let Some(temp) = chat.get("temperature").and_then(Value::as_f64) {
        gen_cfg.insert("temperature".into(), json!(temp));
    }
    if let Some(top_p) = chat.get("top_p").and_then(Value::as_f64) {
        gen_cfg.insert("topP".into(), json!(top_p));
    }
    let model = chat.get("model").and_then(Value::as_str).unwrap_or("");
    if let Some(effort) = chat.get("reasoning_effort").and_then(Value::as_str)
        && let Some(tcfg) = build_thinking_config(model, effort)
    {
        gen_cfg.insert("thinkingConfig".into(), tcfg);
    }
    if !gen_cfg.is_empty() {
        body.insert("generationConfig".into(), Value::Object(gen_cfg));
    }

    Value::Object(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_normalizes_official_openai_compat_and_relay_urls() {
        assert_eq!(
            stream_endpoint("https://generativelanguage.googleapis.com/v1beta", "gemini-3.1-pro"),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-3.1-pro:streamGenerateContent?alt=sse"
        );
        assert_eq!(
            stream_endpoint("https://generativelanguage.googleapis.com/v1beta/openai", "models/gemini-2.5-pro"),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-pro:streamGenerateContent?alt=sse"
        );
        assert_eq!(
            stream_endpoint("https://relay.example.com", "gemini-3-flash"),
            "https://relay.example.com/v1beta/models/gemini-3-flash:streamGenerateContent?alt=sse"
        );
        assert_eq!(
            models_endpoint("https://generativelanguage.googleapis.com/v1beta/openai/"),
            "https://generativelanguage.googleapis.com/v1beta/models"
        );
    }

    #[test]
    fn wire_body_translates_system_tools_images_thinking_and_replays_thought_signatures() {
        let chat = json!({
            "model": "gemini-3.1-pro",
            "reasoning_effort": "high",
            "max_completion_tokens": 8192,
            "messages": [
                {"role": "system", "content": "You are a coding agent."},
                {"role": "user", "content": [
                    {"type": "text", "text": "Inspect this"},
                    {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}}
                ]},
                {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{"id": "call_1", "type": "function", "function": {"name": "run_js", "arguments": "{\"code\":\"1+1\"}"}}],
                    "_gemini_parts": [
                        {"thought": true, "text": "planning", "thoughtSignature": "sig-abc"},
                        {"functionCall": {"name": "run_js", "args": {"code": "1+1"}}, "thoughtSignature": "sig-fc"}
                    ]
                },
                {"role": "tool", "tool_call_id": "call_1", "content": "2"}
            ],
            "tools": [{
                "type": "function",
                "function": {
                    "name": "run_js",
                    "description": "Run JS",
                    "parameters": {
                        "type": "object",
                        "properties": {"code": {"type": "string"}},
                        "required": ["code"],
                        "additionalProperties": false
                    }
                }
            }]
        });

        let wire = wire_body(&chat);
        assert_eq!(wire["systemInstruction"]["parts"][0]["text"], "You are a coding agent.");
        assert_eq!(wire["contents"].as_array().unwrap().len(), 3);
        assert_eq!(wire["contents"][0]["parts"][1]["inlineData"]["mimeType"], "image/png");
        assert_eq!(wire["contents"][1]["role"], "model");
        assert_eq!(wire["contents"][1]["parts"][1]["thoughtSignature"], "sig-fc");
        assert_eq!(wire["contents"][2]["role"], "user");
        assert_eq!(wire["contents"][2]["parts"][0]["functionResponse"]["name"], "run_js");
        assert_eq!(wire["contents"][2]["parts"][0]["functionResponse"]["response"]["output"], "2");
        assert!(wire["tools"][0]["functionDeclarations"][0]["parameters"].get("additionalProperties").is_none());
        assert_eq!(wire["generationConfig"]["maxOutputTokens"], 8192);
        assert_eq!(wire["generationConfig"]["thinkingConfig"]["thinkingLevel"], "HIGH");
        assert_eq!(wire["generationConfig"]["thinkingConfig"]["includeThoughts"], true);
    }

    #[test]
    fn gemini_2_5_uses_thinking_budget() {
        let wire = wire_body(&json!({
            "model": "gemini-2.5-pro",
            "reasoning_effort": "medium",
            "messages": [{"role": "user", "content": "hi"}]
        }));
        assert_eq!(wire["generationConfig"]["thinkingConfig"]["thinkingBudget"], 8192);
        assert_eq!(wire["generationConfig"]["thinkingConfig"]["includeThoughts"], true);
    }

    #[test]
    fn chat_stream_parses_native_gemini_sse_thoughts_tools_signatures_and_usage() {
        use crate::model::model_stream::{ChatStream, Limits};
        use crate::model::model_transport::extract_usage_counts;
        use std::time::Instant;

        let mut stream = ChatStream::new(Limits::WORKER, Instant::now());
        let sse = concat!(
            "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"thought\":true,\"text\":\"Plan step 1\",\"thoughtSignature\":\"sig-1\"}]}}]}\n\n",
            "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"Running tool now\"},{\"functionCall\":{\"name\":\"run_js\",\"args\":{\"code\":\"1+1\"}},\"thoughtSignature\":\"sig-2\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":1200,\"cachedContentTokenCount\":800,\"candidatesTokenCount\":50,\"thoughtsTokenCount\":150,\"totalTokenCount\":1400}}\n\n",
        );
        let delta = stream.push(sse.as_bytes()).unwrap();
        assert_eq!(delta.reasoning, "Plan step 1");
        assert_eq!(delta.text, "Running tool now");
        assert!(delta.tool_call);

        let completed = stream.finish().unwrap();
        assert!(completed.terminated);
        assert_eq!(completed.stats["finish_reason"], "tool_calls");
        assert_eq!(completed.message["content"], "Running tool now");
        assert_eq!(completed.message["reasoning_content"], "Plan step 1");
        assert_eq!(completed.message["tool_calls"][0]["function"]["name"], "run_js");
        assert_eq!(completed.message[GEMINI_PARTS][0]["thoughtSignature"], "sig-1");
        assert_eq!(completed.message[GEMINI_PARTS][2]["thoughtSignature"], "sig-2");

        let counts = extract_usage_counts(&completed.stats["usage"]);
        assert_eq!(counts.total_input, 1200);
        assert_eq!(counts.cache_read, 800);
        assert_eq!(counts.uncached_input, 400);
        assert_eq!(counts.output, 200);
        assert_eq!(counts.reasoning, 150);
    }
}
