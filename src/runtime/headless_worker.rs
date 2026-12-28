//! Headless single-task worker mode (`--headless-worker`) with per-task state isolation.
//!
//! Designed for concurrent multi-process orchestration (e.g. `agent-v5` Go Runner
//! `QuickAgentHeadlessAdapter`): every worker isolates its SQLite DB, index cache,
//! context assets, visual artifacts, and logs inside `--state-dir` so N concurrent
//! worker processes experience zero `SQLITE_BUSY` lock contention and emit a
//! deterministic exit code plus structured JSON output.

use anyhow::{Context, Result, bail, ensure};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    env,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

use crate::{
    runtime::single_agent,
    server::{
        agent_service::{self, AgentServiceState, PermissionMode},
        ai_proxy,
    },
    tools::Workspace,
};

pub(crate) const EXIT_OK: i32 = 0;
pub(crate) const EXIT_FAILED: i32 = 1;
pub(crate) const EXIT_TIMEOUT: i32 = 124;
pub(crate) const EXIT_CANCELLED: i32 = 130;

#[derive(Debug, Clone)]
pub(crate) struct HeadlessWorkerOptions {
    pub state_dir: PathBuf,
    pub task_id: String,
    pub prompt: String,
    pub output_json: PathBuf,
    pub timeout_secs: u64,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub reasoning_effort: Option<String>,
    pub workspace: PathBuf,
    pub config_dir: Option<PathBuf>,
    pub token_plan_config: Option<PathBuf>,
    pub permission_mode: PermissionMode,
    pub max_rounds: usize,
}

#[derive(Debug, Serialize)]
pub(crate) struct HeadlessWorkerOutput {
    pub schema_version: u32,
    pub task_id: String,
    pub status: String,
    pub exit_code: i32,
    pub model: String,
    pub provider: String,
    pub state_dir: String,
    pub workspace: String,
    pub db_path: String,
    pub log_path: String,
    pub elapsed_ms: u64,
    pub final_reply: String,
    pub tool_calls_count: i64,
    pub usage: Option<Value>,
    pub error: Option<String>,
}

fn next_flag_value(args: &[String], index: &mut usize, flag: &str) -> Result<String> {
    *index += 1;
    args.get(*index)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("{flag} requires a value"))
}

