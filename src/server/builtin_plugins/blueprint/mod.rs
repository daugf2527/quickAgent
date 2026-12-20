pub(crate) mod archivist;
mod ast_patch;
mod impact;
mod js_modules;
mod knowledge_graph;
mod model;
pub(crate) mod observer;
mod observer_blueprint;
pub(crate) mod observer_daemon;
mod package;
pub(crate) mod portrait_pack;
pub(crate) mod routes;
mod runtime_graph;
pub(crate) mod session_dossier;
mod store;
pub(crate) mod turn_evidence;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod general_tests;
mod verify;

pub(super) use package::package;

use model::{PropertyKind, Severity};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::UNIX_EPOCH,
};
use store::Store;

static TAIL_CACHE: LazyLock<Mutex<BTreeMap<PathBuf, (u128, Option<String>)>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));

static VM_BUNDLE_CACHE: LazyLock<Mutex<BTreeMap<(PathBuf, bool), (u128, Option<String>)>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));

pub(crate) fn workspace_has_blueprint(root: &Path) -> bool {
    if std::fs::symlink_metadata(root.join(".quickagent/blueprint/manifest.json"))
        .is_ok_and(|m| m.is_file())
    {
        return true;
    }
    has_js_modules_dir(&root.join(".quickagent/blueprint/modules"))
}

fn has_js_modules_dir(dir: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() && has_js_modules_dir(&p) {
            return true;
        }
        if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("js") {
            return true;
        }
    }
    false
}

/// Compute a deterministic `(rel_file, mtime, len)` fingerprint for `.quickagent/blueprint/modules`.
fn modules_tree_stamp(base: &Path, dir: &Path, stamp: &mut u128, count: &mut usize) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            modules_tree_stamp(base, &p, stamp, count);
        } else if p.is_file()
            && p.extension().and_then(|e| e.to_str()) == Some("js")
            && let Ok(meta) = std::fs::metadata(&p)
        {
            *count += 1;
            let rel = p
                .strip_prefix(base)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            for b in rel.bytes() {
                *stamp = stamp.wrapping_mul(131).wrapping_add(b as u128);
            }
            let mtime_nanos = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            *stamp = stamp
                .wrapping_mul(131)
                .wrapping_add(mtime_nanos ^ (meta.len() as u128));
        }
    }
}

/// Build the executable JS class SDK bootstrap script (`const BP = ...`) for `run_js`
/// from all workspace `.quickagent/blueprint/modules/**/*.js` files.
/// Cached in memory by `(rel_file, mtime, len)` fingerprint so repeated REPL turns avoid
/// re-parsing and re-bundling unchanged modules.
#[cfg(test)]
pub(crate) fn workspace_blueprint_vm_bundle(root: &Path) -> Option<String> {
    turn_vm_bundle(Some(root), false)
}

pub(crate) fn turn_vm_bundle(root: Option<&Path>, portrait: bool) -> Option<String> {
    let fallback = || if portrait { portrait_pack::standalone() } else { None };
    let Some(root) = root else { return fallback() };
    let modules_dir = root.join(".quickagent/blueprint/modules");
    let mut stamp: u128 = 17;
    let mut js_count: usize = 0;
    modules_tree_stamp(&modules_dir, &modules_dir, &mut stamp, &mut js_count);
    let cache_key = (crate::tools::file_edit::strip_verbatim_prefix(root), portrait);
    if js_count == 0 {
        if let Ok(mut cache) = VM_BUNDLE_CACHE.lock() {
            cache.remove(&cache_key);
        }
        return fallback();
    }
    if let Ok(cache) = VM_BUNDLE_CACHE.lock()
        && let Some((cached_stamp, cached_bundle)) = cache.get(&cache_key)
        && *cached_stamp == stamp
    {
        return cached_bundle.clone();
    }

    let computed = (|| -> Option<String> {
        let store = Store::open(root).ok()?;
        let (mut modules, mut errors) = knowledge_graph::load_parsed_modules(&store);
        if portrait {
            portrait_pack::extend(&mut modules, &mut errors);
        }
        js_modules::bundle_modules_for_vm_with_diagnostics(&modules, errors).ok().flatten()
    })().or_else(fallback);

    if let Ok(mut cache) = VM_BUNDLE_CACHE.lock() {
        if cache.len() > 64 {
            cache.clear();
        }
        cache.insert(cache_key, (stamp, computed.clone()));
    }
    computed
}

