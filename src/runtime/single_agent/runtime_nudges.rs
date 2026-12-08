//! Layer-1 deterministic runtime self-reflection probes (`runtime_nudges`).
//!
//! Observes real per-step execution telemetry inside a turn (0 extra LLM calls)
//! and produces concise, strictly advisory `[Runtime Self-Check — Advisory]`
//! nudges appended to the ephemeral tail of the *next* model request only when
//! concrete inefficiency symptoms appear (repeat reads, consecutive errors,
//! shell bypasses of loaded structured libraries, serial read-only dripping,
//! or long-step checkpoints).
//!
//! - Zero tokens added on clean happy-path steps.
//! - Zero KV-cache prefix invalidation (delivered via `append_ephemeral_plan_tail`).
//! - Built-in per-probe cooldowns prevent nagging or repetition.

use crate::runtime::agent_program::libraries::Libraries;
use serde_json::Value;
use std::collections::BTreeMap;

const MAX_NUDGES_PER_STEP: usize = 2;
const REPEAT_READ_COOLDOWN: usize = 3;
const REPEAT_FAILURE_COOLDOWN: usize = 2;
const SHELL_BYPASS_COOLDOWN: usize = 4;
const SERIAL_DRIP_COOLDOWN: usize = 4;

/// One observed host tool call recorded during a `run_js` step.
#[derive(Clone, Debug, Default)]
pub(super) struct ObservedCall {
    pub tool: String,
    pub target: Option<String>,
    pub is_error: bool,
    pub is_read_only: bool,
    pub shell_cmd: Option<String>,
}

/// Metadata extracted before moving tool `args` into execution (avoids cloning large edit payloads).
#[derive(Clone, Debug)]
pub(super) struct PendingObservedCall {
    tool: String,
    target: Option<String>,
    is_read_only: bool,
    shell_cmd: Option<String>,
    modified_paths: Vec<String>,
}

/// Summary of all tool calls, timing breakdown, and terminal status observed in one `run_js` step.
#[derive(Clone, Debug, Default)]
pub(super) struct StepObservation {
    pub step: usize,
    pub failed: bool,
    pub calls: Vec<ObservedCall>,
    pub modified_paths: Vec<String>,
    pub llm_ms: u64,
    pub tools_ms: u64,
    pub slowest_tool: Option<(String, u64)>,
}

impl StepObservation {
    pub(super) fn new(step: usize) -> Self {
        Self {
            step,
            failed: false,
            calls: Vec::new(),
            modified_paths: Vec::new(),
            llm_ms: 0,
            tools_ms: 0,
            slowest_tool: None,
        }
    }

    pub(super) fn record_slowest(&mut self, label: impl Into<String>, elapsed_ms: u64) {
        let should_replace = self
            .slowest_tool
            .as_ref()
            .is_none_or(|(_, prev)| elapsed_ms > *prev);
        if should_replace {
            self.slowest_tool = Some((label.into(), elapsed_ms));
        }
    }

    /// Neutral, factual 1-line timing telemetry appended once to a step's immutable
    /// tool output so the model perceives real wall-clock cost without emotional nagging.
    pub(super) fn format_timing_footer(&self, turn_elapsed_ms: u64) -> String {
        let step_total = self.llm_ms.saturating_add(self.tools_ms);
        let llm = format_duration_compact(self.llm_ms);
        let tools = format_duration_compact(self.tools_ms);
        let turn = format_duration_compact(turn_elapsed_ms.max(step_total));
        let slowest_part = self
            .slowest_tool
            .as_ref()
            .filter(|(_, ms)| *ms >= 1_000)
            .map(|(label, ms)| format!("; slowest: {label} {}", format_duration_compact(*ms)))
            .unwrap_or_default();
        format!(
            "// [timing: step {} = {} (llm {}, tools {}{}) | turn {}]",
            self.step,
            format_duration_compact(step_total),
            llm,
            tools,
            slowest_part,
            turn
        )
    }