pub(crate) fn parse_options(
    args: &[String],
    cwd: &Path,
) -> Result<Option<HeadlessWorkerOptions>> {
    if !args.iter().any(|arg| arg == "--headless-worker") {
        return Ok(None);
    }

    let mut state_dir: Option<PathBuf> = None;
    let mut task_id: Option<String> = None;
    let mut prompt: Option<String> = None;
    let mut prompt_file: Option<PathBuf> = None;
    let mut output_json: Option<PathBuf> = None;
    let mut timeout_secs: u64 = 600;
    let mut model: Option<String> = None;
    let mut provider: Option<String> = None;
    let mut reasoning_effort: Option<String> = None;
    let mut workspace: Option<PathBuf> = None;
    let mut config_dir: Option<PathBuf> = None;
    let mut token_plan_config: Option<PathBuf> = None;
    let mut permission_mode = PermissionMode::FullAccess;
    let mut max_rounds = single_agent::NO_ROUND_LIMIT;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--headless-worker" => {}
            "--state-dir" => {
                state_dir = Some(PathBuf::from(next_flag_value(args, &mut i, "--state-dir")?));
            }
            "--task-id" => {
                task_id = Some(next_flag_value(args, &mut i, "--task-id")?);
            }
            "--prompt" => {
                prompt = Some(next_flag_value(args, &mut i, "--prompt")?);
            }
            "--prompt-file" => {
                prompt_file = Some(PathBuf::from(next_flag_value(args, &mut i, "--prompt-file")?));
            }
            "--output-json" => {
                output_json = Some(PathBuf::from(next_flag_value(args, &mut i, "--output-json")?));
            }
            "--timeout-secs" => {
                let raw = next_flag_value(args, &mut i, "--timeout-secs")?;
                timeout_secs = raw
                    .parse::<u64>()
                    .with_context(|| format!("invalid --timeout-secs `{raw}`"))?;
                ensure!(timeout_secs >= 1, "--timeout-secs must be >= 1");
            }
            "--model" => {
                model = Some(next_flag_value(args, &mut i, "--model")?);
            }
            "--provider" => {
                provider = Some(next_flag_value(args, &mut i, "--provider")?);
            }
            "--reasoning-effort" => {
                reasoning_effort = Some(next_flag_value(args, &mut i, "--reasoning-effort")?);
            }
            "--workspace" => {
                workspace = Some(PathBuf::from(next_flag_value(args, &mut i, "--workspace")?));
            }
            "--config-dir" => {
                config_dir = Some(PathBuf::from(next_flag_value(args, &mut i, "--config-dir")?));
            }
            "--token-plan-config" => {
                token_plan_config = Some(PathBuf::from(next_flag_value(
                    args,
                    &mut i,
                    "--token-plan-config",
                )?));
            }
            "--permission-mode" => {
                let raw = next_flag_value(args, &mut i, "--permission-mode")?;
                permission_mode = PermissionMode::parse(&raw)
                    .ok_or_else(|| anyhow::anyhow!("invalid --permission-mode `{raw}`"))?;
            }
            "--max-rounds" => {
                let raw = next_flag_value(args, &mut i, "--max-rounds")?;
                max_rounds = raw
                    .parse::<usize>()
                    .with_context(|| format!("invalid --max-rounds `{raw}`"))?;
                ensure!(max_rounds >= 1, "--max-rounds must be >= 1");
            }
            other if other.starts_with("--") => {
                bail!("unknown --headless-worker flag `{other}`");
            }
            _ => {}
        }
        i += 1;
    }

    let state_dir = state_dir.ok_or_else(|| {
        anyhow::anyhow!("--headless-worker requires --state-dir <path> for SQLite/log isolation")
    })?;
    std::fs::create_dir_all(&state_dir)
        .with_context(|| format!("creating state dir {}", state_dir.display()))?;
    let state_dir = state_dir.canonicalize().unwrap_or(state_dir);

    let resolved_prompt = match (prompt, prompt_file) {
        (Some(_), Some(_)) => bail!("specify either --prompt or --prompt-file, not both"),
        (Some(text), None) => text,
        (None, Some(path)) => std::fs::read_to_string(&path)
            .with_context(|| format!("reading --prompt-file {}", path.display()))?,
        (None, None) => bail!("--headless-worker requires --prompt or --prompt-file"),
    };
    ensure!(
        !resolved_prompt.trim().is_empty(),
        "--headless-worker prompt must not be empty"
    );

    let task_id = task_id
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("task_{}", agent_service::uuid_like()));
    ensure!(
        task_id.len() <= 128
            && task_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
        "invalid --task-id `{task_id}`: only ASCII alphanumeric, '-' and '_' allowed"
    );

    let output_json = output_json.unwrap_or_else(|| state_dir.join("output.json"));
    let workspace = workspace
        .or_else(|| {
            env::var_os("WORKSPACE_ROOT")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| cwd.to_path_buf());
    std::fs::create_dir_all(&workspace)
        .with_context(|| format!("ensuring workspace {}", workspace.display()))?;
    let workspace = workspace.canonicalize().unwrap_or(workspace);

    let token_plan_config = token_plan_config.or_else(|| {
        env::var_os("QUICKAGENT_TOKEN_PLAN_CONFIG")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    });

    Ok(Some(HeadlessWorkerOptions {
        state_dir,
        task_id,
        prompt: resolved_prompt,
        output_json,
        timeout_secs,
        model,
        provider,
        reasoning_effort,
        workspace,
        config_dir,
        token_plan_config,
        permission_mode,
        max_rounds,
    }))
}

pub(crate) fn log_file_path(opts: &HeadlessWorkerOptions) -> PathBuf {
    opts.state_dir
        .join("logs")
        .join(format!("worker-{}.log", opts.task_id))
}

