//! Update handlers for the Blueprint-style DB Diagnosis & Dirty-Data Causal Graph.

use crate::QuickAgentApp;
use crate::state::{
    ActiveDock, DbCommitFailure, DbDiagnosisReport, DbMessage, DbTabKind, DbTarget, Message,
};
use iced::Task;
use serde_json::{Value, json};

impl QuickAgentApp {
    /// Applies an incoming `present_diagnosis` studio action from `db__present_diagnosis`.
    pub(crate) fn db_apply_diagnosis_action(&mut self, params: &Value) -> Task<Message> {
        self.state.active_dock = ActiveDock::Database;
        let mut tasks = Vec::new();
        let target = params["connection_id"]
            .as_str()
            .map(|id| DbTarget::Saved(id.into()))
            .or_else(|| {
                params["sqlite_path"]
                    .as_str()
                    .map(|path| DbTarget::File(path.into()))
            });
        if let Some(target) = target {
            tasks.push(self.update_db(DbMessage::Target(target)));
        }
        match DbDiagnosisReport::from_action_params(params) {
            Ok(report) => {
                let title = format!("诊治图 · {}", report.title);
                self.state.db.diagnosis = Some(report);
                self.state.db.diagnosis_commit = None;
                self.state.db.error = None;
                self.open_or_focus_diagnosis_tab(title);
            }
            Err(err) => {
                self.state.db.error = Some(err);
            }
        }
        Task::batch(tasks)
    }

    pub(crate) fn open_or_focus_diagnosis_tab(&mut self, title: String) {
        if let Some(existing) = self
            .state
            .db
            .tabs
            .iter_mut()
            .find(|t| t.kind == DbTabKind::Diagnosis)
        {
            existing.title = title;
            let id = existing.id;
            self.state.db.active_tab = Some(id);
        } else {
            self.state
                .db
                .open(DbTabKind::Diagnosis, title, String::new(), String::new());
        }
    }

