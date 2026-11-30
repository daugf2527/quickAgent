//! Observer Blueprint submission models, inbox persistence, deterministic auto-apply,
//! and lossless undo snapshots.
//!
//! Kept isolated from core Blueprint domain models (`model.rs`) and core Blueprint
//! storage (`store.rs`) so the Observer Blueprint pipeline can evolve or be toggled
//! independently.

use super::{
    js_modules,
    model::{
        EntityStore, Playbook, Relation, SemanticRelation, Severity, clean_anchor_path, graph_id,
    },
    store::{Store, read, write},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ObserverSubmissionStatus {
    #[default]
    Pending,
    Applied,
    Merged,
    Dismissed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct ObserverModulePayload {
    pub namespace: String,
    pub code: String,
    #[serde(default)]
    pub summary: String,
}

fn deserialize_tolerant_relation<'de, D>(deserializer: D) -> std::result::Result<Relation, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<String>::deserialize(deserializer)?;
    let norm = raw
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .replace('-', "_");
    Ok(match norm.as_str() {
        "triggers" | "trigger" | "initiates" => Relation::Triggers,
        "http" | "api" | "rpc" | "requests" | "request" => Relation::Http,
        "reads" | "read" | "queries" | "query" | "fetches" | "loads" => Relation::Reads,
        "writes" | "write" | "saves" | "persists" | "mutates" | "updates" => Relation::Writes,
        "emits" | "emit" | "publishes" | "notifies" | "events" => Relation::Emits,
        "must_sync" | "sync" | "syncs" | "synchronizes" => Relation::MustSync,
        "guards" | "guard" | "protects" | "validates" | "checks" => Relation::Guards,
        "extends" | "extend" | "inherits" => Relation::Extends,
        "composes" | "compose" | "has" | "owns" | "contains" | "aggregates" => Relation::Composes,
        // `calls`, `traces`, `invokes`, `uses`, `depends_on`, or unknown fallback cleanly to `Calls`
        _ => Relation::Calls,
    })
}

fn deserialize_tolerant_severity<'de, D>(deserializer: D) -> std::result::Result<Severity, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<String>::deserialize(deserializer)?;
    let norm = raw.as_deref().unwrap_or("").trim().to_ascii_lowercase();
    Ok(match norm.as_str() {
        "warning" | "warn" | "medium" => Severity::Warning,
        "critical" | "blocker" | "error" | "high" => Severity::Critical,
        _ => Severity::Info,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct ObserverRelationPayload {
    pub source_entity: String,
    #[serde(default)]
    pub source_port: String,
    pub target_entity: String,
    #[serde(default)]
    pub target_port: String,
    #[serde(default, deserialize_with = "deserialize_tolerant_relation")]
    pub relation: Relation,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub invariant: Option<String>,
    #[serde(default, deserialize_with = "deserialize_tolerant_severity")]
    pub severity: Severity,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct ModuleUndoSnapshot {
    pub namespace: String,
    pub previous_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct ObserverSubmission {
    pub id: String,
    pub source_task_id: String,
    #[serde(default)]
    pub source_task_title: String,
    #[serde(default)]
    pub observer_task_id: Option<String>,
    #[serde(default)]
    pub source_seq: Option<i64>,
    pub title: String,
    #[serde(default)]
    pub trigger: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub anchor_files: Vec<String>,
    #[serde(default)]
    pub environment: Vec<String>,
    #[serde(default)]
    pub pitfalls: Vec<String>,
    #[serde(default)]
    pub verify_commands: Vec<String>,
    #[serde(default)]
    pub modules: Vec<ObserverModulePayload>,
    #[serde(default)]
    pub relations: Vec<ObserverRelationPayload>,
    #[serde(default)]
    pub status: ObserverSubmissionStatus,
    #[serde(default)]
    pub merged_playbook_id: Option<String>,
    #[serde(default)]
    pub applied_action: Option<String>,
    #[serde(default)]
    pub previous_playbook: Option<Playbook>,
    #[serde(default)]
    pub applied_modules: Vec<ModuleUndoSnapshot>,
    #[serde(default)]
    pub applied_relation_ids: Vec<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct ObserverInboxStore {
    #[serde(default)]
    pub submissions: Vec<ObserverSubmission>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct ObserverSubmissionCreate {
    pub id: Option<String>,
    pub source_task_id: String,
    #[serde(default)]
    pub source_task_title: String,
    #[serde(default)]
    pub observer_task_id: Option<String>,
    #[serde(default)]
    pub source_seq: Option<i64>,
    pub title: String,
    #[serde(default)]
    pub trigger: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub anchor_files: Vec<String>,
    #[serde(default)]
    pub environment: Vec<String>,
    #[serde(default)]
    pub pitfalls: Vec<String>,
    #[serde(default)]
    pub verify_commands: Vec<String>,
    #[serde(default)]
    pub modules: Vec<ObserverModulePayload>,
    #[serde(default)]
    pub relations: Vec<ObserverRelationPayload>,
}

#[derive(Debug, Deserialize)]
pub(super) struct ObserverSubmissionPatch {
    pub status: ObserverSubmissionStatus,
    #[serde(default)]
    pub merged_playbook_id: Option<String>,
}

impl Store {
    pub fn inbox(&self) -> Result<Vec<ObserverSubmission>> {
        let _r = self.read_lock();
        let Some(dir) = self.dir(false)? else {
            return Ok(Vec::new());
        };
        let mut store: ObserverInboxStore = read(&dir, "inbox.json")?.unwrap_or_default();
        store
            .submissions
            .sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.id.cmp(&a.id)));
        Ok(store.submissions)
    }

    pub fn submit_observer_note(
        &self,
        input: ObserverSubmissionCreate,
    ) -> Result<ObserverSubmission> {
        let _w = self.write_lock();
        let title = input.title.trim().to_owned();
        ensure!(!title.is_empty(), "submission title is required");
        let source_task_id = input.source_task_id.trim().to_owned();
        ensure!(!source_task_id.is_empty(), "source_task_id is required");
        let id = match input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(id) => {
                graph_id(id)?;
                id.to_owned()
            }
            None => format!(
                "obs-{}",
                &crate::server::agent_service::uuid_like()[..8]
            ),
        };
        let clean_list = |items: Vec<String>, posix_paths: bool| -> Vec<String> {
            let mut out = Vec::new();
            for item in items {
                let trimmed = if posix_paths {
                    match clean_anchor_path(&item) {
                        Some(p) => p,
                        None => continue,
                    }
                } else {
                    item.trim().to_owned()
                };
                if !trimmed.is_empty() && !out.contains(&trimmed) {
                    out.push(trimmed);
                }
            }
            out
        };
        let now = chrono::Utc::now().to_rfc3339();
        let dir = self.dir(true)?.unwrap();
        let mut store: ObserverInboxStore = read(&dir, "inbox.json")?.unwrap_or_default();
        if let Some(existing) = store.submissions.iter_mut().find(|item| {
            item.id == id
                || (input.source_seq.is_some()
                    && item.source_task_id == source_task_id
                    && item.source_seq == input.source_seq)
        }) {
            existing.title = title;
            existing.trigger = input.trigger.trim().to_owned();
            existing.summary = input.summary.trim().to_owned();
            existing.anchor_files = clean_list(input.anchor_files, true);
            existing.environment = clean_list(input.environment, false);
            existing.pitfalls = clean_list(input.pitfalls, false);
            existing.verify_commands = clean_list(input.verify_commands, false);
            existing.modules = input.modules;
            existing.relations = input.relations;
            if !input.source_task_title.trim().is_empty() {
                existing.source_task_title = input.source_task_title.trim().to_owned();
            }
            if input.observer_task_id.is_some() {
                existing.observer_task_id = input.observer_task_id;
            }
            existing.updated_at = now;
            let updated = existing.clone();
            write(&dir, "inbox.json", &store)?;
            return Ok(updated);
        }
        let submission = ObserverSubmission {
            id,
            source_task_id,
            source_task_title: input.source_task_title.trim().to_owned(),
            observer_task_id: input.observer_task_id,
            source_seq: input.source_seq,
            title,
            trigger: input.trigger.trim().to_owned(),
            summary: input.summary.trim().to_owned(),
            anchor_files: clean_list(input.anchor_files, true),
            environment: clean_list(input.environment, false),
            pitfalls: clean_list(input.pitfalls, false),
            verify_commands: clean_list(input.verify_commands, false),
            modules: input.modules,
            relations: input.relations,
            status: ObserverSubmissionStatus::Pending,
            merged_playbook_id: None,
            applied_action: None,
            previous_playbook: None,
            applied_modules: Vec::new(),
            applied_relation_ids: Vec::new(),
            created_at: now.clone(),
            updated_at: now,
        };
        store.submissions.push(submission.clone());
        store
            .submissions
            .sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.id.cmp(&a.id)));
        store.submissions.truncate(80);
        write(&dir, "inbox.json", &store)?;
        Ok(submission)
    }

    /// Deterministically auto-apply an observer `blueprint-note` directly into the
    /// live workspace blueprint (Playbook upsert + optional pure-JS class modules +
    /// optional semantic KG relations) with full undo snapshots and smart dedup.
    pub fn apply_observer_note(
        &self,
        input: ObserverSubmissionCreate,
    ) -> Result<serde_json::Value> {
        let _w = self.write_lock();
        let title = input.title.trim().to_owned();
        ensure!(!title.is_empty(), "submission title is required");
        let source_task_id = input.source_task_id.trim().to_owned();
        ensure!(!source_task_id.is_empty(), "source_task_id is required");

        // Pre-validate all pure-JS modules with SWC before mutating any state,
        // and collect their declared anchors & static rules so pure-JS notes need zero JSON duplication.
        let mut js_anchors = Vec::new();
        let mut js_rules = Vec::new();
        for module in &input.modules {
            let parsed = js_modules::parse_js_module(&module.namespace, &module.code)?;
            for cls in parsed.classes {
                js_anchors.extend(cls.anchors);
                js_rules.extend(cls.rules);
            }
        }

        let clean_strings = |items: Vec<String>| -> Vec<String> {
            let mut out = Vec::new();
            for item in items {
                let s = item.trim().to_owned();
                if !s.is_empty() && !out.contains(&s) {
                    out.push(s);
                }
            }
            out
        };
        let clean_anchors = |items: Vec<String>| -> Vec<String> {
            let mut out = Vec::new();
            for item in items {
                if let Some(p) = clean_anchor_path(&item)
                    && !out.contains(&p)
                {
                    out.push(p);
                }
            }
            out
        };
        let merge_vec = |base: &mut Vec<String>, incoming: &[String]| {
            for item in incoming {
                if !item.is_empty() && !base.contains(item) {
                    base.push(item.clone());
                }
            }
        };

        let mut anchor_files = clean_anchors(input.anchor_files);
        merge_vec(&mut anchor_files, &clean_anchors(js_anchors));
        let environment = clean_strings(input.environment);
        let mut pitfalls = clean_strings(input.pitfalls);
        merge_vec(&mut pitfalls, &clean_strings(js_rules));
        let verify_commands = clean_strings(input.verify_commands);
        let now = chrono::Utc::now().to_rfc3339();

        let bp_dir = self.dir(true)?.unwrap();
        if read::<EntityStore>(&bp_dir, "entities.json")?.is_none() {
            write(&bp_dir, "entities.json", &EntityStore::default())?;
        }
        let mut manifest = self.manifest_unlocked()?.unwrap_or_default();
        let pb_dir = self.playbooks(true)?.unwrap();

        // Load existing playbooks to find smart dedup match:
        // Priority 1: same source_task_id
        // Priority 2: anchor_files Jaccard >= 0.6 (when non-empty)
        // Priority 3: normalized title equality
        let mut existing_playbooks: Vec<Playbook> = Vec::new();
        for sum in &manifest.playbooks {
            if let Some(pb) = read::<Playbook>(&pb_dir, &format!("{}.json", sum.id))? {
                existing_playbooks.push(pb);
            }
        }
        let norm_title = |s: &str| -> String {
            s.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(|c| c.to_lowercase())
                .collect()
        };
        let target_title_norm = norm_title(&title);
        let anchor_set: BTreeSet<&str> = anchor_files.iter().map(String::as_str).collect();
        let anchor_jaccard = |pb: &Playbook| -> f64 {
            if anchor_set.is_empty() || pb.anchor_files.is_empty() {
                return 0.0;
            }
            let other: BTreeSet<&str> = pb.anchor_files.iter().map(String::as_str).collect();
            let inter = anchor_set.intersection(&other).count();
            let union = anchor_set.union(&other).count();
            if union == 0 {
                0.0
            } else {
                inter as f64 / union as f64
            }
        };

        let matched = existing_playbooks
            .iter()
            .find(|pb| {
                pb.source_task_id.as_deref() == Some(source_task_id.as_str())
                    || pb.source_tasks.iter().any(|t| t == &source_task_id)
            })
            .or_else(|| {
                existing_playbooks
                    .iter()
                    .find(|pb| anchor_jaccard(pb) >= 0.6)
            })
            .or_else(|| {
                existing_playbooks.iter().find(|pb| {
                    !target_title_norm.is_empty() && norm_title(&pb.title) == target_title_norm
                })
            })
            .cloned();

        let (mut playbook, created, previous_playbook) = if let Some(prev) = matched {
            let mut next = prev.clone();
            if !input.trigger.trim().is_empty() {
                next.trigger = input.trigger.trim().to_owned();
            }
            if !input.summary.trim().is_empty() {
                next.summary = input.summary.trim().to_owned();
            }
            merge_vec(&mut next.anchor_files, &anchor_files);
            merge_vec(&mut next.environment, &environment);
            merge_vec(&mut next.pitfalls, &pitfalls);
            merge_vec(&mut next.verify_commands, &verify_commands);
            if !next.source_tasks.contains(&source_task_id) {
                next.source_tasks.push(source_task_id.clone());
            }
            if next.source.is_none() {
                next.source = Some("observer_auto".into());
            }
            next.source_task_id = Some(source_task_id.clone());
            next.auto_applied_at = Some(now.clone());
            next.updated_at = now.clone();
            (next, false, Some(prev))
        } else {
            let slug: String = title
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() {
                        c.to_ascii_lowercase()
                    } else {
                        '-'
                    }
                })
                .collect::<String>()
                .split('-')
                .filter(|s| !s.is_empty())
                .take(4)
                .collect::<Vec<_>>()
                .join("-");
            let suffix = &crate::server::agent_service::uuid_like()[..6];
            let pb_id = if slug.is_empty() {
                format!("pb-obs-{suffix}")
            } else {
                format!("pb-obs-{}-{suffix}", &slug[..slug.len().min(32)])
            };
            let next = Playbook {
                id: pb_id,
                title: title.clone(),
                trigger: input.trigger.trim().to_owned(),
                summary: input.summary.trim().to_owned(),
                code: String::new(),
                anchor_files: anchor_files.clone(),
                related_entities: Vec::new(),
                related_graphs: Vec::new(),
                verify_commands: verify_commands.clone(),
                environment: environment.clone(),
                pitfalls: pitfalls.clone(),
                source_tasks: vec![source_task_id.clone()],
                pinned: false,
                source: Some("observer_auto".into()),
                source_task_id: Some(source_task_id.clone()),
                auto_applied_at: Some(now.clone()),
                updated_at: now.clone(),
            };
            (next, true, None)
        };

        // Write optional pure-JS class modules and capture undo snapshots.
        let mut applied_modules = Vec::new();
        let mut updated_namespaces = Vec::new();
        for module in &input.modules {
            let (dot_ns, _) = js_modules::normalize_namespace(&module.namespace)?;
            let prev_code = self.read_js_module_unlocked(&dot_ns)?.map(|m| m.code);
            let parsed = self.write_js_module_unlocked(&dot_ns, &module.code)?;
            for cls in &parsed.classes {
                if !playbook.related_entities.contains(&cls.id) {
                    playbook.related_entities.push(cls.id.clone());
                }
            }
            applied_modules.push(ModuleUndoSnapshot {
                namespace: dot_ns.clone(),
                previous_code: prev_code,
            });
            updated_namespaces.push(dot_ns);
        }

        // Write optional explicit semantic KG relations.
        let mut applied_relation_ids = Vec::new();
        if !input.relations.is_empty() {
            let mut rel_store = self.relations_unlocked()?;
            for rel in &input.relations {
                let src = rel.source_entity.trim().to_owned();
                let dst = rel.target_entity.trim().to_owned();
                if src.is_empty() || dst.is_empty() {
                    continue;
                }
                let exists = rel_store.relations.iter().any(|r| {
                    r.source_entity == src
                        && r.source_port == rel.source_port
                        && r.target_entity == dst
                        && r.target_port == rel.target_port
                        && r.relation == rel.relation
                });
                if !exists {
                    let rel_id =
                        format!("rel-obs-{}", &crate::server::agent_service::uuid_like()[..8]);
                    rel_store.relations.push(SemanticRelation {
                        id: rel_id.clone(),
                        source_entity: src,
                        source_port: rel.source_port.clone(),
                        target_entity: dst,
                        target_port: rel.target_port.clone(),
                        relation: rel.relation,
                        label: rel.label.clone(),
                        invariant: rel.invariant.clone(),
                        severity: rel.severity,
                        source: Some("observer_auto".into()),
                    });
                    applied_relation_ids.push(rel_id);
                }
            }
            write(&bp_dir, "relations.json", &rel_store)?;
        }

        write(&pb_dir, &format!("{}.json", playbook.id), &playbook)?;
        manifest.playbooks.retain(|p| p.id != playbook.id);
        manifest.playbooks.push(playbook.summary_entry());

        // Enforce cap of 30 unpinned observer_auto playbooks to prevent context bloat.
        let mut auto_unpinned: Vec<(String, String)> = manifest
            .playbooks
            .iter()
            .filter(|p| !p.pinned && p.source.as_deref() == Some("observer_auto"))
            .map(|p| (p.id.clone(), p.updated_at.clone()))
            .collect();
        if auto_unpinned.len() > 30 {
            auto_unpinned.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
            let to_evict = auto_unpinned.len() - 30;
            for (evict_id, _) in auto_unpinned.into_iter().take(to_evict) {
                let _ = pb_dir.remove_file(format!("{evict_id}.json"));
                manifest.playbooks.retain(|p| p.id != evict_id);
            }
        }
        self.save_manifest(manifest, None, None)?;

        // Record audit & undo snapshot in inbox.json as `status: "applied"`.
        let sub_id = match input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(id) => {
                graph_id(id)?;
                id.to_owned()
            }
            None => format!("obs-{}", &crate::server::agent_service::uuid_like()[..8]),
        };
        let mut inbox_store: ObserverInboxStore = read(&bp_dir, "inbox.json")?.unwrap_or_default();
        let applied_action = if created { "created" } else { "merged" }.to_owned();
        let submission = if let Some(existing) = inbox_store.submissions.iter_mut().find(|item| {
            item.id == sub_id
                || (item.source_task_id == source_task_id
                    && norm_title(&item.title) == target_title_norm)
        }) {
            existing.title = title;
            existing.trigger = input.trigger.trim().to_owned();
            existing.summary = input.summary.trim().to_owned();
            existing.anchor_files = anchor_files;
            existing.environment = environment;
            existing.pitfalls = pitfalls;
            existing.verify_commands = verify_commands;
            existing.modules = input.modules;
            existing.relations = input.relations;
            existing.status = ObserverSubmissionStatus::Applied;
            existing.merged_playbook_id = Some(playbook.id.clone());
            existing.applied_action = Some(applied_action);
            existing.previous_playbook = previous_playbook;
            existing.applied_modules = applied_modules;
            existing.applied_relation_ids = applied_relation_ids.clone();
            existing.updated_at = now;
            existing.clone()
        } else {
            let sub = ObserverSubmission {
                id: sub_id,
                source_task_id,
                source_task_title: input.source_task_title.trim().to_owned(),
                observer_task_id: input.observer_task_id,
                source_seq: input.source_seq,
                title,
                trigger: input.trigger.trim().to_owned(),
                summary: input.summary.trim().to_owned(),
                anchor_files,
                environment,
                pitfalls,
                verify_commands,
                modules: input.modules,
                relations: input.relations,
                status: ObserverSubmissionStatus::Applied,
                merged_playbook_id: Some(playbook.id.clone()),
                applied_action: Some(applied_action),
                previous_playbook,
                applied_modules,
                applied_relation_ids: applied_relation_ids.clone(),
                created_at: now.clone(),
                updated_at: now,
            };
            inbox_store.submissions.push(sub.clone());
            sub
        };
        inbox_store
            .submissions
            .sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.id.cmp(&a.id)));
        inbox_store.submissions.truncate(80);
        write(&bp_dir, "inbox.json", &inbox_store)?;

        Ok(serde_json::json!({
            "submission": submission,
            "playbook": playbook,
            "created": created,
            "updated_modules": updated_namespaces,
            "added_relations": applied_relation_ids.len()
        }))
    }

    /// Undo an auto-applied observer submission safely (never deletes pinned user playbooks).
    pub fn undo_observer_note(&self, id: &str) -> Result<ObserverSubmission> {
        let _w = self.write_lock();
        graph_id(id)?;
        let bp_dir = self.dir(false)?.context("blueprint inbox not found")?;
        let mut inbox_store: ObserverInboxStore = read(&bp_dir, "inbox.json")?.unwrap_or_default();
        let pos = inbox_store
            .submissions
            .iter()
            .position(|item| item.id == id)
            .context("observer submission not found")?;
        let mut sub = inbox_store.submissions[pos].clone();

        // 1. Rollback Playbook change.
        if let Some(pb_id) = sub.merged_playbook_id.clone()
            && let Some(mut manifest) = self.manifest_unlocked()?
            && let Some(pb_dir) = self.playbooks(false)?
        {
            let current_pb = read::<Playbook>(&pb_dir, &format!("{pb_id}.json"))?;
            let is_pinned = current_pb.as_ref().is_some_and(|p| p.pinned);
            if !is_pinned {
                if let Some(prev) = sub.previous_playbook.take() {
                    write(&pb_dir, &format!("{pb_id}.json"), &prev)?;
                    manifest.playbooks.retain(|p| p.id != pb_id);
                    manifest.playbooks.push(prev.summary_entry());
                    self.save_manifest(manifest, None, None)?;
                } else if sub.applied_action.as_deref() == Some("created") {
                    let _ = pb_dir.remove_file(format!("{pb_id}.json"));
                    manifest.playbooks.retain(|p| p.id != pb_id);
                    self.save_manifest(manifest, None, None)?;
                }
            }
        }

        // 2. Rollback JS module snapshots.
        for snap in sub.applied_modules.drain(..) {
            if let Some(prev_code) = snap.previous_code {
                let _ = self.write_js_module_unlocked(&snap.namespace, &prev_code);
            } else {
                let _ = self.delete_js_module_unlocked(&snap.namespace);
            }
        }

        // 3. Remove semantic relations added by this submission.
        if !sub.applied_relation_ids.is_empty() {
            let mut rel_store = self.relations_unlocked()?;
            let to_remove: BTreeSet<String> = sub.applied_relation_ids.drain(..).collect();
            rel_store.relations.retain(|r| !to_remove.contains(&r.id));
            write(&bp_dir, "relations.json", &rel_store)?;
        }

        sub.status = ObserverSubmissionStatus::Dismissed;
        sub.updated_at = chrono::Utc::now().to_rfc3339();
        inbox_store.submissions[pos] = sub.clone();
        write(&bp_dir, "inbox.json", &inbox_store)?;
        Ok(sub)
    }

    /// Batch-apply all historical `Pending` inbox submissions in chronological order.
    pub fn apply_all_pending_inbox(&self) -> Result<serde_json::Value> {
        let pending: Vec<ObserverSubmission> = self
            .inbox()?
            .into_iter()
            .filter(|s| s.status == ObserverSubmissionStatus::Pending)
            .rev()
            .collect();
        let mut applied = 0usize;
        let mut errors = Vec::new();
        for item in pending {
            let res = self.apply_observer_note(ObserverSubmissionCreate {
                id: Some(item.id.clone()),
                source_task_id: item.source_task_id,
                source_task_title: item.source_task_title,
                observer_task_id: item.observer_task_id,
                source_seq: item.source_seq,
                title: item.title,
                trigger: item.trigger,
                summary: item.summary,
                anchor_files: item.anchor_files,
                environment: item.environment,
                pitfalls: item.pitfalls,
                verify_commands: item.verify_commands,
                modules: item.modules,
                relations: item.relations,
            });
            match res {
                Ok(_) => applied += 1,
                Err(err) => errors.push(format!("{}: {err}", item.id)),
            }
        }
        Ok(serde_json::json!({
            "applied": applied,
            "errors": errors
        }))
    }

    pub fn update_observer_note_status(
        &self,
        id: &str,
        patch: ObserverSubmissionPatch,
    ) -> Result<ObserverSubmission> {
        let _w = self.write_lock();
        graph_id(id)?;
        let dir = self.dir(false)?.context("blueprint inbox not found")?;
        let mut store: ObserverInboxStore = read(&dir, "inbox.json")?.unwrap_or_default();
        let entry = store
            .submissions
            .iter_mut()
            .find(|item| item.id == id)
            .context("observer submission not found")?;
        entry.status = patch.status;
        if let Some(pb) = patch.merged_playbook_id {
            entry.merged_playbook_id = Some(pb);
        }
        entry.updated_at = chrono::Utc::now().to_rfc3339();
        let updated = entry.clone();
        write(&dir, "inbox.json", &store)?;
        Ok(updated)
    }

    pub fn delete_observer_note(&self, id: &str) -> Result<()> {
        let _w = self.write_lock();
        graph_id(id)?;
        let Some(dir) = self.dir(false)? else {
            return Ok(());
        };
        let mut store: ObserverInboxStore = read(&dir, "inbox.json")?.unwrap_or_default();
        let before = store.submissions.len();
        store.submissions.retain(|item| item.id != id);
        if store.submissions.len() != before {
            write(&dir, "inbox.json", &store)?;
        }
        Ok(())
    }
}
