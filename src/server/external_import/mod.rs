//! External AI app import & security review center (Claude Code, Codex, Cursor).

mod apply;
mod parsers;
mod sessions;

use apply::{ImportSelection, PendingReviewItem, ReviewItemStatus};
pub(crate) use parsers::{ConflictStatus, ImportSourceId};

use crate::server::{
    builtin_plugins::ToolCatalog,
    plugin_runtime::{self, PluginRuntime},
    skill_packages::mcp_packages,
};
use crate::tools::Workspace;
use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

#[derive(Clone)]
struct ImportRouteState {
    runtime: Arc<PluginRuntime>,
    workspace: Arc<Workspace>,
    home: Option<PathBuf>,
    grow_config_dir: PathBuf,
    mcp_config_path: PathBuf,
    mutation: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Clone, Debug, Serialize)]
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

#[derive(Clone, Debug, Serialize)]
pub struct PreviewMcpItem {
    pub id: String,
    pub name: String,
    pub transport: String,
    pub command_summary: String,
    pub env_keys: Vec<String>,
    pub requires_review: bool,
    pub conflict: ConflictStatus,
}

#[derive(Clone, Debug, Serialize)]
pub struct PreviewProjectItem {
    pub id: String,
    pub path: String,
    pub title: String,
    pub exists_on_disk: bool,
    pub conflict: ConflictStatus,
}

#[derive(Clone, Debug, Serialize)]
pub struct PreviewRuleItem {
    pub id: String,
    pub title: String,
    pub target_label: String,
    pub preview: String,
    pub conflict: ConflictStatus,
}

#[derive(Clone, Debug, Serialize)]
pub struct PreviewSkillItem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub conflict: ConflictStatus,
}