fn configure_state(state: &mut AgentServiceState, opts: &HeadlessWorkerOptions) -> Result<()> {
    state.permission_mode = opts.permission_mode;

    if let Some(ref token_plan_path) = opts.token_plan_config {
        ai_proxy::apply_token_plan_config(
            state,
            token_plan_path,
            opts.model.as_deref(),
            opts.reasoning_effort.as_deref(),
        )?;
        return Ok(());
    }

    if let Some(ref provider) = opts.provider {
        ensure!(
            state.use_provider(provider),
            "configured provider `{provider}` is unavailable"
        );
    }

    if let Some(ref requested_model) = opts.model {
        if let Some(mapped) = state.model_map.get(requested_model).cloned() {
            state.default_model = mapped;
        } else if state
            .model_map
            .values()
            .any(|upstream| upstream == requested_model)
            || state.model_map.is_empty()
        {
            state.default_model = requested_model.clone();
        } else {
            bail!(
                "model `{requested_model}` is not registered on provider `{}`",
                state.provider_name
            );
        }
    }

    if let Some(ref effort) = opts.reasoning_effort {
        let canonical = crate::model::model_settings::canonical_effort(effort)
            .ok_or_else(|| anyhow::anyhow!("unsupported --reasoning-effort `{effort}`"))?;
        state.reasoning_effort = Some(canonical.to_owned());
    }

    ensure!(
        !state.provider_url.is_empty() && !state.default_model.is_empty(),
        "agent model provider/model is not configured (pass --token-plan-config or configure providers.yml)"
    );
    Ok(())
}

fn insert_headless_task(
    state_dir: &Path,
    project_workspace: &Path,
    task_id: &str,
    prompt: &str,
    state: &AgentServiceState,
) -> Result<()> {
    let mut conn = agent_service::open_db(state_dir)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let now = agent_service::now();
    tx.execute(
        "INSERT OR REPLACE INTO agent_tasks(id,prompt,model,status,created_at,updated_at,provider_name,reasoning_effort,fast_mode,permission_mode) VALUES (?1,?2,?3,'running',?4,?4,?5,?6,?7,?8)",
        params![
            task_id,
            prompt,
            state.default_model,
            now,
            state.provider_name,
            state.reasoning_effort,
            state.fast_mode,
            state.permission_mode.as_str(),
        ],
    )?;
    let ws_display = crate::tools::file_edit::display_path(project_workspace).replace('\\', "/");
    tx.execute(
        "INSERT OR REPLACE INTO agent_session_meta(task_id,archived,workspace,kind,watched_task_id) VALUES (?1,0,?2,'code',NULL)",
        params![task_id, ws_display],
    )?;
    tx.commit()?;
    Ok(())
}

