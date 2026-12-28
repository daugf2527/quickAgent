//! Unified vendor/model specifications compiled directly into the binary from
//! `config/model-presets.json`.
//!
//! Keeping all vendor specifications in one repository JSON file and embedding
//! it via `include_str!` guarantees identical context windows, max output
//! limits, reasoning effort tiers, fast-mode flags, and long-context pricing
//! cliffs across Windows, macOS, and Linux builds without per-machine setup.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

const EMBEDDED_PRESETS_JSON: &str = include_str!("../../config/model-presets.json");

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ModelPreset {
    pub context_window: usize,
    pub max_output_tokens: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_output_tokens: Option<usize>,
    #[serde(default)]
    pub reasoning_efforts: Vec<String>,
    #[serde(default)]
    pub default_effort: Option<String>,
    #[serde(default)]
    pub fast_mode: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_input: Option<crate::media::visual_artifacts::ImageCapability>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forced_api_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub long_context_threshold: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<crate::model::model_settings::ModelCost>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct VendorPreset {
    pub id: String,
    pub name: String,
    pub default_base_url: String,
    pub default_api_type: String,
    pub models: BTreeMap<String, ModelPreset>,
}

#[derive(Debug, Clone, Deserialize)]
struct PresetCatalogFile {
    #[allow(dead_code)]
    version: u32,
    vendors: Vec<VendorPreset>,
}

struct CompiledPresets {
    vendors: Vec<VendorPreset>,
    models: HashMap<String, (String, ModelPreset)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PresetMatchKind {
    Exact,
    FamilyInherited,
}

impl PresetMatchKind {
    pub(crate) fn as_source_tag(self) -> &'static str {
        match self {
            Self::Exact => "official",
            Self::FamilyInherited => "official-family",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ResolvedPreset {
    pub preset: &'static ModelPreset,
    pub vendor_id: &'static str,
    pub matched_model_id: &'static str,
    pub match_kind: PresetMatchKind,
}

fn compiled() -> &'static CompiledPresets {
    static REGISTRY: OnceLock<CompiledPresets> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        let parsed: PresetCatalogFile = serde_json::from_str(EMBEDDED_PRESETS_JSON)
            .expect("config/model-presets.json must be valid JSON matching PresetCatalogFile");
        let mut models = HashMap::new();
        for vendor in &parsed.vendors {
            let vid = vendor.id.to_ascii_lowercase();
            for (id, preset) in &vendor.models {
                let lower = id.to_ascii_lowercase();
                models.insert(lower, (vid.clone(), preset.clone()));
            }
        }
        CompiledPresets {
            vendors: parsed.vendors,
            models,
        }
    })
}

/// Canonical official vendor ID for a known vendor alias (e.g. `"gpt"` -> `"openai"`,
/// `"gemini"` -> `"google"`, `"claude"` -> `"anthropic"`, `"kimi"` -> `"moonshot"`).
pub(crate) fn canonical_vendor_id(raw: &str) -> Option<&'static str> {
    let key = raw.trim().to_ascii_lowercase();
    if key.is_empty() {
        return None;
    }
    let mapped = match key.as_str() {
        "openai" | "gpt" | "chatgpt" | "codex" => "openai",
        "deepseek" | "ds" => "deepseek",
        "google" | "gemini" | "google-gemini" => "google",
        "anthropic" | "claude" => "anthropic",
        "moonshot" | "kimi" => "moonshot",
        "qwen" | "dashscope" | "alibaba" => "qwen",
        other => other,
    };
    compiled()
        .vendors
        .iter()
        .find(|v| v.id.eq_ignore_ascii_case(mapped))
        .map(|v| v.id.as_str())
}

pub(crate) fn vendor_preset(vendor_id: &str) -> Option<&'static VendorPreset> {
    let canonical = canonical_vendor_id(vendor_id)?;
    compiled().vendors.iter().find(|v| v.id == canonical)
}

#[allow(dead_code)]
pub(crate) fn all_vendors() -> &'static [VendorPreset] {
    &compiled().vendors
}

fn normalized_url_key(raw: &str) -> Option<(String, String, u16, String)> {
    let url = reqwest::Url::parse(raw.trim()).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let scheme = url.scheme().to_ascii_lowercase();
    let port = url.port_or_known_default().unwrap_or(0);
    let path = url.path().trim_end_matches('/').to_ascii_lowercase();
    Some((scheme, host, port, path))
}