    /// Handles `DbMessage` variants belonging to the Diagnosis Graph & Rollback preview.
    /// Returns `Some(Task)` if handled, or `None` to fall through to `update_db`.
    pub(crate) fn update_db_diagnosis(&mut self, message: &DbMessage) -> Option<Task<Message>> {
        use DbMessage::*;
        match message {
            OpenDiagnosis => {
                self.state.db.quick_jump_open = false;
                let title = self
                    .state
                    .db
                    .diagnosis
                    .as_ref()
                    .map(|d| format!("诊治图 · {}", d.title))
                    .unwrap_or_else(|| "诊治图".into());
                self.open_or_focus_diagnosis_tab(title);
                Some(Task::none())
            }
            SelectDiagnosisNode(id) => {
                if let Some(diag) = &mut self.state.db.diagnosis {
                    diag.selected_node_id = id.clone();
                }
                Some(Task::none())
            }
            MoveDiagnosisNode(id, x, y) => {
                if let Some(diag) = &mut self.state.db.diagnosis
                    && let Some(node) = diag.nodes.iter_mut().find(|n| &n.id == id)
                {
                    node.x = Some(*x);
                    node.y = Some(*y);
                }
                Some(Task::none())
            }
            PanDiagnosis(px, py) => {
                if let Some(diag) = &mut self.state.db.diagnosis {
                    diag.pan_x = *px;
                    diag.pan_y = *py;
                }
                Some(Task::none())
            }
            ZoomDiagnosis(z) => {
                if let Some(diag) = &mut self.state.db.diagnosis {
                    diag.zoom = z.clamp(0.45, 2.0);
                }
                Some(Task::none())
            }
            ResetDiagnosisView => {
                if let Some(diag) = &mut self.state.db.diagnosis {
                    diag.zoom = 1.0;
                    diag.pan_x = 24.0;
                    diag.pan_y = 24.0;
                }
                Some(Task::none())
            }
            ToggleDiagnosisProposal(id, checked) => {
                if let Some(diag) = &mut self.state.db.diagnosis
                    && let Some(p) = diag.proposals.iter_mut().find(|p| &p.id == id)
                {
                    p.checked = *checked;
                }
                Some(Task::none())
            }
            ToggleNodeProposals(node_id, checked) => {
                if let Some(diag) = &mut self.state.db.diagnosis {
                    for p in diag.proposals.iter_mut().filter(|p| &p.node_id == node_id) {
                        p.checked = *checked;
                    }
                }
                Some(Task::none())
            }
            JumpDiagnosisTarget {
                schema,
                table,
                column,
                find_value,
            } => {
                let effective_schema = if schema.trim().is_empty() {
                    self.state.db.selected_schema.clone()
                } else {
                    schema.clone()
                };
                let mut focus = json!({ "table": table });
                if let Some(col) = column {
                    focus["column"] = json!(col);
                    focus["find_column"] = json!(col);
                }
                if let Some(val) = find_value {
                    focus["find_value"] = json!(val);
                }
                let focus_opt = if column.is_some() || find_value.is_some() {
                    Some(focus)
                } else {
                    None
                };
                Some(self.db_open_table(
                    effective_schema,
                    table.clone(),
                    DbTabKind::Table,
                    focus_opt,
                ))
            }
            PreviewDiagnosisCommit => {
                let prod = self.state.db.target.as_ref().is_some_and(|t| match t {
                    DbTarget::Saved(id) => self
                        .state
                        .db
                        .connections
                        .iter()
                        .find(|c| &c.id == id)
                        .is_some_and(|c| c.env.eq_ignore_ascii_case("prod")),
                    DbTarget::File(_) => false,
                });
                if let Some(diag) = &self.state.db.diagnosis {
                    self.state.db.diagnosis_commit = diag.build_commit_preview(prod);
                    self.state.db.error = None;
                }
                Some(Task::none())
            }
            ConfirmDiagnosisProd(confirmed) => {
                if let Some(preview) = &mut self.state.db.diagnosis_commit {
                    preview.confirmed = *confirmed;
                }
                Some(Task::none())
            }
            CopyRollbackSql(sql) => {
                self.state.db.notice = Some("已复制反向回滚 SQL（Rollback）到剪贴板".into());
                Some(iced::clipboard::write(sql.clone()))
            }
            ExecuteDiagnosisCommit => {
                let Some(preview) = self.state.db.diagnosis_commit.clone() else {
                    return Some(Task::none());
                };
                if preview.prod && !preview.confirmed {
                    self.state.db.error = Some("请先勾选确认写入 PROD 生产环境".into());
                    return Some(Task::none());
                }
                if preview.statements.is_empty() {
                    self.state.db.error = Some("所选修正草案没有可执行 SQL".into());
                    return Some(Task::none());
                }
                let Some(client) = self.state.client.clone() else {
                    self.state.db.error = Some("内核服务未连接，无法执行修正单".into());
                    return Some(Task::none());
                };
                let Some(target) = self.state.db.target.clone() else {
                    self.state.db.error = Some("请先选择目标数据库连接".into());
                    return Some(Task::none());
                };
                let workspace = self.state.db.workspace.clone();
                let mut payload = json!({
                    "workspace": workspace,
                    "statements": preview.statements,
                    "confirm_prod": preview.prod && preview.confirmed,
                });
                match target {
                    DbTarget::Saved(id) => payload["connection_id"] = json!(id),
                    DbTarget::File(path) => payload["sqlite_path"] = json!(path),
                }
                self.state.db.error = None;
                Some(Task::perform(
                    tokio::task::spawn_blocking(move || {
                        let requested = payload["statements"].as_array().map_or(0, Vec::len);
                        match client.db_execute(&payload) {
                            Ok(resp) => {
                                let executed = resp["statements_executed"]
                                    .as_u64()
                                    .map(|n| n as usize)
                                    .unwrap_or(requested);
                                let rows = resp["rows_affected"].as_u64().unwrap_or(0);
                                Ok((executed, rows))
                            }
                            Err(err) => Err(DbCommitFailure::Rejected(err.to_string())),
                        }
                    }),
                    |joined| {
                        Message::Db(DbMessage::DiagnosisCommitDone(
                            joined.unwrap_or_else(|e| Err(DbCommitFailure::Rejected(e.to_string()))),
                        ))
                    },
                ))
            }
            DiagnosisCommitDone(result) => {
                match result {
                    Ok((stmts, rows)) => {
                        if let (Some(diag), Some(preview)) =
                            (&mut self.state.db.diagnosis, &self.state.db.diagnosis_commit)
                        {
                            for p in &mut diag.proposals {
                                if preview.proposal_ids.contains(&p.id) {
                                    p.checked = false;
                                }
                            }
                        }
                        self.state.db.diagnosis_commit = None;
                        self.state.db.notice = Some(if *rows == 0 {
                            format!("已执行 {stmts} 条诊治语句，但实际影响 0 行（请核对 WHERE 条件是否已变更）")
                        } else {
                            format!("已安全提交 {stmts} 条诊治修正语句，实际影响 {rows} 行（反向回滚 SQL 已就绪）")
                        });
                    }
                    Err(DbCommitFailure::Rejected(msg))
                    | Err(DbCommitFailure::Unconfirmed(msg)) => {
                        self.state.db.error = Some(msg.clone());
                    }
                    Err(DbCommitFailure::Conflict) => {
                        self.state.db.error = Some("数据在审阅期间已变化，事务已中止，未写入".into());
                    }
                }
                Some(Task::none())
            }
            InspectorFilter(q) => {
                self.state.db.inspector_filter = q.clone();
                Some(Task::none())
            }
            QuickJump(open) => {
                self.state.db.quick_jump_open = *open;
                if *open {
                    self.state.db.quick_jump_query.clear();
                }
                Some(Task::none())
            }
            QuickJumpQuery(q) => {
                self.state.db.quick_jump_query = q.clone();
                Some(Task::none())
            }
            QuickJumpSubmit => {
                let q = self.state.db.quick_jump_query.trim().to_ascii_lowercase();
                let target_table = self
                    .state
                    .db
                    .tables
                    .iter()
                    .find(|t| q.is_empty() || t.to_ascii_lowercase().contains(&q))
                    .cloned();
                self.state.db.quick_jump_open = false;
                self.state.db.quick_jump_query.clear();
                if let Some(table) = target_table {
                    let schema = self.state.db.selected_schema.clone();
                    return Some(self.db_open_table(schema, table, DbTabKind::Table, None));
                }
                Some(Task::none())
            }
            DetectWorkspaceConfigs => {
                let ws = self.state.active_workspace();
                let found = crate::kernel::detect_workspace_db_configs(&ws);
                let count = found.len();
                self.state.db.detected_profiles = found;
                if count == 0 {
                    self.state.db.notice = Some("未在工作区根目录发现 .env / config.yaml / docker-compose 数据库配置".into());
                } else {
                    self.state.db.notice = Some(format!("已嗅探到 {count} 份工作区数据库配置，可一键填入"));
                }
                Some(Task::none())
            }
            ApplyDetectedProfile(idx) => {
                if let Some(profile) = self.state.db.detected_profiles.get(*idx).cloned() {
                    let draft = self.state.db.drawer.get_or_insert_with(Default::default);
                    draft.name = profile.name;
                    draft.driver = profile.driver;
                    draft.host = profile.host;
                    draft.port = profile.port;
                    draft.database = profile.database;
                    draft.user = profile.user;
                    draft.password = profile.password;
                    draft.env = profile.env;
                    self.state.db.notice = Some(format!("已从 {} 填入连接参数", profile.source));
                }
                Some(Task::none())
            }
            _ => None,
        }
    }
}