fn collect_task_summary(state_dir: &Path, task_id: &str) -> Result<(String, i64, Option<Value>)> {
    let conn = agent_service::open_db(state_dir)?;
    let reply_raw: Option<String> = conn
        .query_row(
            "SELECT json_extract(data,'$.message.content') FROM agent_task_events WHERE task_id=?1 AND kind='assistant/message' ORDER BY seq DESC LIMIT 1",
            [task_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let tool_calls_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM agent_task_events WHERE task_id=?1 AND kind='tool/call'",
        [task_id],
        |row| row.get(0),
    )?;
    let usage_raw: Option<String> = conn
        .query_row(
            "SELECT data FROM agent_task_events WHERE task_id=?1 AND kind='context/usage' ORDER BY seq DESC LIMIT 1",
            [task_id],
            |row| row.get(0),
        )
        .optional()?;
    let usage = usage_raw
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
    Ok((reply_raw.unwrap_or_default(), tool_calls_count, usage))
}

fn write_json_atomic(path: &Path, value: &impl Serialize) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", agent_service::uuid_like()));
    let bytes = serde_json::to_vec_pretty(value)?;
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

pub(crate) async fn run(opts: HeadlessWorkerOptions) -> Result<i32> {
    let started = Instant::now();
    crate::tools::sys_info::set_launch_mode("headless-worker", true);

    let config_dir = opts
        .config_dir
        .clone()
        .unwrap_or_else(ai_proxy::config_dir);
    let config_path = config_dir.join("providers.yml");
    let state_workspace = Arc::new(Workspace::new(&opts.state_dir)?);

    let services = ai_proxy::AgentServices::start(&config_path, state_workspace, false).await?;
    let mut state = services.agent.clone();

    if let Err(err) = configure_state(&mut state, &opts) {
        let output = HeadlessWorkerOutput {
            schema_version: 1,
            task_id: opts.task_id.clone(),
            status: "failed".into(),
            exit_code: EXIT_FAILED,
            model: state.default_model.clone(),
            provider: state.provider_name.clone(),
            state_dir: crate::tools::file_edit::display_path(&opts.state_dir),
            workspace: crate::tools::file_edit::display_path(&opts.workspace),
            db_path: crate::tools::file_edit::display_path(
                &opts.state_dir.join(".codex-workspace-mcp/codex_state.db"),
            ),
            log_path: crate::tools::file_edit::display_path(&log_file_path(&opts)),
            elapsed_ms: started.elapsed().as_millis() as u64,
            final_reply: String::new(),
            tool_calls_count: 0,
            usage: None,
            error: Some(format!("{err:#}")),
        };
        let _ = write_json_atomic(&opts.output_json, &output);
        println!("{}", serde_json::to_string(&output)?);
        services.shutdown();
        return Ok(EXIT_FAILED);
    }

    insert_headless_task(
        &opts.state_dir,
        &opts.workspace,
        &opts.task_id,
        &opts.prompt,
        &state,
    )?;

    let cancel = CancellationToken::new();
    let timeout = Duration::from_secs(opts.timeout_secs);
    let task_future = single_agent::run_task_with_resource(
        state.clone(),
        opts.task_id.clone(),
        state.default_model.clone(),
        opts.prompt.clone(),
        opts.max_rounds,
        cancel.clone(),
        1,
        false,
        None,
    );

    let (status, exit_code, error_msg) = match tokio::time::timeout(timeout, task_future).await {
        Ok(Ok(())) => ("completed".to_owned(), EXIT_OK, None),
        Ok(Err(err)) => {
            let msg = format!("{err:#}");
            if cancel.is_cancelled() {
                let _ = agent_service::emit(
                    &opts.state_dir,
                    &opts.task_id,
                    "turn/end",
                    json!({"turn": 1, "reason": {"kind": "aborted"}}),
                )
                .await;
                let _ = agent_service::finish(&state, &opts.task_id, "cancelled").await;
                ("cancelled".to_owned(), EXIT_CANCELLED, Some(msg))
            } else {
                let _ = agent_service::emit(
                    &opts.state_dir,
                    &opts.task_id,
                    "turn/end",
                    json!({
                        "turn": 1,
                        "error": msg,
                        "reason": {"kind": "error", "error": {"message": msg, "code": "WORKER_FAILED"}},
                    }),
                )
                .await;
                let _ = agent_service::finish(&state, &opts.task_id, "failed").await;
                ("failed".to_owned(), EXIT_FAILED, Some(msg))
            }
        }
        Err(_) => {
            cancel.cancel();
            let msg = format!("headless worker timed out after {}s", opts.timeout_secs);
            let _ = agent_service::emit(
                &opts.state_dir,
                &opts.task_id,
                "turn/end",
                json!({
                    "turn": 1,
                    "error": msg,
                    "reason": {"kind": "timeout", "error": {"message": msg, "code": "WORKER_TIMEOUT"}},
                }),
            )
            .await;
            let _ = agent_service::finish(&state, &opts.task_id, "failed").await;
            ("timed_out".to_owned(), EXIT_TIMEOUT, Some(msg))
        }
    };

    let (final_reply, tool_calls_count, usage) =
        collect_task_summary(&opts.state_dir, &opts.task_id).unwrap_or_default();

    let output = HeadlessWorkerOutput {
        schema_version: 1,
        task_id: opts.task_id.clone(),
        status,
        exit_code,
        model: state.default_model.clone(),
        provider: state.provider_name.clone(),
        state_dir: crate::tools::file_edit::display_path(&opts.state_dir),
        workspace: crate::tools::file_edit::display_path(&opts.workspace),
        db_path: crate::tools::file_edit::display_path(
            &opts.state_dir.join(".codex-workspace-mcp/codex_state.db"),
        ),
        log_path: crate::tools::file_edit::display_path(&log_file_path(&opts)),
        elapsed_ms: started.elapsed().as_millis() as u64,
        final_reply,
        tool_calls_count,
        usage,
        error: error_msg,
    };

    write_json_atomic(&opts.output_json, &output)?;
    println!("{}", serde_json::to_string(&output)?);
    use std::io::Write;
    let _ = std::io::stdout().flush();

    services.shutdown();
    Ok(exit_code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_options_validates_required_flags_and_defaults() {
        let base = env::temp_dir().join(format!("qa-hw-parse-{}", agent_service::uuid_like()));
        let state = base.join("state");
        let ws = base.join("ws");
        std::fs::create_dir_all(&ws).unwrap();

        let missing_state: Vec<String> = ["codex-workspace-mcp", "--headless-worker", "--prompt", "hi"]
            .into_iter()
            .map(String::from)
            .collect();
        assert!(parse_options(&missing_state, &ws).is_err());

        let prompt_file = base.join("prompt.txt");
        std::fs::write(&prompt_file, "run audit").unwrap();
        let args: Vec<String> = vec![
            "codex-workspace-mcp".into(),
            "--headless-worker".into(),
            "--state-dir".into(),
            state.to_string_lossy().into_owned(),
            "--task-id".into(),
            "worker_01".into(),
            "--prompt-file".into(),
            prompt_file.to_string_lossy().into_owned(),
            "--timeout-secs".into(),
            "45".into(),
            "--model".into(),
            "deepseek-v4.1-flash".into(),
        ];
        let parsed = parse_options(&args, &ws).unwrap().expect("enabled");
        assert_eq!(parsed.task_id, "worker_01");
        assert_eq!(parsed.prompt, "run audit");
        assert_eq!(parsed.timeout_secs, 45);
        assert_eq!(parsed.model.as_deref(), Some("deepseek-v4.1-flash"));
        assert_eq!(parsed.output_json, parsed.state_dir.join("output.json"));
        assert_eq!(parsed.permission_mode, PermissionMode::FullAccess);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn headless_state_dirs_isolate_sqlite_writes_across_concurrent_tasks() {
        let base = env::temp_dir().join(format!("qa-hw-conc-{}", agent_service::uuid_like()));
        let shared_ws = base.join("shared-project");
        std::fs::create_dir_all(&shared_ws).unwrap();

        let mut handles = Vec::new();
        for idx in 0..4 {
            let state_dir = base.join(format!("worker-{idx}"));
            let ws = shared_ws.clone();
            handles.push(tokio::spawn(async move {
                std::fs::create_dir_all(&state_dir).unwrap();
                let mut state = agent_service::tests::test_state(&state_dir, "127.0.0.1:1".parse().unwrap());
                state.provider_name = "aliyun-token-plan".into();
                state.default_model = "deepseek-v4.1-flash".into();
                let task_id = format!("task_{idx}");
                insert_headless_task(&state_dir, &ws, &task_id, &format!("prompt-{idx}"), &state)
                    .unwrap();
                for step in 0..10 {
                    agent_service::emit(
                        &state_dir,
                        &task_id,
                        "assistant/message",
                        json!({"turn": 1, "step": step, "message": {"role": "assistant", "content": format!("reply-{idx}-{step}")}}),
                    )
                    .await
                    .unwrap();
                }
                let (reply, count, _) = collect_task_summary(&state_dir, &task_id).unwrap();
                assert_eq!(reply, format!("reply-{idx}-9"));
                assert_eq!(count, 0);
                // Confirm task_workspace resolves to shared_ws while DB lives in state_dir.
                let resolved_ws = crate::context::session_browser::task_workspace(&state_dir, &task_id).unwrap();
                assert_eq!(
                    resolved_ws.canonicalize().unwrap(),
                    ws.canonicalize().unwrap()
                );
            }));
        }
        for handle in handles {
            handle.await.unwrap();
        }
        assert!(
            !shared_ws.join(".codex-workspace-mcp").exists(),
            "shared project workspace must stay clean when state_dir is isolated"
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