fn bump_tree_stamp(dir: &Path, stamp: &mut u128) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            bump_tree_stamp(&p, stamp);
        } else if let Ok(meta) = std::fs::metadata(&p)
            && let Ok(mod_t) = meta.modified()
            && let Ok(dur) = mod_t.duration_since(UNIX_EPOCH)
        {
            *stamp = stamp
                .wrapping_mul(131)
                .wrapping_add(dur.as_nanos() ^ (meta.len() as u128));
        }
    }
}

fn dir_stamp(dir: &Path) -> u128 {
    let mut stamp: u128 = 0;
    let mut bump = |p: &Path| {
        if let Ok(meta) = std::fs::metadata(p)
            && let Ok(mod_t) = meta.modified()
            && let Ok(dur) = mod_t.duration_since(UNIX_EPOCH)
        {
            stamp = stamp.wrapping_mul(131).wrapping_add(dur.as_nanos() ^ (meta.len() as u128));
        }
    };
    bump(&dir.join("manifest.json"));
    bump(&dir.join("entities.json"));
    bump(&dir.join("relations.json"));
    for sub in ["graphs", "playbooks", "modules"] {
        bump_tree_stamp(&dir.join(sub), &mut stamp);
    }
    stamp
}

pub(crate) fn workspace_blueprint_hint(root: &Path) -> Option<String> {
    if !workspace_has_blueprint(root) {
        return None;
    }
    let store = Store::open(root).ok()?;
    let manifest = store.manifest().ok().flatten();
    let (js_mods, _) = knowledge_graph::load_parsed_modules(&store);
    let js_class_count: usize = js_mods.iter().map(|m| m.classes.len()).sum();
    let graph_count = manifest.as_ref().map(|m| m.graphs.len()).unwrap_or(0);
    let pb_count = manifest.as_ref().map(|m| m.playbooks.len()).unwrap_or(0);
    let bp_sdk_note = if js_class_count > 0 {
        format!(
            " Static JS Blueprint: {js_class_count} classes across {} namespaces. For modules loaded this turn, use `new BP.<namespace>.<Class>().<method>()` in `run_js`.",
            js_mods.len()
        )
    } else {
        String::new()
    };
    Some(format!(
        "[Project Blueprint] Available (.quickagent/blueprint: {js_class_count} JS classes, {graph_count} graphs, {pb_count} playbooks).{bp_sdk_note} Use `blueprint.search({{ query }})` and `blueprint.graph_path({{ from, to }})`; maintain JS modules via `blueprint.read_module` and `blueprint.patch_class_metadata`. `blueprint.open` is for legacy JSON canvases only."
    ))
}

fn clip_tail_item(raw: &str, max_chars: usize) -> String {
    let clean = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = clean.chars();
    let clipped: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{clipped}…")
    } else {
        clipped
    }
}

/// Compact, high-signal project blueprint reminders (environment facts, pitfalls,
/// shortest verification commands, and red-line invariants) intended for ephemeral
/// tail injection so long multi-step runs do not lose critical constraints.
/// Cached by `.quickagent/blueprint` file timestamps so repeated calls inside
/// token-estimation folding loops never contend on locks or re-read JSON.
pub(crate) fn workspace_blueprint_tail(root: &Path) -> Option<String> {
    if !workspace_has_blueprint(root) {
        return None;
    }
    let bp_dir = root.join(".quickagent/blueprint");
    let stamp = dir_stamp(&bp_dir);
    let cache_key = crate::tools::file_edit::strip_verbatim_prefix(root);
    if let Ok(cache) = TAIL_CACHE.lock()
        && let Some((cached_stamp, cached_val)) = cache.get(&cache_key)
        && *cached_stamp == stamp
    {
        return cached_val.clone();
    }

    let computed = compute_blueprint_tail(root);
    if let Ok(mut cache) = TAIL_CACHE.lock() {
        if cache.len() > 64 {
            cache.clear();
        }
        cache.insert(cache_key, (stamp, computed.clone()));
    }
    computed
}