#[derive(Clone, Debug, Serialize)]
pub struct PreviewHookItem {
    pub id: String,
    pub event: String,
    pub matcher: String,
    pub command: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ImportPreview {
    pub source: ImportSourceId,
    pub revision: String,
    pub source_name: String,
    pub detected: bool,
    pub location_hint: String,
    pub mcp_servers: Vec<PreviewMcpItem>,
    pub projects: Vec<PreviewProjectItem>,
    pub sessions: Vec<sessions::PreviewSession>,
    pub rules: Vec<PreviewRuleItem>,
    pub skills: Vec<PreviewSkillItem>,
    pub hooks: Vec<PreviewHookItem>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ImportSourcesResponse {
    pub sources: Vec<ImportSourceSummary>,
    pub pending_reviews: Vec<PendingReviewItem>,
    pub pending_count: usize,
}

fn preview_revision(source: ImportSourceId, bundle: &parsers::ParsedSourceBundle) -> String {
    static KEY: OnceLock<[u8; 32]> = OnceLock::new();
    let key = KEY.get_or_init(|| {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).expect("system random source");
        bytes
    });
    let mut digest = Sha256::new();
    digest.update(source.as_str());
    digest.update(serde_json::to_vec(bundle).expect("serializable import preview"));
    // The revision must not reveal whether a guessed credential matches the source.
    digest.update(key);
    format!("{:x}", digest.finalize())
}

fn pending_reviews_at(
    state: &apply::ImportState,
    mcp_path: Option<&Path>,
) -> anyhow::Result<Vec<PendingReviewItem>> {
    let servers = mcp_path
        .map(apply::read_mcp_root)
        .transpose()?
        .and_then(|mut root| root.remove("mcpServers"))
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    Ok(apply::review_items(state, &servers))
}

fn annotate_conflicts(
    bundle: &mut parsers::ParsedSourceBundle,
    workspace_root: &Path,
    mcp_path: Option<&Path>,
) {
    let existing_mcp = mcp_path
        .and_then(|path| apply::read_mcp_root(path).ok())
        .and_then(|mut root| root.remove("mcpServers"))
        .unwrap_or_default();
    for srv in &mut bundle.mcp_servers {
        srv.conflict = if existing_mcp.get(&srv.name).is_some() {
            ConflictStatus::Exists
        } else {
            ConflictStatus::New
        };
    }

    let existing_projects = apply::existing_project_keys(workspace_root);
    for proj in &mut bundle.projects {
        let key = parsers::project_key(&proj.path);
        proj.conflict = if existing_projects.contains(&key) {
            ConflictStatus::Exists
        } else {
            ConflictStatus::New
        };
    }
}

pub(crate) fn scan_sources_at(
    home: &Path,
    workspace_root: &Path,
    grow_config_dir: &Path,
    mcp_path: Option<&Path>,
) -> anyhow::Result<ImportSourcesResponse> {
    let state = apply::load_import_state(grow_config_dir)?;
    let mut sources = Vec::new();
    for id in ImportSourceId::all() {
        let mut bundle = parsers::parse_source(id, home, grow_config_dir);
        annotate_conflicts(&mut bundle, workspace_root, mcp_path);
        let rec = state.sources.get(&id);
        sources.push(ImportSourceSummary {
            id,
            name: id.display_name().to_owned(),
            detected: bundle.detected,
            location_hint: bundle.location_hint,
            mcp_count: bundle.mcp_servers.len(),
            project_count: bundle.projects.len(),
            rule_count: bundle.rules.len(),
            skill_count: bundle.skills.len(),
            hook_count: bundle.hooks.len(),
            last_imported_at: rec.map(|r| r.last_imported_at),
            imported_items: rec.map_or(0, |r| r.imported_items),
        });
    }
    let pending_reviews = pending_reviews_at(&state, mcp_path)?;
    Ok(ImportSourcesResponse {
        sources,
        pending_count: pending_reviews.len(),
        pending_reviews,
    })
}

pub(crate) fn preview_source_at(
    source: ImportSourceId,
    home: &Path,
    workspace_root: &Path,
    grow_config_dir: &Path,
    mcp_path: Option<&Path>,
) -> ImportPreview {
    let mut bundle = parsers::parse_source(source, home, grow_config_dir);
    sessions::scan(source, home, &mut bundle, &[]);
    annotate_conflicts(&mut bundle, workspace_root, mcp_path);
    ImportPreview {
        source,
        revision: preview_revision(source, &bundle),
        sessions: sessions::preview(&bundle.sessions, workspace_root),
        source_name: source.display_name().to_owned(),
        detected: bundle.detected,
        location_hint: bundle.location_hint,
        mcp_servers: bundle
            .mcp_servers
            .into_iter()
            .map(|s| PreviewMcpItem {
                id: s.id,
                name: s.name,
                transport: s.transport,
                command_summary: s.command_summary,
                env_keys: s.env_keys,
                requires_review: s.requires_review,
                conflict: s.conflict,
            })
            .collect(),
        projects: bundle
            .projects
            .into_iter()
            .map(|p| PreviewProjectItem {
                id: p.id,
                path: p.path,
                title: p.title,
                exists_on_disk: p.exists_on_disk,
                conflict: p.conflict,
            })
            .collect(),
        rules: bundle
            .rules
            .into_iter()
            .map(|r| PreviewRuleItem {
                id: r.id,
                title: r.title,
                target_label: r.target_label,
                preview: r.preview,
                conflict: r.conflict,
            })
            .collect(),
        skills: bundle
            .skills
            .into_iter()
            .map(|s| PreviewSkillItem {
                id: s.id,
                name: s.name,
                description: s.description,
                conflict: s.conflict,
            })
            .collect(),
        hooks: bundle
            .hooks
            .into_iter()
            .map(|h| PreviewHookItem {
                id: h.id,
                event: h.event,
                matcher: h.matcher,
                command: h.command,
            })
            .collect(),
    }
}

fn json_err(status: StatusCode, err: anyhow::Error) -> Response {
    (status, Json(json!({ "error": format!("{err:#}") }))).into_response()
}

#[derive(Deserialize)]
struct SourceRequest {
    source: ImportSourceId,
}

#[derive(Deserialize)]
struct ApplyRequest {
    source: ImportSourceId,
    revision: String,
    #[serde(default)]
    selection: ImportSelection,
}

#[derive(Deserialize)]
struct ReviewRequest {
    review_id: String,
    action: ReviewAction,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ReviewAction {
    Approve,
    Dismiss,
}

async fn get_sources(State(st): State<ImportRouteState>) -> Response {
    let Some(home) = st.home else {
        return json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            anyhow::anyhow!("无法定位用户主目录"),
        );
    };
    let ws = st.workspace.root().to_path_buf();
    let cfg = st.grow_config_dir.clone();
    let mcp = st.mcp_config_path.clone();
    match tokio::task::spawn_blocking(move || scan_sources_at(&home, &ws, &cfg, Some(&mcp))).await {
        Ok(Ok(resp)) => Json(resp).into_response(),
        Ok(Err(err)) => json_err(StatusCode::INTERNAL_SERVER_ERROR, err),
        Err(err) => json_err(StatusCode::INTERNAL_SERVER_ERROR, err.into()),
    }
}

async fn post_preview(
    State(st): State<ImportRouteState>,
    Json(req): Json<SourceRequest>,
) -> Response {
    let Some(home) = st.home else {
        return json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            anyhow::anyhow!("无法定位用户主目录"),
        );
    };
    let ws = st.workspace.root().to_path_buf();
    let cfg = st.grow_config_dir.clone();
    let mcp = st.mcp_config_path.clone();
    let source = req.source;
    match tokio::task::spawn_blocking(move || {
        preview_source_at(source, &home, &ws, &cfg, Some(&mcp))
    })
    .await
    {
        Ok(preview) => Json(preview).into_response(),
        Err(err) => json_err(StatusCode::INTERNAL_SERVER_ERROR, err.into()),
    }
}