    pub(super) fn prepare_tool_call(tool: &str, args: &Value) -> PendingObservedCall {
        let target = extract_target(tool, args);
        let shell_cmd = if tool == "exec_command" {
            args.get("cmd")
                .or_else(|| args.get("command"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        } else {
            None
        };
        let mut modified_paths = Vec::new();
        collect_modified_paths(tool, args, &mut modified_paths);
        PendingObservedCall {
            tool: tool.to_owned(),
            target,
            is_read_only: is_readonly_probe_tool(tool),
            shell_cmd,
            modified_paths,
        }
    }

    pub(super) fn finish_tool_call(&mut self, pending: PendingObservedCall, is_error: bool) {
        if is_error {
            self.failed = true;
        } else {
            self.modified_paths.extend(pending.modified_paths);
        }
        self.calls.push(ObservedCall {
            tool: pending.tool,
            target: pending.target,
            is_error,
            is_read_only: pending.is_read_only,
            shell_cmd: pending.shell_cmd,
        });
    }

    #[cfg(test)]
    pub(super) fn record_tool_call(&mut self, tool: &str, args: &Value, is_error: bool) {
        let pending = Self::prepare_tool_call(tool, args);
        self.finish_tool_call(pending, is_error);
    }
}

/// Per-turn ephemeral tracker (not persisted to SQLite; reset each turn).
#[derive(Clone, Debug, Default)]
pub(crate) struct TurnNudgeTracker {
    read_counts_since_write: BTreeMap<String, usize>,
    consecutive_failures: usize,
    last_failed_target: Option<String>,
    consecutive_single_readonly: usize,
    last_repeat_read_step: BTreeMap<String, usize>,
    last_failure_nudge_step: Option<usize>,
    last_shell_bypass_step: BTreeMap<&'static str, usize>,
    last_serial_drip_step: Option<usize>,
    turn_llm_ms: u64,
    turn_tools_ms: u64,
    observed_steps: usize,
    pending_tail: Option<String>,
}

impl TurnNudgeTracker {
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(super) fn pending_tail(&self) -> Option<&str> {
        self.pending_tail.as_deref()
    }

    pub(super) fn take_pending_tail(&mut self) -> Option<String> {
        self.pending_tail.take()
    }

    /// Record a completed or failed step and compute an optional one-shot
    /// advisory nudge for the next model request.
    pub(super) fn observe_step(&mut self, obs: &StepObservation, libs: &Libraries) {
        // Every step replaces the previous one-shot tail so resolved issues vanish.
        self.pending_tail = None;
        self.observed_steps = self.observed_steps.saturating_add(1);
        self.turn_llm_ms = self.turn_llm_ms.saturating_add(obs.llm_ms);
        self.turn_tools_ms = self.turn_tools_ms.saturating_add(obs.tools_ms);

        // 1. Clear read counters for any paths modified on disk this step.
        for path in &obs.modified_paths {
            self.read_counts_since_write.remove(path);
        }

        // 2. Track consecutive failures (compile errors, runtime failures, or tool errors).
        let step_had_error = obs.failed || obs.calls.iter().any(|c| c.is_error);
        if step_had_error {
            self.consecutive_failures = self.consecutive_failures.saturating_add(1);
            if let Some(target) = obs
                .calls
                .iter()
                .rev()
                .find(|c| c.is_error)
                .and_then(|c| c.target.clone())
            {
                self.last_failed_target = Some(target);
            }
        } else {
            self.consecutive_failures = 0;
            self.last_failed_target = None;
        }

        // 3. Track consecutive single-call read-only steps ("serial dripping").
        if !step_had_error
            && obs.calls.len() == 1
            && obs.calls[0].is_read_only
        {
            self.consecutive_single_readonly = self.consecutive_single_readonly.saturating_add(1);
        } else {
            self.consecutive_single_readonly = 0;
        }

        // 4. Collect candidate nudges in priority order (capped at MAX_NUDGES_PER_STEP).
        let mut nudges: Vec<String> = Vec::new();

        // Probe A: Consecutive failures / retry loop
        if self.consecutive_failures >= 2
            && cooldown_ready(self.last_failure_nudge_step, obs.step, REPEAT_FAILURE_COOLDOWN)
        {
            self.last_failure_nudge_step = Some(obs.step);
            let target_part = self
                .last_failed_target
                .as_deref()
                .map(|t| format!(" (latest target: `{t}`)"))
                .unwrap_or_default();
            nudges.push(format!(
                "Last {} steps hit errors{target_part}. Before retrying the same approach, pause to verify exact line numbers/assumptions or switch to a cleaner method (e.g. `io.replace`, patching `globalThis.__lastFailedEdit.args`, or inspecting the root cause).",
                self.consecutive_failures
            ));
        }

        // Probe B: Shell bypass of an already-bound structured host library
        for call in &obs.calls {
            if nudges.len() >= MAX_NUDGES_PER_STEP {
                break;
            }
            if let Some(cmd) = &call.shell_cmd
                && let Some(bypass) = detect_shell_bypass(cmd, libs)
                && cooldown_ready(
                    self.last_shell_bypass_step.get(bypass.category).copied(),
                    obs.step,
                    SHELL_BYPASS_COOLDOWN,
                )
            {
                self.last_shell_bypass_step.insert(bypass.category, obs.step);
                nudges.push(format!(
                    "Shorter path available: `exec_command` ran `{}`, while `{}` is already bound in this VM. Prefer `{}` next time for cleaner handles and fewer round-trips.",
                    bypass.cmd_label, bypass.library, bypass.suggestion
                ));
            }
        }

        // Probe C: Repeated reads of the same unchanged file
        for call in &obs.calls {
            if !is_file_read_tool(&call.tool) || call.is_error {
                continue;
            }
            let Some(path) = &call.target else {
                continue;
            };
            let count = self
                .read_counts_since_write
                .entry(path.clone())
                .and_modify(|c| *c += 1)
                .or_insert(1);
            if *count >= 2
                && nudges.len() < MAX_NUDGES_PER_STEP
                && cooldown_ready(
                    self.last_repeat_read_step.get(path).copied(),
                    obs.step,
                    REPEAT_READ_COOLDOWN,
                )
            {
                self.last_repeat_read_step.insert(path.clone(), obs.step);
                nudges.push(format!(
                    "Repeated read of `{path}` ({count}x this turn with no edits in between): earlier `io.read` handles stay live in VM variables (`f.slice` / `f.grep`) — reuse them instead of re-reading."
                ));
            }
        }

        // Probe D: Serial single-call read-only dripping
        if self.consecutive_single_readonly >= 3
            && nudges.len() < MAX_NUDGES_PER_STEP
            && cooldown_ready(self.last_serial_drip_step, obs.step, SERIAL_DRIP_COOLDOWN)
        {
            self.last_serial_drip_step = Some(obs.step);
            nudges.push(format!(
                "Last {} steps each ran a single read-only call. If you already know the next few targets, batch them in one multi-line `run_js` script with `.promises` + `Promise.all`.",
                self.consecutive_single_readonly
            ));
        }

        // Probe E: Long-step "look up" checkpoint reflection (with factual elapsed breakdown)
        if is_checkpoint_step(obs.step) && nudges.len() < MAX_NUDGES_PER_STEP {
            let total_ms = self.turn_llm_ms.saturating_add(self.turn_tools_ms);
            let timing_ctx = if total_ms > 0 {
                format!(
                    " (turn {}: llm {} across {} steps, tools {})",
                    format_duration_compact(total_ms),
                    format_duration_compact(self.turn_llm_ms),
                    self.observed_steps,
                    format_duration_compact(self.turn_tools_ms),
                )
            } else {
                String::new()
            };
            nudges.push(format!(
                "Step {} checkpoint{timing_ctx}: before running the next step, take a brief beat to confirm what still remains for the user's goal and whether a more direct verification or delivery path exists.",
                obs.step
            ));
        }

        if !nudges.is_empty() {
            let mut block = String::from("[Runtime Self-Check — Advisory]");
            for item in nudges {
                block.push_str("\n- ");
                block.push_str(&item);
            }
            tracing::debug!(step = obs.step, nudge = %block, "runtime self-check nudge armed");
            self.pending_tail = Some(block);
        }
    }
}

pub(super) fn format_duration_compact(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        let mins = ms / 60_000;
        let secs = ((ms % 60_000) as f64 / 1000.0).round() as u64;
        if secs == 60 {
            format!("{}m0s", mins + 1)
        } else {
            format!("{mins}m{secs}s")
        }
    }
}

fn cooldown_ready(last: Option<usize>, current_step: usize, cooldown: usize) -> bool {
    match last {
        None => true,
        Some(prev) => current_step >= prev.saturating_add(cooldown),
    }
}

fn is_checkpoint_step(step: usize) -> bool {
    matches!(step, 8 | 14 | 22) || (step >= 30 && (step - 30).is_multiple_of(10))
}

fn is_file_read_tool(tool: &str) -> bool {
    matches!(tool, "read_file" | "read_file_lines" | "read_file_chunk")
}

fn is_readonly_probe_tool(tool: &str) -> bool {
    matches!(
        tool,
        "read_file"
            | "read_file_lines"
            | "read_file_chunk"
            | "list_dir"
            | "search_text"
            | "stat_paths"
            | "workspace_info"
            | "git_status"
            | "git_diff"
            | "git_log"
            | "git_blame"
            | "sys_disk_space"
            | "sys_which"
            | "sys_listening_ports"
            | "sys_processes"
            | "sys_host_status"
    )
}

pub(super) fn normalize_target_path(raw: &str) -> String {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix(r"\\?\")
        .or_else(|| trimmed.strip_prefix("//?/"))
        .unwrap_or(trimmed);
    let mut normalized = stripped.replace('\\', "/");
    while let Some(rest) = normalized.strip_prefix("./") {
        normalized = rest.to_owned();
    }
    // Normalize Windows drive-letter casing (`c:/foo` -> `C:/foo`) for cross-platform parity.
    let bytes = normalized.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let upper = (bytes[0] as char).to_ascii_uppercase();
        normalized.replace_range(0..1, &upper.to_string());
    }
    normalized
}

fn extract_target(tool: &str, args: &Value) -> Option<String> {
    if let Some(path) = args.get("path").and_then(Value::as_str)
        && !path.trim().is_empty()
    {
        return Some(normalize_target_path(path));
    }
    if tool == "apply_edits"
        && let Some(first) = args
            .get("files")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|f| f.get("path"))
            .and_then(Value::as_str)
    {
        return Some(normalize_target_path(first));
    }
    if tool == "exec_command"
        && let Some(cmd) = args
            .get("cmd")
            .or_else(|| args.get("command"))
            .and_then(Value::as_str)
    {
        let first_line = cmd.lines().next().unwrap_or(cmd).trim();
        let truncated: String = first_line.chars().take(48).collect();
        if !truncated.is_empty() {
            return Some(truncated);
        }
    }
    None
}