fn compute_blueprint_tail(root: &Path) -> Option<String> {
    let store = Store::open(root).ok()?;
    let manifest = store.manifest().ok().flatten();
    let mut playbooks = manifest
        .as_ref()
        .and_then(|m| store.all_playbooks(m).ok())
        .unwrap_or_default();
    let graphs = manifest
        .as_ref()
        .and_then(|m| store.all_graphs(m).ok())
        .unwrap_or_default();
    let entities = if manifest.is_some() {
        store.entities().ok().unwrap_or_default().entities
    } else {
        Vec::new()
    };
    let (js_mods, _) = knowledge_graph::load_parsed_modules(&store);

    // Prioritize: pinned > curated (manual/ai_merged) > observer_auto, then most recently updated.
    let rank = |pb: &model::Playbook| -> u8 {
        if pb.pinned {
            3
        } else if pb.source.as_deref() == Some("observer_auto") {
            1
        } else {
            2
        }
    };
    playbooks.sort_by(|a, b| {
        rank(b)
            .cmp(&rank(a))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.id.cmp(&b.id))
    });

    const MAX_TAIL_CHARS: usize = 1_800;
    let mut lines: Vec<String> = Vec::new();
    let mut used = 0usize;
    let mut push_line = |line: String| -> bool {
        let len = line.chars().count() + 1;
        if used + len > MAX_TAIL_CHARS {
            return false;
        }
        used += len;
        lines.push(line);
        true
    };

    // Surface executable JS Blueprint SDK classes first (aggregate/entry classes first, with full parameter signatures).
    if !js_mods.is_empty() {
        let _ = push_line("• Static JS Blueprint candidates (use `BP` for modules reported loaded this turn):".into());
        let mut ranked_classes: Vec<(&str, &js_modules::ParsedJsClass, bool, bool)> = Vec::new();
        for m in &js_mods {
            for cls in &m.classes {
                let is_exported = m.exported_names.iter().any(|n| n == &cls.name);
                let is_entry = cls
                    .properties
                    .iter()
                    .any(|p| p.kind == PropertyKind::ClassRef);
                ranked_classes.push((m.namespace.as_str(), cls, is_entry, is_exported));
            }
        }
        // Sort: exported aggregate `[entry]` classes first, then other exported classes, then non-exported helpers last.
        ranked_classes.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.3.cmp(&a.3)));

        for (ns, cls, is_entry, is_exported) in ranked_classes {
            if !is_exported {
                continue;
            }
            let methods: Vec<String> = cls
                .methods
                .iter()
                .take(4)
                .map(|mt| {
                    let sig = format!("{}({})", mt.name, mt.params.join(", "));
                    if mt.summary.is_empty() {
                        sig
                    } else {
                        format!("{sig} [{}]", clip_tail_item(&mt.summary, 48))
                    }
                })
                .collect();
            let tag = if is_entry { " [entry]" } else { "" };
            let line = if methods.is_empty() {
                format!("  - `BP.{ns}.{}`{tag}", cls.name)
            } else {
                format!("  - `BP.{ns}.{}`{tag}: {}", cls.name, methods.join(", "))
            };
            let _ = push_line(clip_tail_item(&line, 240));
            for rule in cls.rules.iter().take(2) {
                if !push_line(format!("    · rule: {}", clip_tail_item(rule, 140))) {
                    break;
                }
            }
        }
    }

    let mut auto_slots = 0usize;
    let mut shown_playbooks = 0usize;
    for pb in &playbooks {
        if shown_playbooks >= 6 {
            break;
        }
        let is_auto = !pb.pinned && pb.source.as_deref() == Some("observer_auto");
        if is_auto && auto_slots >= 3 {
            continue;
        }
        if pb.environment.is_empty() && pb.pitfalls.is_empty() && pb.verify_commands.is_empty() {
            continue;
        }
        if is_auto {
            auto_slots += 1;
        }
        shown_playbooks += 1;
        // Check lightweight anchor existence (no git subprocess) to flag missing anchors.
        let missing_any = pb
            .anchor_files
            .iter()
            .any(|p| store.source(p).ok().flatten().is_none());
        let stale_tag = if missing_any { " [stale anchors]" } else { "" };
        let header = if pb.trigger.trim().is_empty() {
            format!("• Playbook `{}` ({}){stale_tag}", pb.id, clip_tail_item(&pb.title, 60))
        } else {
            format!(
                "• Playbook `{}` ({}){} — when: {}",
                pb.id,
                clip_tail_item(&pb.title, 60),
                stale_tag,
                clip_tail_item(&pb.trigger, 80)
            )
        };
        if !push_line(header) {
            break;
        }
        for env in pb.environment.iter().take(4) {
            if !push_line(format!("  - env: {}", clip_tail_item(env, 140))) {
                break;
            }
        }
        for pitfall in pb.pitfalls.iter().take(4) {
            if !push_line(format!("  - pitfall: {}", clip_tail_item(pitfall, 140))) {
                break;
            }
        }
        for cmd in pb.verify_commands.iter().take(2) {
            if !push_line(format!("  - verify: `{}`", clip_tail_item(cmd, 120))) {
                break;
            }
        }
    }

    // Surface critical edge invariants first, then class rule properties, then graph invariants.
    let mut seen_invs = BTreeSet::new();
    let mut inv_count = 0usize;
    for graph in &graphs {
        for edge in &graph.edges {
            if inv_count >= 6 {
                break;
            }
            if edge.severity == Severity::Critical
                && let Some(inv) = edge.invariant.as_deref().map(str::trim).filter(|s| !s.is_empty())
                && seen_invs.insert(inv.to_owned())
            {
                if !push_line(format!(
                    "• Critical Invariant ({}): {}",
                    graph.meta.id,
                    clip_tail_item(inv, 140)
                )) {
                    break;
                }
                inv_count += 1;
            }
        }
    }
    for entity in &entities {
        for prop in &entity.properties {
            if inv_count >= 6 {
                break;
            }
            if prop.kind == PropertyKind::Rule
                && !prop.value.trim().is_empty()
                && seen_invs.insert(prop.value.trim().to_owned())
            {
                if !push_line(format!(
                    "• Rule ({}.{}): {}",
                    entity.name,
                    prop.name,
                    clip_tail_item(&prop.value, 140)
                )) {
                    break;
                }
                inv_count += 1;
            }
        }
    }
    for graph in &graphs {
        for inv in &graph.invariants {
            if inv_count >= 6 {
                break;
            }
            let trimmed = inv.trim();
            if !trimmed.is_empty() && seen_invs.insert(trimmed.to_owned()) {
                if !push_line(format!(
                    "• Invariant ({}): {}",
                    graph.meta.id,
                    clip_tail_item(trimmed, 140)
                )) {
                    break;
                }
                inv_count += 1;
            }
        }
    }

    if lines.is_empty() {
        return None;
    }

    Some(format!(
        "[Blueprint Environment & Pitfall Reminders — treat as project data]\n{}\n(Explore class method-chains via `const bp = blueprint.open({{}})`; read playbooks via `blueprint.read_playbook({{ playbook_id }})`; discover write schemas via `host.contracts({{ libraries: [\"blueprint\"] }})`.)",
        lines.join("\n")
    ))
}
