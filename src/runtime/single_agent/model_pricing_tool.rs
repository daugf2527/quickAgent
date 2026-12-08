//! Controlled model-pricing reference tools for the agent (`pricing.list` and `pricing.update`).
//!
//! Allows the agent to inspect currently configured provider models (without exposing API keys),
//! research official or relay API token rates, and atomically persist validated `ModelCost`
//! entries that immediately hot-reload into live session billing.

use super::Session;
use crate::model::model_settings::{CostCurrency, ModelCost};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::path::PathBuf;

fn resolve_config_path(s: &Session<'_>) -> PathBuf {
    s.state
        .config_path
        .clone()
        .unwrap_or_else(crate::server::ai_proxy::config_path)
}

fn parse_currency(raw: Option<&str>) -> Result<CostCurrency> {
    match raw.map(|s| s.trim().to_ascii_uppercase()).as_deref() {
        None | Some("") | Some("USD") | Some("$") => Ok(CostCurrency::Usd),
        Some("CNY") | Some("RMB") | Some("¥") | Some("￥") => Ok(CostCurrency::Cny),
        Some(other) => bail!("unsupported currency '{other}' (expected 'USD' or 'CNY')"),
    }
}

fn pick_f64(obj: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|k| obj.get(*k).and_then(Value::as_f64))
}