/// Returns `true` when `url` differs from the official vendor's default endpoint
/// (i.e. the user pointed an official vendor card at a relay/proxy URL).
pub(crate) fn is_relay_url(vendor_id: &str, url: &str) -> bool {
    let Some(vendor) = vendor_preset(vendor_id) else {
        return false;
    };
    let Some(actual) = normalized_url_key(url) else {
        return !url.trim().is_empty();
    };
    let Some(official) = normalized_url_key(&vendor.default_base_url) else {
        return false;
    };
    // Treat moonshot.ai and moonshot.cn as both official Moonshot hosts.
    if vendor.id == "moonshot"
        && matches!(actual.1.as_str(), "api.moonshot.cn" | "api.moonshot.ai")
    {
        return false;
    }
    actual.1 != official.1 || actual.2 != official.2 || actual.0 != official.0
}

/// Infer the official vendor ID for legacy providers that do not explicitly set `presetVendor`.
/// Checks provider ID, official host URL, and registered model families.
pub(crate) fn infer_vendor_id(
    provider_id: &str,
    url: &str,
    models: &[String],
) -> Option<&'static str> {
    if let Some(vid) = canonical_vendor_id(provider_id) {
        return Some(vid);
    }
    if let Some((_, host, _, _)) = normalized_url_key(url) {
        let by_host = match host.as_str() {
            "api.openai.com" => Some("openai"),
            "api.deepseek.com" => Some("deepseek"),
            "generativelanguage.googleapis.com" => Some("google"),
            "api.anthropic.com" => Some("anthropic"),
            "api.moonshot.cn" | "api.moonshot.ai" => Some("moonshot"),
            "dashscope.aliyuncs.com" | "dashscope-intl.aliyuncs.com" => Some("qwen"),
            _ => None,
        };
        if let Some(vid) = by_host.and_then(canonical_vendor_id) {
            return Some(vid);
        }
    }
    // Check if the provider's models clearly belong to a single official vendor
    // (common for relays named e.g. `sub2api` or `my-proxy` carrying OpenAI GPT models).
    let mut counts: HashMap<&'static str, usize> = HashMap::new();
    for m in models {
        if let Some(resolved) = lookup_preset_resolved(None, m) {
            *counts.entry(resolved.vendor_id).or_default() += 1;
        }
    }
    if counts.len() == 1 {
        return counts.into_keys().next();
    }
    None
}

/// Normalize a model ID by lowercasing, stripping an optional vendor prefix
/// (e.g. `openai/gpt-6.2-sol`), and stripping trailing `-YYYY-MM-DD` date
/// snapshots or `-latest` aliases.
pub(crate) fn normalize_model_id(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    let without_vendor = trimmed
        .rsplit_once('/')
        .map(|(_, name)| name)
        .unwrap_or(trimmed.as_str());
    let without_latest = without_vendor
        .strip_suffix("-latest")
        .unwrap_or(without_vendor);
    strip_date_suffix(without_latest).to_owned()
}

fn strip_date_suffix(id: &str) -> &str {
    // Match trailing `-YYYY-MM-DD` (11 ASCII bytes) or `-YYYYMMDD` (9 ASCII bytes).
    let bytes = id.as_bytes();
    if bytes.len() > 11 {
        let split = bytes.len() - 11;
        let tail = &bytes[split..];
        if tail[0] == b'-'
            && tail[1..5].iter().all(u8::is_ascii_digit)
            && tail[5] == b'-'
            && tail[6..8].iter().all(u8::is_ascii_digit)
            && tail[8] == b'-'
            && tail[9..11].iter().all(u8::is_ascii_digit)
        {
            return &id[..split];
        }
    }
    if bytes.len() > 9 {
        let split = bytes.len() - 9;
        let tail = &bytes[split..];
        if tail[0] == b'-' && tail[1..9].iter().all(u8::is_ascii_digit) {
            return &id[..split];
        }
    }
    id
}