async fn post_apply(State(st): State<ImportRouteState>, Json(req): Json<ApplyRequest>) -> Response {
    let Some(home) = st.home.clone() else {
        return json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            anyhow::anyhow!("无法定位用户主目录"),
        );
    };
    let mcp_path = st.mcp_config_path.clone();
    let guard = st.mutation.clone().lock_owned().await;
    let ws = st.workspace.root().to_path_buf();
    let cfg = st.grow_config_dir.clone();
    let source = req.source;
    let res = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let mut bundle = parsers::parse_source(source, &home, &cfg);
        sessions::scan(source, &home, &mut bundle, &req.selection.session_ids);
        anyhow::ensure!(
            req.selection
                .session_ids
                .iter()
                .all(|id| bundle.sessions.iter().any(|s| &s.info.id == id)),
            "会话已变更，请重新预览"
        );
        annotate_conflicts(&mut bundle, &ws, Some(&mcp_path));
        anyhow::ensure!(
            preview_revision(source, &bundle) == req.revision,
            "配置已变更，请重新预览"
        );
        let (report, state) =
            apply::apply_bundle(source, &bundle, &req.selection, &ws, &cfg, &mcp_path)?;
        let pending = pending_reviews_at(&state, Some(&mcp_path))?;
        Ok((report, pending))
    })
    .await;

    let (report, pending_reviews) = match res {
        Ok(Ok(pair)) => pair,
        Ok(Err(err)) => return json_err(StatusCode::BAD_REQUEST, err),
        Err(err) => return json_err(StatusCode::INTERNAL_SERVER_ERROR, err.into()),
    };

    if report.mcp_imported > 0
        && let Ok(catalog) = st
            .runtime
            .service::<ToolCatalog>(plugin_runtime::ROOT, "tools")
    {
        if let Err(error) =
            mcp_packages::reload_from_disk(&st.runtime, &catalog.packages, &st.mcp_config_path)
                .await
        {
            tracing::warn!(%error, "could not load imported MCP configuration");
        }
    }

    Json(json!({
        "report": report,
        "pending_count": pending_reviews.len(),
        "pending_reviews": pending_reviews,
    }))
    .into_response()
}

