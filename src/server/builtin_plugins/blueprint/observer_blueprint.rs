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
use sha2::{Digest, Sha256};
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied_code_sha256: Option<String>,
}

fn module_hash(code: &str) -> String {
    format!("{:x}", Sha256::digest(code.as_bytes()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ObserverSourceEvent {
    observer_task_id: Option<String>,
    seq: i64,
}

impl ObserverSourceEvent {
    fn matches(&self, observer_task_id: Option<&str>, seq: i64) -> bool {
        self.seq == seq && same_observer_session(self.observer_task_id.as_deref(), observer_task_id)
    }
}

fn same_observer_session(a: Option<&str>, b: Option<&str>) -> bool {
    // Observer event sequences are session-local. Where a legacy caller or row
    // lacks the session, retain the old task/seq replay behavior.
    a.is_none() || b.is_none() || a == b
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
    // An older row's ID alone cannot prove it was supplied by the caller.
    #[serde(default)]
    explicit_id: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    previous_source_events: Vec<ObserverSourceEvent>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct ObserverInboxStore {
    #[serde(default)]
    pub submissions: Vec<ObserverSubmission>,
    // Keep replay protection when applied rows are deleted or age out of the UI.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    retired_applies: Vec<RetiredObserverApply>,
}

#[derive(Debug, Serialize, Deserialize)]
struct RetiredObserverApply {
    id: String,
    source_task_id: String,
    source_events: Vec<ObserverSourceEvent>,
}

#[derive(Debug, Clone, Copy)]
enum InboxMatch {
    New,
    Revise(usize),
    Replay(usize),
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

fn explicit_id(input: &ObserverSubmissionCreate) -> Result<Option<&str>> {
    let id = input.id.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if let Some(id) = id {
        graph_id(id)?;
    }
    Ok(id)
}

fn clean_list(items: Vec<String>, posix_paths: bool) -> Vec<String> {
    let mut out = Vec::new();
    for item in items {
        let value = if posix_paths {
            let Some(path) = clean_anchor_path(&item) else {
                continue;
            };
            path
        } else {
            item.trim().to_owned()
        };
        if !value.is_empty() && !out.contains(&value) {
            out.push(value);
        }
    }
    out
}

impl ObserverSubmission {
    fn from_input(input: ObserverSubmissionCreate, previous: Option<&Self>) -> Result<Self> {
        let title = input.title.trim().to_owned();
        ensure!(!title.is_empty(), "submission title is required");
        let source_task_id = input.source_task_id.trim().to_owned();
        ensure!(!source_task_id.is_empty(), "source_task_id is required");
        let id = explicit_id(&input)?.map(str::to_owned);
        let explicit_id = id.is_some();
        let id = id.unwrap_or_else(|| format!("obs-{}", crate::server::agent_service::uuid_like()));
        let now = chrono::Utc::now().to_rfc3339();
        let mut previous_source_events = Vec::new();
        let mut source_task_title = input.source_task_title.trim().to_owned();
        let mut observer_task_id = input.observer_task_id;
        let created_at = if let Some(previous) = previous {
            previous_source_events.clone_from(&previous.previous_source_events);
            previous_source_events.extend(previous.source_event());
            if source_task_title.is_empty() {
                source_task_title.clone_from(&previous.source_task_title);
            }
            if observer_task_id.is_none() {
                observer_task_id.clone_from(&previous.observer_task_id);
            }
            previous.created_at.clone()
        } else {
            now.clone()
        };
        Ok(Self {
            id,
            source_task_id,
            source_task_title,
            observer_task_id,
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
            merged_playbook_id: previous.and_then(|item| item.merged_playbook_id.clone()),
            applied_action: None,
            previous_playbook: None,
            applied_modules: Vec::new(),
            applied_relation_ids: Vec::new(),
            created_at,
            updated_at: now,
            explicit_id,
            previous_source_events,
        })
    }

    fn source_event(&self) -> Option<ObserverSourceEvent> {
        self.source_seq.map(|seq| ObserverSourceEvent {
            observer_task_id: self.observer_task_id.clone(),
            seq,
        })
    }

    fn has_apply_history(&self) -> bool {
        self.status == ObserverSubmissionStatus::Applied
            || self.applied_action.is_some()
            || self.previous_playbook.is_some()
            || !self.applied_modules.is_empty()
            || !self.applied_relation_ids.is_empty()
    }

    fn is_unapplied_pending(&self) -> bool {
        self.status == ObserverSubmissionStatus::Pending && !self.has_apply_history()
    }
}

fn newest_submissions_first(a: &ObserverSubmission, b: &ObserverSubmission) -> std::cmp::Ordering {
    b.created_at.cmp(&a.created_at).then_with(|| b.id.cmp(&a.id))
}

impl ObserverInboxStore {
    fn resolve(&self, input: &ObserverSubmissionCreate) -> Result<InboxMatch> {
        let task = input.source_task_id.trim();
        ensure!(!task.is_empty(), "source_task_id is required");
        let id = explicit_id(input)?;
        let by_id = id.and_then(|id| self.submissions.iter().position(|item| item.id == id));
        if let Some(pos) = by_id {
            let item = &self.submissions[pos];
            ensure!(
                item.source_task_id == task,
                "observer submission ID belongs to a different task"
            );
            let strictly_newer = matches!(
                (item.source_seq, input.source_seq),
                (Some(old), Some(new)) if new > old
            );
            if !item.explicit_id || !item.is_unapplied_pending() || !strictly_newer {
                return Ok(InboxMatch::Replay(pos));
            }
        }

        let observer = input.observer_task_id.as_deref();
        let matches_event = |events: &[ObserverSourceEvent]| {
            input.source_seq.is_some_and(|seq| {
                events.iter().any(|event| event.matches(observer, seq))
            })
        };
        ensure!(
            !self.retired_applies.iter().any(|item| {
                id == Some(item.id.as_str())
                    || (item.source_task_id == task && matches_event(&item.source_events))
            }),
            "observer submission was applied and is no longer in the inbox"
        );
        let by_event = self.submissions.iter().position(|item| {
            item.source_task_id == task
                && ((input.source_seq.is_some()
                    && item.source_seq == input.source_seq
                    && same_observer_session(item.observer_task_id.as_deref(), observer))
                    || matches_event(&item.previous_source_events))
        });
        if let Some(pos) = by_event {
            ensure!(
                by_id.is_none_or(|id_pos| id_pos == pos),
                "observer ID and source event identify different submissions"
            );
            return Ok(InboxMatch::Replay(pos));
        }
        Ok(by_id.map_or(InboxMatch::New, InboxMatch::Revise))
    }

    fn retire(&mut self, item: ObserverSubmission) {
        if item.has_apply_history() {
            let event = item.source_event();
            let mut source_events = item.previous_source_events;
            source_events.extend(event);
            self.retired_applies.push(RetiredObserverApply {
                id: item.id,
                source_task_id: item.source_task_id,
                source_events,
            });
        }
    }

    fn save_submission(&mut self, pos: Option<usize>, submission: ObserverSubmission) {
        if let Some(pos) = pos {
            self.submissions[pos] = submission;
        } else {
            self.submissions.push(submission);
        }
        self.submissions.sort_by(newest_submissions_first);
        let evicted = self.submissions.split_off(self.submissions.len().min(80));
        for item in evicted {
            self.retire(item);
        }
    }
}

impl Store {
    pub fn inbox(&self) -> Result<Vec<ObserverSubmission>> {
        let _r = self.read_lock();
        let mut inbox = self.observer_inbox_unlocked()?;
        inbox.submissions.sort_by(newest_submissions_first);
        Ok(inbox.submissions)
    }

    pub fn submit_observer_note(
        &self,
        input: ObserverSubmissionCreate,
    ) -> Result<ObserverSubmission> {
        let _w = self.write_lock();
        let mut inbox = self.observer_inbox_unlocked()?;
        let pos = match inbox.resolve(&input)? {
            InboxMatch::Replay(pos) => return Ok(inbox.submissions[pos].clone()),
            InboxMatch::Revise(pos) => Some(pos),
            InboxMatch::New => None,
        };
        let submission = ObserverSubmission::from_input(input, pos.map(|i| &inbox.submissions[i]))?;
        inbox.save_submission(pos, submission.clone());
        write(&self.dir(true)?.unwrap(), "inbox.json", &inbox)?;
        Ok(submission)
    }

    fn observer_inbox_unlocked(&self) -> Result<ObserverInboxStore> {
        let Some(dir) = self.dir(false)? else {
            return Ok(ObserverInboxStore::default());
        };
        Ok(read(&dir, "inbox.json")?.unwrap_or_default())
    }

    /// Apply a new Observer proposal, or a newer revision of an explicitly identified pending one.
    pub fn apply_observer_note(
        &self,
        input: ObserverSubmissionCreate,
    ) -> Result<serde_json::Value> {
        let _w = self.write_lock();
        let inbox = self.observer_inbox_unlocked()?;
        let pos = match inbox.resolve(&input)? {
            InboxMatch::Replay(pos) => {
                let existing = &inbox.submissions[pos];
                let playbook = if let Some(id) = &existing.merged_playbook_id
                    && graph_id(id).is_ok()
                    && let Some(dir) = self.playbooks(false)?
                {
                    read::<Playbook>(&dir, &format!("{id}.json"))?
                } else {
                    None
                };
                return Ok(serde_json::json!({
                    "submission": existing,
                    "playbook": playbook,
                    "created": false,
                    "updated_modules": [],
                    "added_relations": 0,
                    "replayed": true
                }));
            }
            InboxMatch::Revise(pos) => Some(pos),
            InboxMatch::New => None,
        };
        let submission = ObserverSubmission::from_input(input, pos.map(|i| &inbox.submissions[i]))?;
        self.apply_observer_submission_unlocked(inbox, pos, submission)
    }

    fn apply_observer_submission_unlocked(
        &self,
        mut inbox: ObserverInboxStore,
        pos: Option<usize>,
        mut submission: ObserverSubmission,
    ) -> Result<serde_json::Value> {
        // Validate every module before writing, including aliases of the same namespace.
        let mut js_anchors = Vec::new();
        let mut js_rules = Vec::new();
        let mut namespaces = BTreeSet::new();
        for module in &submission.modules {
            let parsed = js_modules::parse_js_module(&module.namespace, &module.code)?;
            ensure!(
                namespaces.insert(parsed.namespace.clone()),
                "duplicate Observer module namespace `{}`",
                parsed.namespace
            );
            for cls in parsed.classes {
                js_anchors.extend(cls.anchors);
                js_rules.extend(cls.rules);
            }
        }

        let merge_vec = |base: &mut Vec<String>, incoming: &[String]| {
            for item in incoming {
                if !item.is_empty() && !base.contains(item) {
                    base.push(item.clone());
                }
            }
        };
        merge_vec(&mut submission.anchor_files, &clean_list(js_anchors, true));
        merge_vec(&mut submission.pitfalls, &clean_list(js_rules, false));
        let title = &submission.title;
        let source_task_id = &submission.source_task_id;
        let anchor_files = &submission.anchor_files;
        let environment = &submission.environment;
        let pitfalls = &submission.pitfalls;
        let verify_commands = &submission.verify_commands;
        let now = chrono::Utc::now().to_rfc3339();

        let bp_dir = self.dir(true)?.unwrap();
        if read::<EntityStore>(&bp_dir, "entities.json")?.is_none() {
            write(&bp_dir, "entities.json", &EntityStore::default())?;
        }
        let mut manifest = self.manifest_unlocked()?.unwrap_or_default();
        let pb_dir = self.playbooks(true)?.unwrap();

        // Aggregate related proposals into playbooks. These matches are never
        // used as proposal identity:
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
        let target_title_norm = norm_title(title);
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
                    || pb.source_tasks.iter().any(|t| t == source_task_id)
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
            if !submission.trigger.is_empty() {
                next.trigger = submission.trigger.clone();
            }
            if !submission.summary.is_empty() {
                next.summary = submission.summary.clone();
            }
            merge_vec(&mut next.anchor_files, anchor_files);
            merge_vec(&mut next.environment, environment);
            merge_vec(&mut next.pitfalls, pitfalls);
            merge_vec(&mut next.verify_commands, verify_commands);
            if !next.source_tasks.contains(source_task_id) {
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
                trigger: submission.trigger.as_str().to_owned(),
                summary: submission.summary.as_str().to_owned(),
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
        for module in &submission.modules {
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
                applied_code_sha256: Some(module_hash(&module.code)),
            });
            updated_namespaces.push(dot_ns);
        }

        // Write optional explicit semantic KG relations.
        let mut applied_relation_ids = Vec::new();
        if !submission.relations.is_empty() {
            let mut rel_store = self.relations_unlocked()?;
            for rel in &submission.relations {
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
                        provenance: Vec::new(),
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

        // Proposal identity was resolved before any writes. Playbook aggregation
        // above does not share or replace a different proposal's undo history.
        submission.status = ObserverSubmissionStatus::Applied;
        submission.merged_playbook_id = Some(playbook.id.clone());
        submission.applied_action = Some(if created { "created" } else { "merged" }.to_owned());
        submission.previous_playbook = previous_playbook;
        submission.applied_modules = applied_modules;
        submission.applied_relation_ids = applied_relation_ids;
        submission.updated_at = now;
        let added_relations = submission.applied_relation_ids.len();
        inbox.save_submission(pos, submission.clone());
        write(&bp_dir, "inbox.json", &inbox)?;

        Ok(serde_json::json!({
            "submission": submission,
            "playbook": playbook,
            "created": created,
            "updated_modules": updated_namespaces,
            "added_relations": added_relations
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

        ensure!(
            sub.status == ObserverSubmissionStatus::Applied && sub.applied_action.is_some(),
            "observer submission has no active application to undo"
        );

        // Check every module before touching playbooks, modules, relations or the inbox.
        let mut namespaces = BTreeSet::new();
        for snap in &sub.applied_modules {
            let (namespace, _) = js_modules::normalize_namespace(&snap.namespace)?;
            ensure!(namespaces.insert(namespace), "duplicate Observer module undo snapshot");
            let expected = snap.applied_code_sha256.as_deref().with_context(|| {
                format!("cannot undo Observer module `{}` without an applied hash", snap.namespace)
            })?;
            let current = self.read_js_module_unlocked(&snap.namespace)?.with_context(|| {
                format!("cannot undo Observer module `{}`: module is missing", snap.namespace)
            })?;
            ensure!(
                module_hash(&current.code) == expected,
                "cannot undo Observer module `{}`: module has changed since apply",
                snap.namespace
            );
            if let Some(ref previous) = snap.previous_code {
                js_modules::parse_js_module(&snap.namespace, previous)
                    .with_context(|| format!("invalid undo snapshot for Observer module `{}`", snap.namespace))?;
            }
        }
        let mut rel_store = if sub.applied_relation_ids.is_empty() {
            None
        } else {
            Some(self.relations_unlocked()?)
        };

        // 1. Rollback Playbook change.
        if let Some(pb_id) = sub.merged_playbook_id.clone()
            && let Some(mut manifest) = self.manifest_unlocked()?
            && let Some(pb_dir) = self.playbooks(false)?
        {
            graph_id(&pb_id)?;
            let current_pb = read::<Playbook>(&pb_dir, &format!("{pb_id}.json"))?;
            let is_pinned = current_pb.as_ref().is_some_and(|p| p.pinned);
            if !is_pinned {
                if let Some(prev) = sub.previous_playbook.take() {
                    write(&pb_dir, &format!("{pb_id}.json"), &prev)?;
                    manifest.playbooks.retain(|p| p.id != pb_id);
                    manifest.playbooks.push(prev.summary_entry());
                    self.save_manifest(manifest, None, None)?;
                } else if sub.applied_action.as_deref() == Some("created") {
                    if current_pb.is_some() {
                        pb_dir.remove_file(format!("{pb_id}.json"))?;
                    }
                    manifest.playbooks.retain(|p| p.id != pb_id);
                    self.save_manifest(manifest, None, None)?;
                }
            }
        }

        // 2. Rollback JS module snapshots.
        for snap in sub.applied_modules.drain(..) {
            if let Some(prev_code) = snap.previous_code {
                self.write_js_module_unlocked(&snap.namespace, &prev_code)?;
            } else {
                self.delete_js_module_unlocked(&snap.namespace)?;
            }
        }

        // 3. Remove semantic relations added by this submission.
        if let Some(ref mut rel_store) = rel_store {
            let to_remove: BTreeSet<String> = sub.applied_relation_ids.drain(..).collect();
            rel_store.relations.retain(|r| !to_remove.contains(&r.id));
            write(&bp_dir, "relations.json", rel_store)?;
        }

        sub.status = ObserverSubmissionStatus::Dismissed;
        sub.updated_at = chrono::Utc::now().to_rfc3339();
        inbox_store.submissions[pos] = sub.clone();
        write(&bp_dir, "inbox.json", &inbox_store)?;
        Ok(sub)
    }

    /// Batch-apply pending submissions in chronological order. Read and apply
    /// under the same workspace lock so no submission can be revised, deleted,
    /// or dismissed between selection and application.
    pub fn apply_all_pending_inbox(&self) -> Result<serde_json::Value> {
        let _w = self.write_lock();
        let mut inbox = self.observer_inbox_unlocked()?;
        inbox.submissions.sort_by(newest_submissions_first);
        let pending: Vec<_> = inbox
            .submissions
            .into_iter()
            .rev()
            .filter(|item| item.is_unapplied_pending())
            .map(|item| item.id)
            .collect();
        let mut applied = 0usize;
        let mut errors = Vec::new();
        for id in pending {
            let inbox = self.observer_inbox_unlocked()?;
            let Some(pos) = inbox
                .submissions
                .iter()
                .position(|item| item.id == id && item.is_unapplied_pending())
            else {
                continue;
            };
            let submission = inbox.submissions[pos].clone();
            match self.apply_observer_submission_unlocked(inbox, Some(pos), submission) {
                Ok(_) => applied += 1,
                Err(err) => errors.push(format!("{id}: {err}")),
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
        if entry.has_apply_history() {
            ensure!(
                patch.status == entry.status
                    && patch
                        .merged_playbook_id
                        .as_ref()
                        .is_none_or(|pb| entry.merged_playbook_id.as_ref() == Some(pb)),
                "use the Observer undo operation to change applied history"
            );
            return Ok(entry.clone());
        }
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
        if let Some(pos) = store.submissions.iter().position(|item| item.id == id) {
            let item = store.submissions.remove(pos);
            store.retire(item);
            write(&dir, "inbox.json", &store)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::TempDir;

    fn note(id: Option<&str>, seq: i64, title: &str) -> ObserverSubmissionCreate {
        ObserverSubmissionCreate {
            id: id.map(str::to_owned),
            source_task_id: "watched".into(),
            source_seq: Some(seq),
            title: title.into(),
            summary: title.into(),
            ..Default::default()
        }
    }

    fn module(namespace: &str, code: &str) -> ObserverModulePayload {
        ObserverModulePayload {
            namespace: namespace.into(),
            code: code.into(),
            summary: String::new(),
        }
    }

    fn file(store: &Store, path: &str) -> Vec<u8> {
        std::fs::read(store.root.join(".quickagent/blueprint").join(path)).unwrap()
    }

    const FIRST: &str = "export class Sample { check() { return 1; } }";
    const SECOND: &str = "export class Sample { check() { return 2; } }";

    #[test]
    fn submit_retries_are_read_only_and_only_explicit_pending_ids_can_advance() {
        let root = TempDir::new().unwrap();
        let store = Store::open(root.path()).unwrap();
        let first = store.submit_observer_note(note(None, 1, "first")).unwrap();
        let bytes = file(&store, "inbox.json");
        let retry = store
            .submit_observer_note(note(Some("different-id"), 1, "retry"))
            .unwrap();
        assert_eq!(retry.id, first.id);
        assert_eq!(retry.title, "first");
        assert_eq!(file(&store, "inbox.json"), bytes);
        assert_eq!(
            store.submit_observer_note(note(Some(&first.id), 2, "not a revision"))
                .unwrap().source_seq,
            Some(1)
        );
        assert_eq!(file(&store, "inbox.json"), bytes);

        let original = store.submit_observer_note(note(Some("stable"), 10, "old")).unwrap();
        let revised = store.submit_observer_note(note(Some("stable"), 11, "new")).unwrap();
        assert_eq!(revised.created_at, original.created_at);
        assert_eq!(revised.source_seq, Some(11));
        let bytes = file(&store, "inbox.json");
        for retry in [note(None, 10, "retry"), note(Some("stable"), 9, "stale"), note(Some("stable"), 11, "same")] {
            assert_eq!(store.submit_observer_note(retry).unwrap().title, "new");
        }
        let mut wrong_task = note(Some("stable"), 12, "wrong task");
        wrong_task.source_task_id = "other".into();
        assert!(store.submit_observer_note(wrong_task).is_err());
        assert_eq!(file(&store, "inbox.json"), bytes);

        store.update_observer_note_status("stable", ObserverSubmissionPatch {
            status: ObserverSubmissionStatus::Dismissed,
            merged_playbook_id: None,
        }).unwrap();
        let bytes = file(&store, "inbox.json");
        assert_eq!(store.submit_observer_note(note(Some("stable"), 12, "terminal")).unwrap().source_seq, Some(11));
        assert_eq!(file(&store, "inbox.json"), bytes);
    }

    #[test]
    fn apply_replays_do_not_touch_workspace_or_replace_audit_history() {
        let root = TempDir::new().unwrap();
        let store = Store::open(root.path()).unwrap();
        let mut first = note(Some("one"), 1, "same title");
        first.modules.push(module("app.demo", FIRST));
        let first = store.apply_observer_note(first).unwrap();
        let second = store.apply_observer_note(note(Some("two"), 2, "same title")).unwrap();
        assert_eq!(first["playbook"]["id"], second["playbook"]["id"]);
        let rows = store.inbox().unwrap();
        assert_eq!(rows.len(), 2);
        let one = rows.iter().find(|row| row.id == "one").unwrap();
        assert_eq!(one.applied_action.as_deref(), Some("created"));
        assert_eq!(one.applied_modules[0].applied_code_sha256.as_deref(), Some(module_hash(FIRST).as_str()));

        let bytes = file(&store, "inbox.json");
        let pb_file = format!("playbooks/{}.json", first["playbook"]["id"].as_str().unwrap());
        let playbook = file(&store, &pb_file);
        for mut retry in [note(None, 1, "legacy"), note(Some("one"), 3, "late revision")] {
            // A replay must not even validate or attempt to write its replacement module.
            retry.modules.push(module("app.demo", "invalid javascript @@@"));
            let replay = store.apply_observer_note(retry).unwrap();
            assert_eq!(replay["replayed"], json!(true));
            assert_eq!(replay["submission"]["id"], json!("one"));
            assert_eq!(replay["updated_modules"], json!([]));
        }
        assert_eq!(file(&store, "inbox.json"), bytes);
        assert_eq!(file(&store, &pb_file), playbook);
        assert_eq!(store.read_js_module("app.demo").unwrap().unwrap().code, FIRST);

        store.delete_observer_note("one").unwrap();
        assert_eq!(store.inbox().unwrap().len(), 1);
        assert!(store.apply_observer_note(note(Some("one"), 3, "deleted")).is_err());
        assert!(store.apply_observer_note(note(None, 1, "deleted event")).is_err());
        assert_eq!(file(&store, &pb_file), playbook);
    }

    #[test]
    fn bulk_apply_uses_the_stored_pending_revision_once() {
        let root = TempDir::new().unwrap();
        let store = Store::open(root.path()).unwrap();
        store.submit_observer_note(note(Some("pending"), 1, "old")).unwrap();
        let mut latest = note(Some("pending"), 2, "new");
        latest.modules.push(module("app.demo", SECOND));
        store.submit_observer_note(latest).unwrap();
        store.submit_observer_note(note(Some("dismissed"), 3, "ignore")).unwrap();
        store.update_observer_note_status("dismissed", ObserverSubmissionPatch {
            status: ObserverSubmissionStatus::Dismissed,
            merged_playbook_id: None,
        }).unwrap();
        assert_eq!(store.apply_observer_note(note(Some("pending"), 1, "old")).unwrap()["replayed"], json!(true));
        assert_eq!(store.apply_all_pending_inbox().unwrap(), json!({"applied": 1, "errors": []}));
        let applied = store.inbox().unwrap().into_iter().find(|item| item.id == "pending").unwrap();
        assert_eq!(applied.status, ObserverSubmissionStatus::Applied);
        assert_eq!(applied.source_seq, Some(2));
        assert_eq!(applied.title, "new");
        assert_eq!(store.read_js_module("app.demo").unwrap().unwrap().code, SECOND);
        let bytes = file(&store, "inbox.json");
        assert_eq!(store.apply_all_pending_inbox().unwrap()["applied"], json!(0));
        assert_eq!(file(&store, "inbox.json"), bytes);
    }

    #[test]
    fn undo_preflights_all_modules_and_rejects_changed_missing_and_legacy_post_images() {
        let root = TempDir::new().unwrap();
        let store = Store::open(root.path()).unwrap();
        store.upsert_js_module("app.first", FIRST).unwrap();
        let mut input = note(Some("undo"), 1, "undo test");
        input.modules = vec![module("app.first", SECOND), module("app.last", FIRST)];
        input.relations.push(ObserverRelationPayload {
            source_entity: "app.first#Sample".into(),
            source_port: String::new(),
            target_entity: "app.last#Sample".into(),
            target_port: String::new(),
            relation: Relation::Calls,
            label: String::new(),
            invariant: None,
            severity: Severity::Info,
        });
        let applied = store.apply_observer_note(input).unwrap();
        let pb_id = applied["playbook"]["id"].as_str().unwrap();
        let pb_file = format!("playbooks/{pb_id}.json");
        let playbook = file(&store, &pb_file);
        let manifest = file(&store, "manifest.json");
        let relations = file(&store, "relations.json");
        let unchanged = || {
            assert_eq!(file(&store, &pb_file), playbook);
            assert_eq!(file(&store, "manifest.json"), manifest);
            assert_eq!(file(&store, "relations.json"), relations);
            assert_eq!(store.read_js_module("app.first").unwrap().unwrap().code, SECOND);
        };
        let inbox = file(&store, "inbox.json");
        store.upsert_js_module("app.last", SECOND).unwrap();
        assert!(store.undo_observer_note("undo").unwrap_err().to_string().contains("changed"));
        assert_eq!(file(&store, "inbox.json"), inbox);
        unchanged();
        assert_eq!(store.read_js_module("app.last").unwrap().unwrap().code, SECOND);
        store.delete_js_module("app.last").unwrap();
        assert!(store.undo_observer_note("undo").unwrap_err().to_string().contains("missing"));
        assert_eq!(file(&store, "inbox.json"), inbox);
        unchanged();
        store.upsert_js_module("app.last", FIRST).unwrap();

        let mut legacy = store.observer_inbox_unlocked().unwrap();
        legacy.submissions[0].applied_modules[1].applied_code_sha256 = None;
        let dir = store.dir(false).unwrap().unwrap();
        write(&dir, "inbox.json", &legacy).unwrap();
        let legacy_bytes = file(&store, "inbox.json");
        assert!(store.undo_observer_note("undo").unwrap_err().to_string().contains("without an applied hash"));
        assert_eq!(file(&store, "inbox.json"), legacy_bytes);
        unchanged();

        legacy.submissions[0].applied_modules[1].applied_code_sha256 = Some(module_hash(FIRST));
        write(&dir, "inbox.json", &legacy).unwrap();
        assert_eq!(store.undo_observer_note("undo").unwrap().status, ObserverSubmissionStatus::Dismissed);
        assert_eq!(store.read_js_module("app.first").unwrap().unwrap().code, FIRST);
        assert!(store.read_js_module("app.last").unwrap().is_none());
        assert!(store.playbook(pb_id).unwrap().is_none());
        assert!(store.relations().unwrap().relations.is_empty());
        assert!(store.undo_observer_note("undo").is_err());
    }

    #[test]
    fn daemon_retries_are_scoped_to_the_observer_event_not_the_title() {
        use super::super::observer_daemon::parse_observer_blueprint_payload;

        let root = TempDir::new().unwrap();
        let store = Store::open(root.path()).unwrap();
        let payload = |session, seq| {
            parse_observer_blueprint_payload(
                "```blueprint-note\n{\"title\":\"Same title\"}\n```",
                "watched",
                "Watched",
                session,
                seq,
            ).unwrap()
        };
        let first = store.apply_observer_note(payload("observer-a", 1)).unwrap();
        assert_eq!(store.apply_observer_note(payload("observer-a", 1)).unwrap()["replayed"], json!(true));
        let next = store.apply_observer_note(payload("observer-a", 2)).unwrap();
        let reset = store.apply_observer_note(payload("observer-b", 1)).unwrap();
        assert_ne!(first["submission"]["id"], next["submission"]["id"]);
        assert_ne!(first["submission"]["id"], reset["submission"]["id"]);
        let first_id = first["submission"]["id"].as_str().unwrap();
        let replay = store.apply_observer_note(note(Some(first_id), 1, "retry without session")).unwrap();
        assert_eq!(replay["submission"]["id"], json!(first_id));
        assert_eq!(store.inbox().unwrap().len(), 3);
    }
}