/// Replace numeric version runs (e.g. `6.3`, `4-6`, `v4`, `k3`, `27b`) with a
/// canonical placeholder so `gpt-6.4-astra` and `gpt-6.3-astra` share the same
/// family signature `gpt-#-astra`, while keeping version tuples for ranking the
/// newest sibling in that family.
fn family_signature_and_version(normalized: &str) -> (String, Vec<u32>) {
    let trimmed = normalized
        .strip_suffix("-preview")
        .or_else(|| normalized.strip_suffix("-exp"))
        .unwrap_or(normalized);
    let mut sig = String::with_capacity(trimmed.len());
    let mut version = Vec::new();
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if let Ok(n) = trimmed[start..i].parse::<u32>() {
                version.push(n);
            }
            // Collapse `.N` or `-N` numeric continuation inside a version (e.g. `6.3`, `4-6`)
            while i + 1 < bytes.len()
                && (bytes[i] == b'.' || bytes[i] == b'-')
                && bytes[i + 1].is_ascii_digit()
            {
                let sep = bytes[i];
                let next_start = i + 1;
                let mut next_end = next_start;
                while next_end < bytes.len() && bytes[next_end].is_ascii_digit() {
                    next_end += 1;
                }
                // Only fold `-N` when it is short (minor version like `4-6`, not a date/size).
                if sep == b'-' && next_end - next_start > 2 {
                    break;
                }
                if let Ok(n) = trimmed[next_start..next_end].parse::<u32>() {
                    version.push(n);
                }
                i = next_end;
            }
            if !sig.ends_with('#') {
                sig.push('#');
            }
        } else {
            sig.push(bytes[i] as char);
            i += 1;
        }
    }
    (sig, version)
}

fn find_exact_in_vendor(vendor_id: &str, normalized: &str) -> Option<ResolvedPreset> {
    let vendor = compiled().vendors.iter().find(|v| v.id == vendor_id)?;
    let (matched_id, preset) = vendor.models.get_key_value(normalized)?;
    Some(ResolvedPreset {
        preset,
        vendor_id: vendor.id.as_str(),
        matched_model_id: matched_id.as_str(),
        match_kind: PresetMatchKind::Exact,
    })
}

fn find_exact_global(normalized: &str) -> Option<ResolvedPreset> {
    for vendor in &compiled().vendors {
        if let Some((matched_id, preset)) = vendor.models.get_key_value(normalized) {
            return Some(ResolvedPreset {
                preset,
                vendor_id: vendor.id.as_str(),
                matched_model_id: matched_id.as_str(),
                match_kind: PresetMatchKind::Exact,
            });
        }
    }
    None
}

fn find_family_in_vendors<'a>(
    vendors: impl Iterator<Item = &'a VendorPreset>,
    normalized: &str,
) -> Option<ResolvedPreset> {
    let (target_sig, _) = family_signature_and_version(normalized);
    // Require at least one numeric version marker and a non-trivial prefix so generic
    // custom names never spuriously match.
    if !target_sig.contains('#') || target_sig.len() < 4 {
        return None;
    }
    let mut best: Option<(Vec<u32>, &'static str, &'static str, &'static ModelPreset)> = None;
    let all = &compiled().vendors;
    for vendor in vendors {
        // Re-anchor lifetime to `'static` slice.
        let Some(static_vendor) = all.iter().find(|v| v.id == vendor.id) else {
            continue;
        };
        for (model_id, preset) in &static_vendor.models {
            let (cand_sig, cand_ver) = family_signature_and_version(model_id);
            if cand_sig == target_sig {
                let replace = match &best {
                    None => true,
                    Some((best_ver, _, best_model_id, _)) => {
                        let cand_stable = !model_id.ends_with("-preview") && !model_id.ends_with("-exp");
                        let best_stable = !best_model_id.ends_with("-preview") && !best_model_id.ends_with("-exp");
                        cand_ver > *best_ver
                            || (cand_ver == *best_ver
                                && (cand_stable > best_stable
                                    || (cand_stable == best_stable
                                        && model_id.as_str() < *best_model_id)))
                    }
                };
                if replace {
                    best = Some((cand_ver, static_vendor.id.as_str(), model_id.as_str(), preset));
                }
            }
        }
    }
    best.map(|(_, vendor_id, matched_model_id, preset)| ResolvedPreset {
        preset,
        vendor_id,
        matched_model_id,
        match_kind: PresetMatchKind::FamilyInherited,
    })
}

/// Resolve official vendor specifications for a model ID, optionally scoped to an
/// explicit official vendor (`vendor_hint`, e.g. `"openai"` on a relay provider).
///
/// Lookup order:
/// 1. Exact normalized match in `vendor_hint` (then global embedded presets).
/// 2. Same-family official inheritance (e.g. `gpt-6.4-astra` -> `gpt-6.3-astra`,
///    `claude-opus-4-7` -> `claude-opus-4-6`, `gemini-3.5-pro` -> `gemini-3.1-pro`).
pub(crate) fn lookup_preset_resolved(
    vendor_hint: Option<&str>,
    model: &str,
) -> Option<ResolvedPreset> {
    let normalized = normalize_model_id(model);
    if normalized.is_empty() {
        return None;
    }
    let canonical_hint = vendor_hint.and_then(canonical_vendor_id);

    // 1. Exact normalized match (try hinted vendor first, then global, plus stripping `-preview`).
    if let Some(vid) = canonical_hint {
        if let Some(found) = find_exact_in_vendor(vid, &normalized) {
            return Some(found);
        }
    }
    if let Some(found) = find_exact_global(&normalized) {
        return Some(found);
    }
    if let Some(stripped) = normalized.strip_suffix("-preview") {
        if let Some(vid) = canonical_hint {
            if let Some(found) = find_exact_in_vendor(vid, stripped) {
                return Some(found);
            }
        }
        if let Some(found) = find_exact_global(stripped) {
            return Some(found);
        }
    }

    // 2. Same-family official inheritance (try hinted vendor first, then global).
    if let Some(vid) = canonical_hint {
        if let Some(vendor) = vendor_preset(vid) {
            if let Some(found) = find_family_in_vendors(std::iter::once(vendor), &normalized) {
                return Some(found);
            }
        }
    }
    find_family_in_vendors(compiled().vendors.iter(), &normalized)
}

/// Look up compiled-in official vendor specifications for a known model ID.
pub(crate) fn lookup_preset(model: &str) -> Option<&'static ModelPreset> {
    let normalized = normalize_model_id(model);
    compiled()
        .models
        .get(&normalized)
        .map(|(_, preset)| preset)
        .or_else(|| {
            if normalized.starts_with("deepseek-v4.1-flash-") {
                compiled()
                    .models
                    .get("deepseek-v4.1-flash")
                    .map(|(_, preset)| preset)
            } else {
                None
            }
        })
        .or_else(|| lookup_preset_resolved(None, model).map(|r| r.preset))
}