async fn post_review(
    State(st): State<ImportRouteState>,
    Json(req): Json<ReviewRequest>,
) -> Response {
    match review(&st, req).await {
        Ok(pending_reviews) => Json(json!({
            "pending_count": pending_reviews.len(),
            "pending_reviews": pending_reviews,
        }))
        .into_response(),
        Err(err) => json_err(StatusCode::BAD_REQUEST, err),
    }
}

async fn review(
    st: &ImportRouteState,
    req: ReviewRequest,
) -> anyhow::Result<Vec<PendingReviewItem>> {
    let _guard = st.mutation.lock().await;
    let mut state = apply::load_import_state(&st.grow_config_dir)?;
    let original = apply::read_mcp_root(&st.mcp_config_path)?;
    let mut root = original.clone();
    let mut servers = root
        .remove("mcpServers")
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    let item = apply::review_items(&state, &servers)
        .into_iter()
        .find(|item| item.id == req.review_id)
        .ok_or_else(|| anyhow::anyhow!("待审核条目不存在"))?;
    if let Some(name) = item.target_id {
        let mut entry = servers[&name].clone();
        let approve = req.action == ReviewAction::Approve;
        entry["enabled"] = json!(approve);
        entry["pending_review"] = json!(!approve);
        entry["import_review"]["status"] = json!(if approve {
            ReviewItemStatus::Approved
        } else {
            ReviewItemStatus::Dismissed
        });
        let expected = servers
            .insert(name.clone(), entry)
            .expect("review server exists");
        root.insert("mcpServers".into(), Value::Object(servers));
        let persist_review = || {
            anyhow::ensure!(
                apply::read_mcp_root(&st.mcp_config_path)? == original,
                "MCP 配置已变更，请重新审核"
            );
            apply::write_secret_file(&st.mcp_config_path, &serde_json::to_vec_pretty(&root)?)
        };
        if approve {
            let catalog = st
                .runtime
                .service::<ToolCatalog>(plugin_runtime::ROOT, "tools")?;
            mcp_packages::reload_from_disk(&st.runtime, &catalog.packages, &st.mcp_config_path)
                .await?;
            mcp_packages::approve_import(
                &st.runtime,
                &catalog.packages,
                &name,
                &expected,
                persist_review,
            )
            .await?;
        } else {
            persist_review()?;
        }
    } else {
        anyhow::ensure!(req.action == ReviewAction::Dismiss, "外部 Hooks 保持隔离");
        if let Some(hook) = state
            .pending_reviews
            .iter_mut()
            .find(|hook| hook.id == item.id)
        {
            hook.status = ReviewItemStatus::Dismissed;
        }
        apply::save_import_state(&st.grow_config_dir, &state)?;
    }
    pending_reviews_at(&state, Some(&st.mcp_config_path))
}