fn collect_modified_paths(tool: &str, args: &Value, out: &mut Vec<String>) {
    match tool {
        "edit_file" | "write_file" | "replace_range" | "delete_file" => {
            if let Some(path) = args.get("path").and_then(Value::as_str) {
                out.push(normalize_target_path(path));
            }
        }
        "rename_path" => {
            for key in ["from", "to", "old_path", "new_path"] {
                if let Some(path) = args.get(key).and_then(Value::as_str) {
                    out.push(normalize_target_path(path));
                }
            }
        }
        "apply_edits" => {
            if let Some(files) = args.get("files").and_then(Value::as_array) {
                for file in files {
                    if let Some(path) = file.get("path").and_then(Value::as_str) {
                        out.push(normalize_target_path(path));
                    }
                }
            }
        }
        _ => {}
    }
}

struct ShellBypass {
    category: &'static str,
    cmd_label: String,
    library: &'static str,
    suggestion: &'static str,
}

fn detect_shell_bypass(cmd: &str, libs: &Libraries) -> Option<ShellBypass> {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Skip leading `ENV=val` assignments to find the actual leading command.
    let mut tokens = trimmed.split_whitespace().peekable();
    while let Some(tok) = tokens.peek() {
        if tok.contains('=') && !tok.starts_with('-') && !tok.starts_with('=') {
            tokens.next();
        } else {
            break;
        }
    }
    let head_raw = tokens.next()?;
    let head = head_raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(head_raw)
        .strip_suffix(".exe")
        .unwrap_or(head_raw.rsplit(['/', '\\']).next().unwrap_or(head_raw))
        .to_ascii_lowercase();

    // Never flag legitimate build/test/runtime commands that happen to pipe into grep/tail.
    if matches!(
        head.as_str(),
        "cargo"
            | "npm"
            | "pnpm"
            | "yarn"
            | "npx"
            | "pytest"
            | "go"
            | "python"
            | "python3"
            | "node"
            | "rustc"
            | "make"
            | "cmake"
            | "mvn"
            | "gradle"
            | "dotnet"
    ) {
        return None;
    }

    match head.as_str() {
        "grep" | "rg" | "egrep" | "fgrep" if libs.contains_key("io") => Some(ShellBypass {
            category: "io_search",
            cmd_label: head,
            library: "io.*",
            suggestion: "io.search / f.grep",
        }),
        "cat" | "head" | "tail" | "find" | "ls"
            if libs.contains_key("io") && !trimmed.contains('>') =>
        {
            Some(ShellBypass {
                category: "io_read",
                cmd_label: head,
                library: "io.*",
                suggestion: "io.read / f.slice / io.list",
            })
        }
        "git" if libs.contains_key("git") => {
            let sub = tokens.next().map(str::to_ascii_lowercase)?;
            if matches!(sub.as_str(), "status" | "diff" | "log" | "blame") {
                Some(ShellBypass {
                    category: "git",
                    cmd_label: format!("git {sub}"),
                    library: "git.*",
                    suggestion: "git.status / git.diff / git.log / git.blame",
                })
            } else {
                None
            }
        }
        "ssh" | "scp" | "sftp" if libs.contains_key("ssh") => Some(ShellBypass {
            category: "ssh",
            cmd_label: head,
            library: "ssh.*",
            suggestion: "ssh.exec / ssh.read_file / ssh.upload",
        }),
        "mysql" | "psql" | "sqlite3" if libs.contains_key("db") => Some(ShellBypass {
            category: "db",
            cmd_label: head,
            library: "db.*",
            suggestion: "db.query / db.inspect_schema / db.focus_view",
        }),
        "df" | "which" | "where" | "ss" | "lsof" | "ps" if libs.contains_key("sys") => {
            Some(ShellBypass {
                category: "sys",
                cmd_label: head,
                library: "sys.*",
                suggestion: "sys.disk_space / sys.which / sys.listening_ports / sys.processes",
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::agent_program::libraries;
    use serde_json::json;

    #[test]
    fn happy_path_produces_zero_nudges() {
        let libs = libraries::builtin();
        let mut tracker = TurnNudgeTracker::default();
        let mut obs = StepObservation::new(1);
        obs.record_tool_call("read_file", &json!({"path": "src/main.rs"}), false);
        obs.record_tool_call("read_file", &json!({"path": "src/lib.rs"}), false);
        tracker.observe_step(&obs, &libs);
        assert!(tracker.pending_tail().is_none());
    }

    #[test]
    fn repeat_read_detects_cross_platform_paths_and_resets_after_edit() {
        let libs = libraries::builtin();
        let mut tracker = TurnNudgeTracker::default();

        // Step 1: read `src/main.rs`
        let mut s1 = StepObservation::new(1);
        s1.record_tool_call("read_file", &json!({"path": "src/main.rs"}), false);
        tracker.observe_step(&s1, &libs);
        assert!(tracker.pending_tail().is_none());

        // Step 2: re-read same path via Windows-style backslash & `./` prefix
        let mut s2 = StepObservation::new(2);
        s2.record_tool_call("read_file", &json!({"path": ".\\src\\main.rs"}), false);
        tracker.observe_step(&s2, &libs);
        let tail = tracker.pending_tail().expect("repeat read should trigger");
        assert!(tail.contains("[Runtime Self-Check — Advisory]"));
        assert!(tail.contains("Repeated read of `src/main.rs`"));

        // Step 3: edit the file -> resets read counter and clears previous nudge
        let mut s3 = StepObservation::new(3);
        s3.record_tool_call("edit_file", &json!({"path": "src/main.rs"}), false);
        tracker.observe_step(&s3, &libs);
        assert!(tracker.pending_tail().is_none());

        // Step 4: reading once after edit should NOT trigger repeat read
        let mut s4 = StepObservation::new(4);
        s4.record_tool_call("read_file", &json!({"path": "src/main.rs"}), false);
        tracker.observe_step(&s4, &libs);
        assert!(tracker.pending_tail().is_none());
    }

    #[test]
    fn consecutive_failures_and_cooldown_work_cleanly() {
        let libs = libraries::builtin();
        let mut tracker = TurnNudgeTracker::default();

        let mut s1 = StepObservation::new(1);
        s1.record_tool_call("edit_file", &json!({"path": "src/a.rs"}), true);
        tracker.observe_step(&s1, &libs);
        assert!(tracker.pending_tail().is_none());

        let mut s2 = StepObservation::new(2);
        s2.record_tool_call("edit_file", &json!({"path": "src/a.rs"}), true);
        tracker.observe_step(&s2, &libs);
        let tail = tracker.pending_tail().expect("2nd failure should nudge");
        assert!(tail.contains("Last 2 steps hit errors"));
        assert!(tail.contains("src/a.rs"));

        // Step 3: still within 2-step cooldown -> suppressed
        let mut s3 = StepObservation::new(3);
        s3.failed = true;
        tracker.observe_step(&s3, &libs);
        assert!(tracker.pending_tail().is_none());

        // Step 4: cooldown elapsed -> fires again
        let mut s4 = StepObservation::new(4);
        s4.failed = true;
        tracker.observe_step(&s4, &libs);
        assert!(
            tracker
                .pending_tail()
                .is_some_and(|t| t.contains("Last 4 steps hit errors"))
        );

        // Step 5: success resets counter and clears pending nudge
        let s5 = StepObservation::new(5);
        tracker.observe_step(&s5, &libs);
        assert!(tracker.pending_tail().is_none());
    }

    #[test]
    fn shell_bypass_flags_grep_and_git_status_but_ignores_cargo_pipes() {
        let libs = libraries::builtin();
        let mut tracker = TurnNudgeTracker::default();

        // Legitimate cargo test piped to grep must NOT trigger
        let mut s1 = StepObservation::new(1);
        s1.record_tool_call(
            "exec_command",
            &json!({"cmd": "cargo test --bin app | grep FAILED"}),
            false,
        );
        tracker.observe_step(&s1, &libs);
        assert!(tracker.pending_tail().is_none());

        // Direct `rg` bypasses loaded `io.*`
        let mut s2 = StepObservation::new(2);
        s2.record_tool_call("exec_command", &json!({"cmd": "rg TODO src/"}), false);
        tracker.observe_step(&s2, &libs);
        let tail = tracker.pending_tail().expect("rg bypass should nudge");
        assert!(tail.contains("`rg`"));
        assert!(tail.contains("io.search"));

        // Direct `git status` bypasses loaded `git.*`
        let mut s3 = StepObservation::new(3);
        s3.record_tool_call("exec_command", &json!({"cmd": "git status -s"}), false);
        tracker.observe_step(&s3, &libs);
        let tail3 = tracker.pending_tail().expect("git status bypass should nudge");
        assert!(tail3.contains("`git status`"));
        assert!(tail3.contains("git.status"));
    }

    #[test]
    fn serial_drip_and_checkpoint_fire_at_expected_thresholds() {
        let libs = libraries::builtin();
        let mut tracker = TurnNudgeTracker::default();

        for step in 1..=3 {
            let mut obs = StepObservation::new(step);
            obs.record_tool_call(
                "read_file",
                &json!({"path": format!("src/file_{step}.rs")}),
                false,
            );
            tracker.observe_step(&obs, &libs);
            if step < 3 {
                assert!(tracker.pending_tail().is_none());
            } else {
                let tail = tracker.pending_tail().expect("3rd serial read should nudge");
                assert!(tail.contains("Last 3 steps each ran a single read-only call"));
            }
        }

        // Checkpoint at step 8
        let s8 = StepObservation::new(8);
        tracker.observe_step(&s8, &libs);
        assert!(
            tracker
                .pending_tail()
                .is_some_and(|t| t.contains("Step 8 checkpoint"))
        );
    }

    #[test]
    fn normalize_target_path_handles_windows_verbatim_and_drive_case() {
        assert_eq!(
            normalize_target_path(r"\\?\c:\Users\Dev\src\main.rs"),
            "C:/Users/Dev/src/main.rs"
        );
        assert_eq!(normalize_target_path("./src\\app\\mod.rs"), "src/app/mod.rs");
    }

    #[test]
    fn timing_footer_and_checkpoint_report_neutral_factual_breakdown() {
        let libs = libraries::builtin();
        let mut tracker = TurnNudgeTracker::default();

        // Fast tools (< 1s) omit `slowest`
        let mut s1 = StepObservation::new(1);
        s1.llm_ms = 3_400;
        s1.tools_ms = 45;
        s1.record_slowest("read_file", 12);
        assert_eq!(
            s1.format_timing_footer(3_445),
            "// [timing: step 1 = 3.4s (llm 3.4s, tools 45ms) | turn 3.4s]"
        );

        // Slow tool (>= 1s) surfaces `slowest` neutrally
        let mut s2 = StepObservation::new(2);
        s2.llm_ms = 2_800;
        s2.tools_ms = 21_500;
        s2.record_slowest("exec_command", 21_400);
        assert_eq!(
            s2.format_timing_footer(27_745),
            "// [timing: step 2 = 24.3s (llm 2.8s, tools 21.5s; slowest: exec_command 21.4s) | turn 27.7s]"
        );

        // Cumulative breakdown appears neutrally at step 8 checkpoint
        tracker.observe_step(&s1, &libs);
        tracker.observe_step(&s2, &libs);
        let mut s8 = StepObservation::new(8);
        s8.llm_ms = 4_000;
        s8.tools_ms = 200;
        tracker.observe_step(&s8, &libs);
        let tail = tracker.pending_tail().expect("step 8 checkpoint should fire");
        assert!(tail.contains("Step 8 checkpoint (turn 31.9s: llm 10.2s across 3 steps, tools 21.7s)"));
    }
}