pub(crate) fn forced_api_type(model: &str) -> Option<&'static str> {
    lookup_preset(model).and_then(|preset| preset.forced_api_type.as_deref())
}

pub(crate) fn supports_native_image_input(model: &str) -> bool {
    lookup_preset(model).is_some_and(|preset| {
        preset.image_input == Some(crate::media::visual_artifacts::ImageCapability::Supported)
    })
}

pub(crate) fn min_output_tokens(model: &str) -> Option<usize> {
    lookup_preset(model).and_then(|preset| preset.min_output_tokens)
}

/// Serialize compiled-in vendor & model presets for the Settings UI.
pub(crate) fn presets_view() -> Value {
    let registry = compiled();
    let mut flat_models = BTreeMap::new();
    for vendor in &registry.vendors {
        for (id, preset) in &vendor.models {
            flat_models.insert(id.clone(), preset.clone());
        }
    }
    json!({
        "vendors": registry.vendors,
        "models": flat_models,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::model_settings::{MAX_CONTEXT_WINDOW, REASONING_EFFORTS};
    use std::collections::HashSet;

    #[test]
    fn embedded_presets_file_is_valid_unique_and_canonical() {
        let parsed: PresetCatalogFile =
            serde_json::from_str(EMBEDDED_PRESETS_JSON).expect("embedded JSON parses");
        assert_eq!(parsed.version, 1);
        assert!(!parsed.vendors.is_empty());

        let mut seen_models = HashSet::new();
        for vendor in &parsed.vendors {
            assert!(!vendor.id.trim().is_empty());
            assert!(!vendor.models.is_empty());
            for (id, preset) in &vendor.models {
                assert_eq!(id, &id.to_ascii_lowercase(), "preset id must be lowercase: {id}");
                assert!(
                    seen_models.insert(id.clone()),
                    "duplicate model preset across vendors: {id}"
                );
                assert!(
                    (1_024..=MAX_CONTEXT_WINDOW).contains(&preset.context_window),
                    "invalid context_window for {id}"
                );
                assert!(
                    (1..=preset.context_window).contains(&preset.max_output_tokens),
                    "invalid max_output_tokens for {id}"
                );
                let canonical = crate::model::model_settings::canonical_efforts(&preset.reasoning_efforts);
                assert_eq!(
                    preset.reasoning_efforts, canonical,
                    "reasoning_efforts for {id} must be canonical, deduplicated, and ordered"
                );
                for level in &preset.reasoning_efforts {
                    assert!(REASONING_EFFORTS.contains(&level.as_str()));
                }
                if let Some(default) = preset.default_effort.as_deref() {
                    assert!(
                        preset.reasoning_efforts.iter().any(|l| l == default),
                        "default_effort {default} for {id} must be in reasoning_efforts"
                    );
                }
            }
        }
    }

    #[test]
    fn gpt_6_series_matches_official_openai_specs() {
        let astra62 = lookup_preset("gpt-6.2-astra").unwrap();
        assert_eq!(astra62.context_window, 1_050_000);
        assert_eq!(astra62.max_output_tokens, 128_000);
        assert_eq!(
            astra62.reasoning_efforts,
            vec!["low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(astra62.default_effort.as_deref(), Some("medium"));
        assert!(astra62.fast_mode);
        assert_eq!(astra62.long_context_threshold, Some(272_000));

        let sol62 = lookup_preset("gpt-6.2-sol-2026-11-15").unwrap();
        assert_eq!(sol62.context_window, astra62.context_window);
        assert_eq!(sol62.max_output_tokens, astra62.max_output_tokens);
        assert_eq!(sol62.reasoning_efforts, astra62.reasoning_efforts);
        assert_eq!(sol62.long_context_threshold, Some(272_000));
        assert_eq!(astra62.cost.as_ref().unwrap().input, 8.0);
        assert_eq!(sol62.cost.as_ref().unwrap().input, 2.0);
        assert_eq!(sol62.cost.as_ref().unwrap().cache_read, Some(0.10));

        let terra61 = lookup_preset("openai/gpt-6.1-terra").unwrap();
        assert_eq!(terra61.context_window, 1_050_000);
        assert_eq!(terra61.max_output_tokens, 128_000);
        assert_eq!(
            terra61.reasoning_efforts,
            vec!["none", "low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(terra61.default_effort.as_deref(), Some("medium"));
        assert!(terra61.fast_mode);
        assert_eq!(terra61.cost.as_ref().unwrap().input, 1.0);

        let luna6 = lookup_preset("gpt-6-luna").unwrap();
        assert_eq!(luna6.context_window, terra61.context_window);
        assert_eq!(luna6.reasoning_efforts, terra61.reasoning_efforts);
        assert_eq!(luna6.cost.as_ref().unwrap().input, 0.10);

        let sol61 = lookup_preset("gpt-6.1-sol").unwrap();
        assert!(!sol61.reasoning_efforts.iter().any(|l| l == "none"));
        assert_eq!(sol61.context_window, 1_050_000);
        assert_eq!(sol61.max_output_tokens, 128_000);
    }

    #[test]
    fn deepseek_and_moonshot_presets_match_vendor_specs() {
        let flash = lookup_preset("deepseek-flash").unwrap();
        assert_eq!(flash.context_window, 1_048_576);
        assert_eq!(flash.max_output_tokens, 393_216);
        assert_eq!(flash.reasoning_efforts, vec!["none", "low", "high", "max"]);
        assert_eq!(flash.default_effort.as_deref(), Some("high"));
        assert!(!flash.fast_mode);
        assert_eq!(flash.cost.as_ref().unwrap().input, 2.0);
        assert_eq!(flash.cost.as_ref().unwrap().time_of_use.as_deref(), Some("deepseek-cn"));

        let pro = lookup_preset("deepseek-v4-pro").unwrap();
        assert_eq!(pro.context_window, flash.context_window);
        assert_eq!(pro.reasoning_efforts, flash.reasoning_efforts);
        assert_eq!(pro.cost.as_ref().unwrap().input, 9.0);

        let k3 = lookup_preset("kimi-k3").unwrap();
        assert_eq!(k3.context_window, 1_048_576);
        assert_eq!(k3.max_output_tokens, 131_072);
        assert_eq!(k3.reasoning_efforts, vec!["low", "high", "max"]);
        assert_eq!(k3.default_effort.as_deref(), Some("max"));
        assert_eq!(k3.cost.as_ref().unwrap().input, 3.0);

        let k26 = lookup_preset("kimi-k2.6").unwrap();
        assert_eq!(k26.context_window, 262_144);
        assert_eq!(k26.max_output_tokens, 65_536);
        assert!(k26.reasoning_efforts.is_empty());
        assert_eq!(k26.default_effort, None);
        assert_eq!(k26.cost.as_ref().unwrap().input, 6.5);

        let g31 = lookup_preset("gemini-3.1-pro-preview").unwrap();
        assert_eq!(g31.context_window, 1_048_576);
        assert_eq!(g31.long_context_threshold, Some(200_000));
        assert_eq!(g31.cost.as_ref().unwrap().input, 2.0);
        assert_eq!(g31.cost.as_ref().unwrap().output, 12.0);
        assert_eq!(g31.cost.as_ref().unwrap().cache_read, Some(0.20));

        let g25_flash = lookup_preset("google/gemini-2.5-flash").unwrap();
        assert_eq!(g25_flash.cost.as_ref().unwrap().input, 0.30);
        assert_eq!(g25_flash.cost.as_ref().unwrap().output, 2.50);
    }

    #[test]
    fn dated_and_unknown_models_behave_predictably() {
        let gpt54 = lookup_preset("gpt-5.4-2026-03-05").unwrap();
        assert_eq!(gpt54.context_window, 1_050_000);
        assert_eq!(gpt54.max_output_tokens, 128_000);
        assert_eq!(gpt54.default_effort.as_deref(), Some("none"));
        assert_eq!(gpt54.long_context_threshold, Some(272_000));

        let flash_v41 = lookup_preset("deepseek-v4.1-flash").unwrap();
        assert_eq!(flash_v41.context_window, 1_048_576);
        assert_eq!(flash_v41.max_output_tokens, 393_216);
        assert_eq!(flash_v41.min_output_tokens, Some(8_192));
        assert_eq!(
            flash_v41.image_input,
            Some(crate::media::visual_artifacts::ImageCapability::Supported)
        );
        assert_eq!(flash_v41.forced_api_type.as_deref(), Some("openai-completions"));
        assert_eq!(
            lookup_preset("aliyun-token-plan/deepseek-v4.1-flash-1017"),
            Some(flash_v41)
        );

        assert!(lookup_preset("custom-local-model").is_none());
    }

    #[test]
    fn family_inheritance_and_vendor_relay_helpers_work() {
        // Explicit 6.3 additions match exactly.
        let astra63 = lookup_preset_resolved(Some("openai"), "gpt-6.3-astra").unwrap();
        assert_eq!(astra63.match_kind, PresetMatchKind::Exact);
        assert_eq!(astra63.vendor_id, "openai");
        assert_eq!(astra63.preset.context_window, 1_050_000);
        assert_eq!(astra63.preset.cost.as_ref().unwrap().input, 8.0);

        // Future unseen versions inherit the latest sibling in the same official family.
        let astra64 = lookup_preset_resolved(Some("openai"), "gpt-6.4-astra").unwrap();
        assert_eq!(astra64.match_kind, PresetMatchKind::FamilyInherited);
        assert_eq!(astra64.vendor_id, "openai");
        assert_eq!(astra64.matched_model_id, "gpt-6.3-astra");
        assert_eq!(astra64.preset.context_window, 1_050_000);
        assert_eq!(astra64.preset.reasoning_efforts, vec!["low", "medium", "high", "xhigh", "max"]);

        let claude47 = lookup_preset_resolved(Some("anthropic"), "claude-opus-4-7").unwrap();
        assert_eq!(claude47.match_kind, PresetMatchKind::FamilyInherited);
        assert_eq!(claude47.matched_model_id, "claude-opus-4-6");
        assert_eq!(claude47.preset.context_window, 1_000_000);

        let gemini35 = lookup_preset_resolved(Some("google"), "gemini-3.5-pro").unwrap();
        assert_eq!(gemini35.match_kind, PresetMatchKind::FamilyInherited);
        assert_eq!(gemini35.matched_model_id, "gemini-3.1-pro");

        let ds5 = lookup_preset_resolved(Some("deepseek"), "deepseek-v5-pro").unwrap();
        assert_eq!(ds5.match_kind, PresetMatchKind::FamilyInherited);
        assert_eq!(ds5.matched_model_id, "deepseek-v4-pro");

        // Relay detection distinguishes official vs custom proxy URLs.
        assert!(!is_relay_url("openai", "https://api.openai.com/v1"));
        assert!(is_relay_url("openai", "https://sub2api.example.com/v1"));
        assert!(!is_relay_url("moonshot", "https://api.moonshot.ai/v1"));
        assert!(!is_relay_url("moonshot", "https://api.moonshot.cn/v1"));

        // Legacy vendor inference recognizes provider ID, host, or single-vendor models.
        assert_eq!(infer_vendor_id("gpt", "https://relay.example/v1", &[]), Some("openai"));
        assert_eq!(
            infer_vendor_id("sub2api", "https://relay.example/v1", &["gpt-6.3-astra".into()]),
            Some("openai")
        );
        assert_eq!(
            infer_vendor_id("local", "http://127.0.0.1:11434/v1", &["my-custom-finetune".into()]),
            None
        );
    }
}
