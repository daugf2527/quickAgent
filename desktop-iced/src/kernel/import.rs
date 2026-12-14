//! KernelClient bindings for external AI app import & review (`/agent/import/*`).

use super::KernelClient;
use anyhow::Result;
use reqwest::Method;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportSourceId {
    ClaudeCode,
    Codex,
    Cursor,
}

impl ImportSourceId {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Cursor => "Cursor",
        }
    }

    pub fn subtitle_badge(self) -> &'static str {
        match self {
            Self::ClaudeCode => "CC",
            Self::Codex => "CX",
            Self::Cursor => "CR",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictStatus {
    New,
    Exists,
    Conflict,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewItemKind {
    McpStdio,
    Hook,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewItemStatus {
    Pending,
    Approved,
    Dismissed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PendingReviewItem {
    pub id: String,
    pub kind: ReviewItemKind,
    pub source: ImportSourceId,
    pub title: String,
    pub detail: String,
    pub target_id: Option<String>,
    pub status: ReviewItemStatus,
    pub created_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImportSourceSummary {
    pub id: ImportSourceId,
    pub name: String,
    pub detected: bool,
    pub location_hint: String,
    pub mcp_count: usize,
    pub project_count: usize,
    pub rule_count: usize,
    pub skill_count: usize,
    pub hook_count: usize,
    pub last_imported_at: Option<i64>,
    pub imported_items: usize,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ImportSourcesResponse {
    pub sources: Vec<ImportSourceSummary>,
    pub pending_reviews: Vec<PendingReviewItem>,
    pub pending_count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PreviewMcpItem {
    pub id: String,
    pub name: String,
    pub transport: String,
    pub command_summary: String,
    pub env_keys: Vec<String>,
    pub requires_review: bool,
    pub conflict: ConflictStatus,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PreviewProjectItem {
    pub id: String,
    pub path: String,
    pub title: String,
    pub exists_on_disk: bool,
    pub conflict: ConflictStatus,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PreviewRuleItem {
    pub id: String,
    pub title: String,
    pub target_label: String,
    pub preview: String,
    pub conflict: ConflictStatus,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PreviewSkillItem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub conflict: ConflictStatus,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PreviewHookItem {
    pub id: String,
    pub event: String,
    pub matcher: String,
    pub command: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PreviewSession {
    pub id: String,
    pub workspace: String,
    pub date: String,
    pub title: Option<String>,
    pub count: usize,
    pub conflict: ConflictStatus,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImportPreview {
    #[serde(default)]
    pub sessions: Vec<PreviewSession>,
    pub source: ImportSourceId,
    pub revision: String,
    pub source_name: String,
    pub detected: bool,
    pub location_hint: String,
    pub mcp_servers: Vec<PreviewMcpItem>,
    pub projects: Vec<PreviewProjectItem>,
    pub rules: Vec<PreviewRuleItem>,
    pub skills: Vec<PreviewSkillItem>,
    pub hooks: Vec<PreviewHookItem>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ImportSelection {
    pub mcp_ids: Vec<String>,
    pub project_ids: Vec<String>,
    pub session_ids: Vec<String>,
    pub rule_ids: Vec<String>,
    pub skill_ids: Vec<String>,
    pub hook_ids: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ImportApplyReport {
    pub mcp_imported: usize,
    pub mcp_skipped: usize,
    pub projects_imported: usize,
    #[serde(default)]
    pub sessions_imported: usize,
    pub projects_skipped: usize,
    pub rules_imported: usize,
    pub rules_skipped: usize,
    pub skills_imported: usize,
    pub skills_skipped: usize,
    pub hooks_quarantined: usize,
    pub needs_attention_added: usize,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ImportApplyResponse {
    pub report: ImportApplyReport,
    pub pending_reviews: Vec<PendingReviewItem>,
    pub pending_count: usize,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ImportReviewResponse {
    pub pending_reviews: Vec<PendingReviewItem>,
    pub pending_count: usize,
}

impl KernelClient {
    pub fn list_import_sources(&self) -> Result<ImportSourcesResponse> {
        self.get_json("/agent/import/sources", true)
    }

    pub fn preview_import_source(&self, source: ImportSourceId) -> Result<ImportPreview> {
        self.send_json(
            Method::POST,
            "/agent/import/preview",
            &serde_json::json!({ "source": source }),
            true,
        )
    }

    pub fn apply_import(
        &self,
        source: ImportSourceId,
        revision: &str,
        selection: &ImportSelection,
    ) -> Result<ImportApplyResponse> {
        self.send_json(
            Method::POST,
            "/agent/import/apply",
            &serde_json::json!({ "source": source, "revision": revision, "selection": selection }),
            true,
        )
    }

    pub fn review_import_item(
        &self,
        review_id: &str,
        approve: bool,
    ) -> Result<ImportReviewResponse> {
        let action = if approve { "approve" } else { "dismiss" };
        self.send_json(
            Method::POST,
            "/agent/import/review",
            &serde_json::json!({ "review_id": review_id, "action": action }),
            true,
        )
    }
}
