//! State & structured data model for the Blueprint-style DB Diagnosis & Dirty-Data Causal Graph.
//!
//! AI tools (`db__present_diagnosis`) may only populate draft proposals (`checked = false`).
//! Human review, opt-in selection, rollback SQL inspection, and explicit commit confirmation
//! are strictly enforced by the UI layer.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DbDiagnosisMode {
    SchemaAudit,
    DirtyData,
    #[default]
    Hybrid,
}

impl DbDiagnosisMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::SchemaAudit => "库-码体检",
            Self::DirtyData => "脏数据因果",
            Self::Hybrid => "综合诊治",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DbNodeHealth {
    #[default]
    Healthy,
    Drifted,
    Broken,
    Zombie,
}

impl DbNodeHealth {
    pub fn badge(self) -> &'static str {
        match self {
            Self::Healthy => "正常",
            Self::Drifted => "漂移",
            Self::Broken => "异常",
            Self::Zombie => "僵尸",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DbColumnAuditStatus {
    #[default]
    Active,
    Zombie,
    MissingInDb,
    Deprecated,
}

impl DbColumnAuditStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Active => "活跃",
            Self::Zombie => "僵尸·0引用",
            Self::MissingInDb => "库缺失",
            Self::Deprecated => "已弃用",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DbDiagnosisColumnRef {
    pub name: String,
    pub status: DbColumnAuditStatus,
    pub code_refs: Vec<String>,
    pub note: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DbDiagnosisFinding {
    pub severity: DbNodeHealth,
    pub title: String,
    pub detail: String,
    pub code_ref: Option<String>,
    pub column: Option<String>,
    pub find_value: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DbDiagnosisNode {
    pub id: String,
    pub table: String,
    pub schema: String,
    pub record_label: String,
    pub health: DbNodeHealth,
    pub row_count: Option<u64>,
    pub badges: Vec<String>,
    pub findings: Vec<DbDiagnosisFinding>,
    pub columns: Vec<DbDiagnosisColumnRef>,
    pub x: Option<f32>,
    pub y: Option<f32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DbDiagnosisEdge {
    pub from: String,
    pub to: String,
    pub label: String,
    pub broken: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DbProposalKind {
    #[default]
    CellUpdate,
    SoftDelete,
    SchemaMigration,
    SafeRenameArchive,
}

impl DbProposalKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::CellUpdate => "订正数据",
            Self::SoftDelete => "软删归档",
            Self::SchemaMigration => "补齐结构",
            Self::SafeRenameArchive => "软下线重命名",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DbDiagnosisProposal {
    pub id: String,
    pub node_id: String,
    pub kind: DbProposalKind,
    pub title: String,
    pub table: String,
    pub schema: String,
    pub column: Option<String>,
    pub row_key: BTreeMap<String, Value>,
    pub previous: Option<Value>,
    pub proposed: Option<Value>,
    pub forward_sql: String,
    pub rollback_sql: String,
    pub code_ref: Option<String>,
    /// Always reset to `false` when ingested from AI actions; user must explicitly check.
    #[serde(skip)]
    pub checked: bool,
}

#[derive(Clone, Debug)]
pub struct DbDiagnosisReport {
    pub title: String,
    pub summary: String,
    pub mode: DbDiagnosisMode,
    pub nodes: Vec<DbDiagnosisNode>,
    pub edges: Vec<DbDiagnosisEdge>,
    pub proposals: Vec<DbDiagnosisProposal>,
    pub selected_node_id: Option<String>,
    pub zoom: f32,
    pub pan_x: f32,
    pub pan_y: f32,
}

impl Default for DbDiagnosisReport {
    fn default() -> Self {
        Self {
            title: String::new(),
            summary: String::new(),
            mode: DbDiagnosisMode::Hybrid,
            nodes: Vec::new(),
            edges: Vec::new(),
            proposals: Vec::new(),
            selected_node_id: None,
            zoom: 1.0,
            pan_x: 24.0,
            pan_y: 24.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct DbDiagnosisCommitPreview {
    pub proposal_ids: Vec<String>,
    pub statements: Vec<String>,
    pub forward_sql: String,
    pub rollback_sql: String,
    pub prod: bool,
    pub confirmed: bool,
}

impl DbDiagnosisReport {
    pub fn from_action_params(params: &Value) -> Result<Self, String> {
        let title = params["title"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("数据库诊治图")
            .to_owned();
        let summary = params["summary"].as_str().unwrap_or_default().to_owned();
        let mode: DbDiagnosisMode = params
            .get("mode")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or(DbDiagnosisMode::Hybrid);

        let mut nodes: Vec<DbDiagnosisNode> = params
            .get("nodes")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        if nodes.is_empty() {
            return Err("诊治图缺少节点数据 (nodes)".into());
        }
        for (idx, node) in nodes.iter_mut().enumerate() {
            if node.id.trim().is_empty() {
                node.id = format!("node-{}", idx + 1);
            }
            if node.table.trim().is_empty() {
                node.table = node.id.clone();
            }
        }

        let edges: Vec<DbDiagnosisEdge> = params
            .get("edges")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();

        let mut proposals: Vec<DbDiagnosisProposal> = params
            .get("proposals")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        for (idx, p) in proposals.iter_mut().enumerate() {
            if p.id.trim().is_empty() {
                p.id = format!("prop-{}", idx + 1);
            }
            // Enforce human opt-in: AI can never pre-check proposals.
            p.checked = false;
        }

        let selected = nodes
            .iter()
            .find(|n| matches!(n.health, DbNodeHealth::Broken | DbNodeHealth::Drifted))
            .or_else(|| nodes.first())
            .map(|n| n.id.clone());

        let mut report = Self {
            title,
            summary,
            mode,
            nodes,
            edges,
            proposals,
            selected_node_id: selected,
            zoom: 1.0,
            pan_x: 24.0,
            pan_y: 24.0,
        };
        report.auto_layout();
        Ok(report)
    }

    /// Assigns clean layered coordinates to nodes that lack explicit `(x, y)`.
    pub fn auto_layout(&mut self) {
        if self.nodes.iter().all(|n| n.x.is_some() && n.y.is_some()) {
            return;
        }
        let mut incoming: HashMap<&str, usize> = HashMap::new();
        let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();
        for n in &self.nodes {
            incoming.insert(n.id.as_str(), 0);
        }
        for e in &self.edges {
            if incoming.contains_key(e.from.as_str()) && incoming.contains_key(e.to.as_str()) {
                adj.entry(e.from.as_str()).or_default().push(e.to.as_str());
                *incoming.entry(e.to.as_str()).or_insert(0) += 1;
            }
        }
        // Assign topological layers via BFS from roots; isolated zombie nodes go in last layer.
        let mut layer_of: HashMap<String, usize> = HashMap::new();
        let mut queue: std::collections::VecDeque<(String, usize)> = self
            .nodes
            .iter()
            .filter(|n| incoming.get(n.id.as_str()).copied().unwrap_or(0) == 0)
            .map(|n| (n.id.clone(), 0))
            .collect();
        let mut visited: HashSet<String> = HashSet::new();
        while let Some((id, depth)) = queue.pop_front() {
            let entry = layer_of.entry(id.clone()).or_insert(depth);
            if depth > *entry {
                *entry = depth;
            }
            if !visited.insert(id.clone()) {
                continue;
            }
            if let Some(children) = adj.get(id.as_str()) {
                for &child in children {
                    queue.push_back((child.to_owned(), depth + 1));
                }
            }
        }
        let max_layer = layer_of.values().copied().max().unwrap_or(0);
        let mut buckets: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (idx, n) in self.nodes.iter().enumerate() {
            let l = layer_of.get(&n.id).copied().unwrap_or(max_layer + 1);
            buckets.entry(l).or_default().push(idx);
        }
        for (layer, indices) in buckets {
            for (col_idx, node_idx) in indices.into_iter().enumerate() {
                let node = &mut self.nodes[node_idx];
                let grid_col = col_idx % 2;
                let extra_row = col_idx / 2;
                if node.x.is_none() {
                    node.x = Some(28.0 + grid_col as f32 * 316.0);
                }
                if node.y.is_none() {
                    node.y = Some(24.0 + (layer + extra_row) as f32 * 188.0);
                }
            }
        }
    }

    pub fn selected_node(&self) -> Option<&DbDiagnosisNode> {
        let id = self.selected_node_id.as_deref()?;
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn checked_proposals(&self) -> Vec<&DbDiagnosisProposal> {
        self.proposals.iter().filter(|p| p.checked).collect()
    }

    pub fn counts_by_health(&self) -> (usize, usize, usize, usize) {
        let mut healthy = 0;
        let mut drifted = 0;
        let mut broken = 0;
        let mut zombie = 0;
        for n in &self.nodes {
            match n.health {
                DbNodeHealth::Healthy => healthy += 1,
                DbNodeHealth::Drifted => drifted += 1,
                DbNodeHealth::Broken => broken += 1,
                DbNodeHealth::Zombie => zombie += 1,
            }
        }
        (healthy, drifted, broken, zombie)
    }

    pub fn build_commit_preview(&self, prod: bool) -> Option<DbDiagnosisCommitPreview> {
        let checked = self.checked_proposals();
        if checked.is_empty() {
            return None;
        }
        let mut proposal_ids = Vec::with_capacity(checked.len());
        let mut statements = Vec::new();
        let mut forward_parts = Vec::new();
        let mut rollback_parts = Vec::new();
        for p in checked {
            proposal_ids.push(p.id.clone());
            let fwd = p.forward_sql.trim();
            if !fwd.is_empty() {
                statements.push(fwd.to_owned());
                forward_parts.push(format!("-- [{}] {}\n{}", p.kind.label(), p.title, fwd));
            }
            let rb = p.rollback_sql.trim();
            if !rb.is_empty() {
                rollback_parts.push(format!("-- 回滚 [{}]: {}\n{}", p.kind.label(), p.title, rb));
            } else {
                rollback_parts.push(format!("-- [{}] {}（需结合备份手工回滚）", p.kind.label(), p.title));
            }
        }
        // Reverse order for rollback script so dependent statements unwind cleanly.
        rollback_parts.reverse();
        Some(DbDiagnosisCommitPreview {
            proposal_ids,
            statements,
            forward_sql: forward_parts.join("\n\n"),
            rollback_sql: rollback_parts.join("\n\n"),
            prod,
            confirmed: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn diagnosis_report_resets_ai_checked_flags_and_builds_reverse_rollback_sql() {
        let params = json!({
            "title": "ai-ppt-server 体检",
            "mode": "hybrid",
            "nodes": [
                {"id": "drafts", "table": "sys_ppt_drafts", "health": "drifted"},
                {"id": "slides", "table": "sys_ppt_draft_slides", "health": "broken"}
            ],
            "edges": [{"from": "drafts", "to": "slides", "label": "draft_id", "broken": true}],
            "proposals": [
                {
                    "id": "p1",
                    "node_id": "drafts",
                    "kind": "cell_update",
                    "title": "归零无子页草稿 total_pages",
                    "table": "sys_ppt_drafts",
                    "forward_sql": "UPDATE sys_ppt_drafts SET total_pages = 0 WHERE id = 2;",
                    "rollback_sql": "UPDATE sys_ppt_drafts SET total_pages = 10 WHERE id = 2;",
                    "checked": true
                },
                {
                    "id": "p2",
                    "node_id": "drafts",
                    "kind": "safe_rename_archive",
                    "title": "软下线僵尸表 sys_login_logs",
                    "table": "sys_login_logs",
                    "forward_sql": "ALTER TABLE sys_login_logs RENAME TO _deprecated_20261213_sys_login_logs;",
                    "rollback_sql": "ALTER TABLE _deprecated_20261213_sys_login_logs RENAME TO sys_login_logs;"
                }
            ]
        });
        let mut report = DbDiagnosisReport::from_action_params(&params).unwrap();
        assert!(report.proposals.iter().all(|p| !p.checked), "AI proposals must start unchecked");
        assert!(report.build_commit_preview(false).is_none());
        assert!(report.nodes[0].y.is_some() && report.nodes[1].y.is_some());
        assert!(report.nodes[1].y.unwrap() > report.nodes[0].y.unwrap());

        report.proposals[0].checked = true;
        report.proposals[1].checked = true;
        let preview = report.build_commit_preview(true).unwrap();
        assert_eq!(preview.statements.len(), 2);
        assert!(preview.prod && !preview.confirmed);
        assert!(preview.forward_sql.contains("SET total_pages = 0"));
        assert!(preview.rollback_sql.contains("SET total_pages = 10"));
        // Rollback order should unwind p2 before p1.
        let pos_p2 = preview.rollback_sql.find("RENAME TO sys_login_logs").unwrap();
        let pos_p1 = preview.rollback_sql.find("SET total_pages = 10").unwrap();
        assert!(pos_p2 < pos_p1);
    }
}