pub(crate) fn router(
    runtime: Arc<PluginRuntime>,
    workspace: Arc<Workspace>,
    config_path: PathBuf,
) -> Router {
    let grow_config_dir = config_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(crate::server::ai_proxy::config_dir);
    let state = ImportRouteState {
        runtime,
        workspace,
        home: parsers::user_home_dir(),
        mcp_config_path: mcp_packages::config_path(&grow_config_dir),
        grow_config_dir,
        mutation: Default::default(),
    };
    Router::new()
        .route("/agent/import/sources", get(get_sources))
        .route("/agent/import/preview", post(post_preview))
        .route("/agent/import/apply", post(post_apply))
        .route("/agent/import/review", post(post_review))
        .layer(axum::middleware::from_fn(
            crate::server::ai_proxy::guard_settings_origin,
        ))
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn scans_claude_code_redacts_secrets_and_quarantines_stdio_and_hooks() {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path().join("home");
        let grow = tmp.path().join("grow");
        let ws = tmp.path().join("workspace");
        let proj = tmp.path().join("demo-proj");
        fs::create_dir_all(home.join(".claude/commands")).unwrap();
        fs::create_dir_all(&grow).unwrap();
        fs::create_dir_all(&ws).unwrap();
        fs::create_dir_all(&proj).unwrap();

        fs::write(
            home.join(".claude.json"),
            json!({
                "mcpServers": {
                    "github": {
                        "command": "npx",
                        "args": ["-y", "@modelcontextprotocol/server-github", "--token=test-arg-secret"],
                        "env": { "GITHUB_TOKEN": "ghp_super_secret_token_123" }
                    },
                    "remote-docs": {
                        "url": "https://docs.example.com/mcp?token=test-query-secret",
                        "headers": { "Authorization": "Bearer secret_xyz" }
                    }
                },
                "projects": {
                    proj.to_string_lossy().to_string(): {}
                }
            })
            .to_string(),
        )
        .unwrap();

        fs::write(
            home.join(".claude/settings.json"),
            json!({
                "hooks": {
                    "PreToolUse": [
                        {
                            "matcher": "Bash",
                            "hooks": [{ "type": "command", "command": "echo test-hook-secret" }]
                        }
                    ]
                }
            })
            .to_string(),
        )
        .unwrap();

        fs::write(home.join(".claude/CLAUDE.md"), "Always run tests.").unwrap();
        fs::write(proj.join("CLAUDE.md"), "Project rule: use snake_case.").unwrap();
        fs::write(
            home.join(".claude/commands/review-pr.md"),
            "Check git diff carefully.",
        )
        .unwrap();

        let mcp_path = grow.join("mcp-servers.json");
        let preview = preview_source_at(
            ImportSourceId::ClaudeCode,
            &home,
            &ws,
            &grow,
            Some(&mcp_path),
        );

        assert!(preview.detected);
        assert_eq!(preview.mcp_servers.len(), 2);
        let preview_json = serde_json::to_string(&preview).unwrap();
        assert!(
            !preview_json.contains("ghp_super_secret_token_123"),
            "preview must never leak raw env secret"
        );
        assert!(
            !preview_json.contains("secret_xyz"),
            "preview must never leak raw header secret"
        );
        for secret in ["test-arg-secret", "test-query-secret", "test-hook-secret"] {
            assert!(!preview_json.contains(secret));
        }
        assert!(
            !ws.join(".codex-workspace-mcp").exists(),
            "preview must be read-only"
        );
        assert!(
            preview
                .mcp_servers
                .iter()
                .any(|m| m.name == "github" && m.requires_review)
        );
        assert!(
            preview
                .mcp_servers
                .iter()
                .any(|m| m.name == "remote-docs" && !m.requires_review)
        );
        assert_eq!(preview.projects.len(), 1);
        assert_eq!(preview.rules.len(), 2);
        assert_eq!(preview.skills.len(), 1);
        assert_eq!(preview.hooks.len(), 1);

        // Apply selected items
        let selection = ImportSelection {
            mcp_ids: preview.mcp_servers.iter().map(|m| m.id.clone()).collect(),
            project_ids: preview.projects.iter().map(|p| p.id.clone()).collect(),
            session_ids: vec![],
            rule_ids: preview.rules.iter().map(|r| r.id.clone()).collect(),
            skill_ids: preview.skills.iter().map(|s| s.id.clone()).collect(),
            hook_ids: preview.hooks.iter().map(|h| h.id.clone()).collect(),
        };
        let mut bundle = parsers::parse_source(ImportSourceId::ClaudeCode, &home, &grow);
        annotate_conflicts(&mut bundle, &ws, Some(&mcp_path));
        let (report, state) = apply::apply_bundle(
            ImportSourceId::ClaudeCode,
            &bundle,
            &selection,
            &ws,
            &grow,
            &mcp_path,
        )
        .unwrap();

        assert_eq!(report.mcp_imported, 2);
        assert_eq!(report.projects_imported, 1);
        assert_eq!(report.rules_imported, 2);
        assert_eq!(report.skills_imported, 1);
        assert_eq!(report.hooks_quarantined, 1);

        // Stdio MCP server must be written with enabled=false & queued for review
        let saved_mcp: Value = serde_json::from_slice(&fs::read(&mcp_path).unwrap()).unwrap();
        assert_eq!(saved_mcp["mcpServers"]["github"]["enabled"], json!(false));
        assert!(
            saved_mcp["mcpServers"]["remote-docs"]
                .get("enabled")
                .is_none()
        );

        assert_eq!(
            pending_reviews_at(&state, Some(&mcp_path)).unwrap().len(),
            2
        );
        assert!(proj.join("AGENTS.md").is_file());
        let assets = grow.join("imported-assets");
        assert!(
            crate::runtime::flow_skills::read(&assets, "review-pr")
                .unwrap()
                .is_ok()
        );
        assert!(
            crate::context::project_notes::imported_global_rules(Some(&grow.join("providers.yml")))
                .unwrap()
                .contains("Always run tests.")
        );
        let (retry, latest) = apply::apply_bundle(
            ImportSourceId::ClaudeCode,
            &bundle,
            &selection,
            &ws,
            &grow,
            &mcp_path,
        )
        .unwrap();
        assert_eq!(
            retry.mcp_imported
                + retry.projects_imported
                + retry.rules_imported
                + retry.skills_imported
                + retry.hooks_quarantined,
            0
        );
        assert_eq!(
            latest.sources[&ImportSourceId::ClaudeCode].imported_items,
            7
        );
        assert_eq!(
            pending_reviews_at(&latest, Some(&mcp_path)).unwrap().len(),
            2
        );
    }

    #[test]
    fn parses_codex_toml_and_normalizes_windows_paths() {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path().join("home");
        let grow = tmp.path().join("grow");
        fs::create_dir_all(home.join(".codex/skills/my-skill")).unwrap();
        fs::create_dir_all(&grow).unwrap();

        fs::write(
            home.join(".codex/config.toml"),
            r#"
[mcp_servers.context7]
command = "npx"
args = ["-y", "@upstash/context7-mcp"]

[projects."C:\\Work\\MyApp\\"]
trust_level = "trusted"
"#,
        )
        .unwrap();
        fs::write(
            home.join(".codex/skills/my-skill/SKILL.md"),
            "---\nname: my-skill\ndescription: Custom helper\n---\n\nBody\n",
        )
        .unwrap();

        let bundle = parsers::parse_source(ImportSourceId::Codex, &home, &grow);
        assert!(bundle.detected);
        assert_eq!(bundle.mcp_servers.len(), 1);
        assert_eq!(bundle.mcp_servers[0].name, "context7");
        assert_eq!(bundle.skills.len(), 1);
        assert_eq!(bundle.projects.len(), 1);
        assert!(!bundle.projects[0].path.contains('\\'));
        assert_eq!(
            parsers::normalize_slashes(Path::new(r"\\?\C:\Users\dev\repo")),
            "C:/Users/dev/repo"
        );
    }

    #[test]
    fn codex_preview_reads_user_skills_and_deduplicates_destinations() {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path().join("home");
        let grow = tmp.path().join("grow");
        for (directory, name) in [
            (".codex/skills/shared", "shared"),
            (".agents/skills/shared", "shared"),
            (".agents/skills/personal", "personal"),
        ] {
            let skill_dir = home.join(directory);
            fs::create_dir_all(&skill_dir).unwrap();
            fs::write(
                skill_dir.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: User skill\n---\n\nBody\n"),
            )
            .unwrap();
        }

        let preview = preview_source_at(ImportSourceId::Codex, &home, &grow, &grow, None);
        let names: Vec<_> = preview
            .skills
            .iter()
            .map(|skill| skill.name.as_str())
            .collect();
        assert_eq!(names, ["shared", "personal"]);
        assert!(!grow.exists());
    }

    #[tokio::test]
    async fn changed_source_requires_new_preview_and_failed_review_stays_pending() {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path().join("home");
        let grow = tmp.path().join("grow");
        let ws = tmp.path().join("workspace");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&ws).unwrap();
        let source_path = home.join(".claude.json");
        let source = ImportSourceId::ClaudeCode;
        let config = |arg: &str| {
            json!({
                "mcpServers": { "fixture": {
                    "command": tmp.path().join("does-not-exist"),
                    "args": [arg]
                }}
            })
        };
        fs::write(&source_path, config("before").to_string()).unwrap();
        let (runtime, catalog) = crate::server::skill_packages::test_runtime();
        let st = ImportRouteState {
            runtime,
            home: Some(home.clone()),
            workspace: Arc::new(Workspace::new(ws.clone()).unwrap()),
            grow_config_dir: grow.clone(),
            mcp_config_path: grow.join("mcp-servers.json"),
            mutation: Default::default(),
        };
        let request = |revision| ApplyRequest {
            source,
            revision,
            selection: ImportSelection {
                mcp_ids: vec!["mcp:fixture".into()],
                ..Default::default()
            },
        };
        let preview = || preview_source_at(source, &home, &ws, &grow, Some(&st.mcp_config_path));
        let previous = preview();
        fs::write(&source_path, config("after").to_string()).unwrap();
        let rejected = post_apply(State(st.clone()), Json(request(previous.revision))).await;
        assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);
        assert!(!st.mcp_config_path.exists());
        let applied = post_apply(State(st.clone()), Json(request(preview().revision))).await;
        assert_eq!(applied.status(), StatusCode::OK);
        let pending =
            pending_reviews_at(&apply::ImportState::default(), Some(&st.mcp_config_path)).unwrap();
        assert_eq!(pending.len(), 1);
        let direct =
            mcp_packages::set_enabled(&st.runtime, &catalog.packages, "mcp-fixture", true, true)
                .await;
        assert!(direct.unwrap_err().to_string().contains("审核"));
        let id = pending[0].id.clone();
        let failed_review = review(
            &st,
            ReviewRequest {
                review_id: id.clone(),
                action: ReviewAction::Approve,
            },
        )
        .await;
        assert!(failed_review.is_err());
        let still_pending =
            pending_reviews_at(&apply::ImportState::default(), Some(&st.mcp_config_path)).unwrap();
        assert_eq!(still_pending.len(), 1);
        let config = apply::read_mcp_root(&st.mcp_config_path).unwrap();
        assert_eq!(config["mcpServers"]["fixture"]["enabled"], false);
        assert_eq!(config["mcpServers"]["fixture"]["pending_review"], true);
        let dismissed = review(
            &st,
            ReviewRequest {
                review_id: id,
                action: ReviewAction::Dismiss,
            },
        )
        .await
        .unwrap();
        assert!(dismissed.is_empty());
    }

    #[test]
    fn detects_cursor_folder_uri_and_preserves_conditional_rule_scope() {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path().join("home");
        let grow = tmp.path().join("grow");
        let project = tmp.path().join("project with space");
        let store = home.join(".config/Cursor/User/workspaceStorage/example");
        fs::create_dir_all(home.join(".cursor")).unwrap();
        fs::create_dir_all(&store).unwrap();
        fs::create_dir_all(project.join(".cursor/rules")).unwrap();
        let url = url::Url::from_directory_path(&project).unwrap();
        fs::write(
            store.join("workspace.json"),
            json!({"folder": url.as_str()}).to_string(),
        )
        .unwrap();
        for (name, always) in [("shared", true), ("conditional", false)] {
            fs::write(
                project.join(format!(".cursor/rules/{name}.mdc")),
                format!("---\nalwaysApply: {always}\n---\n\n{name} instructions\n"),
            )
            .unwrap();
        }
        let cursor = parsers::parse_source(ImportSourceId::Cursor, &home, &grow);
        assert_eq!(cursor.projects.len(), 1);
        assert!(cursor.projects[0].exists_on_disk);
        assert_eq!(cursor.rules.len(), 1);
        assert_eq!(cursor.rules[0].content.trim(), "shared instructions");
    }
}