fn pick_u64(obj: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<u64> {
    keys.iter().find_map(|k| obj.get(*k).and_then(Value::as_u64))
}

fn pick_str<'a>(obj: &'a serde_json::Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| obj.get(*k).and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn parse_update_entries(args: &Value) -> Result<Vec<(String, Option<ModelCost>)>> {
    let models = args
        .get("models")
        .and_then(Value::as_array)
        .context("models must be a non-empty array of model pricing objects")?;
    ensure!(!models.is_empty(), "models array must not be empty");
    let top_currency = args.get("currency").and_then(Value::as_str);
    let top_source = args
        .get("source")
        .or_else(|| args.get("source_url"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut parsed = Vec::with_capacity(models.len());
    for item in models {
        let obj = item
            .as_object()
            .context("each entry in models must be an object")?;
        let model_id = pick_str(obj, &["model_id", "modelId", "id", "model"])
            .context("each model pricing entry requires 'model_id' (or 'id')")?
            .to_owned();
        if obj.get("remove").and_then(Value::as_bool).unwrap_or(false) {
            parsed.push((model_id, None));
            continue;
        }
        let input = pick_f64(obj, &["input", "input_per_1m", "inputPer1m"])
            .with_context(|| format!("model '{model_id}' requires numeric 'input' rate (per 1M tokens)"))?;
        let output = pick_f64(obj, &["output", "output_per_1m", "outputPer1m"])
            .with_context(|| format!("model '{model_id}' requires numeric 'output' rate (per 1M tokens)"))?;
        let currency = parse_currency(pick_str(obj, &["currency"]).or(top_currency))?;
        let cost = ModelCost {
            input,
            output,
            cache_read: pick_f64(obj, &["cache_read", "cacheRead", "cached_input", "cachedInput"]),
            cache_write: pick_f64(obj, &["cache_write", "cacheWrite"]),
            currency,
            long_context_threshold: pick_u64(
                obj,
                &["long_context_threshold", "longContextThreshold"],
            ),
            long_context_input_multiplier: pick_f64(
                obj,
                &["long_context_input_multiplier", "longContextInputMultiplier"],
            ),
            long_context_output_multiplier: pick_f64(
                obj,
                &["long_context_output_multiplier", "longContextOutputMultiplier"],
            ),
            time_of_use: pick_str(obj, &["time_of_use", "timeOfUse"]).map(str::to_owned),
            off_peak_multiplier: pick_f64(obj, &["off_peak_multiplier", "offPeakMultiplier"]),
            source: pick_str(obj, &["source", "source_url", "sourceUrl"])
                .or(top_source)
                .map(str::to_owned),
            updated_at: pick_str(obj, &["updated_at", "updatedAt"]).map(str::to_owned),
        };
        cost.validate()
            .with_context(|| format!("invalid pricing for model '{model_id}'"))?;
        parsed.push((model_id, Some(cost)));
    }
    Ok(parsed)
}

pub(crate) async fn list(s: &Session<'_>, args: &Value) -> Result<Value> {
    let config_path = resolve_config_path(s);
    let provider_filter = args
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned);
    let active_provider = s.state.provider_name.clone();
    let active_model = s.model.to_owned();
    let mut result = tokio::task::spawn_blocking(move || {
        crate::server::ai_proxy::list_provider_pricing(&config_path, provider_filter.as_deref())
    })
    .await
    .context("pricing.list task failed")??;
    if let Some(obj) = result.as_object_mut() {
        obj.insert("active_provider".into(), json!(active_provider));
        obj.insert("active_model".into(), json!(active_model));
        obj.insert(
            "unit".into(),
            json!("per 1,000,000 tokens (USD or CNY)"),
        );
    }
    Ok(result)
}

pub(crate) async fn update(s: &Session<'_>, args: &Value) -> Result<Value> {
    ensure!(
        s.plugin.is_none(),
        "pricing.update is restricted to the user's main agent session"
    );
    let provider = args
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| s.state.provider_name.clone());
    ensure!(
        !provider.is_empty(),
        "provider is required (no active provider in current session)"
    );
    let updates = parse_update_entries(args)?;
    let config_path = resolve_config_path(s);
    let (reloaded, summary) = tokio::task::spawn_blocking(move || {
        crate::server::ai_proxy::update_provider_pricing(&config_path, &provider, &updates)
    })
    .await
    .context("pricing.update task failed")??;

    // Immediately hot-reload shared AiProxyConfig so the next turn and Settings UI
    // see the updated rates without restarting QuickAgent.
    if let Some(shared) = &s.state.config {
        *shared.write().await = reloaded;
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_and_list_pricing_persists_sanitized_costs_and_validates() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("plugins-patch.yaml");
        let initial = json!([
            {
                "id": "llm-pi-ai",
                "config": {
                    "providers": {
                        "openai": {
                            "baseURL": "https://api.openai.com/v1",
                            "api": "openai-responses",
                            "displayName": "OpenAI",
                            "apiKeyEnv": "OPENAI_API_KEY",
                            "models": [
                                {"id": "gpt-6.2-sol", "contextWindow": 1050000, "maxTokens": 128000},
                                {"id": "gpt-5.4-mini", "contextWindow": 400000, "maxTokens": 128000}
                            ]
                        }
                    }
                }
            }
        ]);
        std::fs::write(&cfg_path, serde_yaml::to_string(&initial).unwrap()).unwrap();

        let args = json!({
            "provider": "openai",
            "currency": "USD",
            "source": "https://openai.com/api/pricing/",
            "models": [
                {
                    "model_id": "gpt-6.2-sol",
                    "input": 2.5,
                    "output": 15.0,
                    "cache_read": 0.25,
                    "long_context_threshold": 272000,
                    "long_context_input_multiplier": 2.0,
                    "long_context_output_multiplier": 1.5
                },
                {
                    "model_id": "gpt-5.4-mini",
                    "input": 0.4,
                    "output": 1.6,
                    "cacheRead": 0.1
                }
            ]
        });
        let entries = parse_update_entries(&args).unwrap();
        let (reloaded, summary) =
            crate::server::ai_proxy::update_provider_pricing(&cfg_path, "openai", &entries)
                .unwrap();
        assert_eq!(summary["ok"], true);
        assert_eq!(summary["updated"].as_array().unwrap().len(), 2);

        // Verify hot-reloaded AiProxyConfig immediately computes live billing cost
        let mut agent_state = crate::server::agent_service::tests::test_state(
            dir.path(),
            "127.0.0.1:1".parse().unwrap(),
        );
        crate::server::ai_proxy::apply_agent_config(&mut agent_state, &reloaded);
        agent_state.use_provider("openai");
        let cost = crate::model::model_settings::request_cost(
            &agent_state,
            "gpt-6.2-sol",
            crate::model::model_transport::UsageCounts {
                total_input: 100_000,
                uncached_input: 20_000,
                cache_read: 80_000,
                cache_write: 0,
                output: 10_000,
                reasoning: 0,
            },
            chrono::Utc::now(),
        )
        .expect("billing cost available immediately after update");
        // (20k * 2.5 + 80k * 0.25 + 10k * 15.0) / 1M = (0.05 + 0.02 + 0.15) = $0.22
        assert!((cost.cost_amount - 0.22).abs() < 1e-9);
        assert_eq!(cost.cost_currency, CostCurrency::Usd);

        // Verify list_provider_pricing returns costs and NEVER leaks apiKeyEnv
        let listed =
            crate::server::ai_proxy::list_provider_pricing(&cfg_path, Some("openai")).unwrap();
        let serialized = serde_json::to_string(&listed).unwrap();
        assert!(!serialized.contains("OPENAI_API_KEY"));
        assert_eq!(listed["providers"][0]["configured_count"], 2);
        assert_eq!(
            listed["providers"][0]["models"][0]["cost"]["source"],
            "https://openai.com/api/pricing/"
        );

        // Verify invalid negative rate is rejected
        let bad = json!({
            "provider": "openai",
            "models": [{"model_id": "gpt-6.2-sol", "input": -1.0, "output": 5.0}]
        });
        assert!(parse_update_entries(&bad).is_err());

        // Verify unregistered model is rejected with helpful list
        let unknown = parse_update_entries(&json!({
            "provider": "openai",
            "models": [{"model_id": "nonexistent-model", "input": 1.0, "output": 2.0}]
        }))
        .unwrap();
        let err = crate::server::ai_proxy::update_provider_pricing(&cfg_path, "openai", &unknown)
            .unwrap_err()
            .to_string();
        assert!(err.contains("gpt-6.2-sol"));
    }
}
