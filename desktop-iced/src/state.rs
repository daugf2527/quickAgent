//! Central Elm-architecture state, `Message` definitions, 60+ tool title mappings,
//! and O(1) fingerprinted transcript projection for `quickagent-iced`.

use crate::kernel::*;
use crate::theme::PaperTone;
use crate::tool_format::{ToolDisplayMeta, classify_tool};
use crate::workspace_columns::{COLLAPSED_WIDTH, MIN_CENTER_LAYOUT, MIN_COMPANION_WIDTH, MIN_INSPECTOR_WIDTH, WorkspaceColumns};
use iced::widget::text_editor;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Exact React `CodexDock.tsx` 6 top-level workspace tabs (Daily Report lives inside Plugins/Workbench).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveDock {
    Home,
    Workbench,
    Git,
    Ssh,
    Office,
    Plugins,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarMode {
    Code,
    Chat,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowMenuTarget {
    Session(String),
    Project(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameTarget {
    Session(String),
    Project(String),
}

#[derive(Debug, Clone)]
pub struct RenameDialogState {
    pub target: RenameTarget,
    pub title: String,
    pub draft: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatSubView {
    Transcript,
    Flow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorTab {
    Preview,
    Changes,
    Observer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PermissionTarget {
    Main,
    CodeChat,
}

pub const DEFAULT_PERMISSION_MODE: &str = "ask";

pub fn known_permission_mode(mode: &str) -> bool {
    matches!(mode, "ask" | "read_only" | "workspace_write" | "auto_review" | "full_access")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelPickerTarget {
    Main,
    CodeChat,
    Observer,
}

#[derive(Debug, Clone, Default)]
pub struct ModelPickerPopoverState {
    pub target: Option<ModelPickerTarget>,
    /// Currently focused `(provider_id, model_id)` in the floating picker so its
    /// exact supported reasoning effort levels render in the attached right sub-card.
    pub focused_model: Option<(String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtIntensity {
    Subtle,
    Balanced,
    Vivid,
}

impl ArtIntensity {
    pub fn next(self) -> Self {
        match self {
            ArtIntensity::Subtle => ArtIntensity::Balanced,
            ArtIntensity::Balanced => ArtIntensity::Vivid,
            ArtIntensity::Vivid => ArtIntensity::Subtle,
        }
    }

    pub fn opacity(self, dark: bool) -> f32 {
        match (self, dark) {
            (ArtIntensity::Subtle, false) => 0.06,
            (ArtIntensity::Balanced, false) => 0.11,
            (ArtIntensity::Vivid, false) => 0.19,
            (ArtIntensity::Subtle, true) => 0.06,
            (ArtIntensity::Balanced, true) => 0.11,
            (ArtIntensity::Vivid, true) => 0.18,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ArtIntensity::Subtle => "浓度: 极浅",
            ArtIntensity::Balanced => "浓度: 轻印",
            ArtIntensity::Vivid => "浓度: 清晰",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StampLayout {
    DiagonalCorners,
    SingleCorner,
    StationeryScatter,
}

impl StampLayout {
    pub fn next(self) -> Self {
        match self {
            StampLayout::DiagonalCorners => StampLayout::SingleCorner,
            StampLayout::SingleCorner => StampLayout::StationeryScatter,
            StampLayout::StationeryScatter => StampLayout::DiagonalCorners,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            StampLayout::DiagonalCorners => "印花: 对角Logo",
            StampLayout::SingleCorner => "印花: 单枚Logo",
            StampLayout::StationeryScatter => "印花: 稀疏暗纹",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkbenchMode {
    Flows,
    #[default]
    Blueprint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SkillCodeTab {
    #[default]
    Original,
    Draft,
    Diff,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlueprintTab {
    Canvas,
    Modules,
    Playbooks,
    Inbox,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlueprintInspectorMode {
    #[default]
    Entities,
    EditEntity,
    Edges,
    Impact,
    Invariants,
    Scope,
    Distill,
    Playbook,
    ModuleCode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitTab {
    ChangesAndCommits,
    Files,
    BranchesAndStash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DailyReportTab {
    Compose,
    Guide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SshTab {
    Terminal,
    Sftp,
    AiStreams,
    Overview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Models,
    SpecialModels,
    PluginsAndMcp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryTab {
    All,
    Images,
    Files,
    Dates,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryScope {
    Session,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModalKind {
    Settings,
    History,
    Workspace,
    ShellSetup,
}

#[derive(Debug, Clone)]
pub struct ConfirmDialogState {
    pub title: String,
    pub body: String,
    pub confirm_label: String,
    pub action: ConfirmAction,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum ConfirmAction {
    DeleteSession(String),
    RemoveProject(String),
    DeleteSshServer(String),
    DeleteSshSftp(String, String),
    DeleteBlueprintGraph(String),
    DeleteBlueprintPlaybook(String),
    DeleteBlueprintEntity(String),
    DeleteBlueprintModule(String),
    RemoveSkillPackage(String),
    UndoTurnChanges(String, usize),
}

#[derive(Debug, Clone)]
pub struct ToastNotice {
    pub id: u64,
    pub text: String,
    pub is_error: bool,
}

// =========================================================================
// TRANSCRIPT PROJECTION (O(1) FINGERPRINT-CACHED)
// =========================================================================

#[derive(Debug, Clone, serde::Deserialize)]
pub struct UserQuestion {
    pub question: String,
    pub options: Vec<QuestionOption>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct QuestionOption {
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub recommended: bool,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum TranscriptBlock {
    User {
        seq: i64,
        turn: usize,
        text: String,
        studio_badge: Option<String>,
        attachments: Vec<UserAttachmentInfo>,
        interjection: bool,
    },
    Assistant {
        seq: i64,
        turn: usize,
        text: String,
        reasoning: String,
        streaming: bool,
        question: Option<UserQuestion>,
    },
    Tool {
        seq: i64,
        call_id: String,
        name: String,
        meta: ToolDisplayMeta,
        status: String,
        args_val: Value,
        result_val: Value,
        full_args: String,
        full_result: String,
        result_preview: String,
    },
    Subagent {
        seq: i64,
        task_id: String,
        title: String,
        status: String,
        summary: String,
    },
    ObserverCard {
        seq: i64,
        title: String,
        reason: String,
        severity: String,
    },
    TurnError {
        seq: i64,
        message: String,
        interrupted: bool,
    },
}

impl TranscriptBlock {
    pub fn seq(&self) -> i64 {
        match self {
            Self::User { seq, .. } | Self::Assistant { seq, .. } | Self::Tool { seq, .. }
            | Self::Subagent { seq, .. } | Self::ObserverCard { seq, .. } | Self::TurnError { seq, .. } => *seq,
        }
    }
}

#[cfg(test)]
mod chat_history_tests {
    use super::*;

    #[test]
    fn pages_begin_at_complete_turns_even_after_a_tool_heavy_turn() {
        let mut blocks = Vec::new();
        for turn in 1..=30 {
            blocks.push(TranscriptBlock::User {
                seq: turn as i64, turn, text: "question".into(), studio_badge: None,
                attachments: Vec::new(), interjection: false,
            });
            let steps = if turn == 30 { 96 } else { 11 };
            for _ in 0..steps {
                blocks.push(TranscriptBlock::Assistant {
                    seq: turn as i64, turn, text: "reply".into(), reasoning: String::new(), streaming: false, question: None,
                });
            }
        }
        let start = earlier_chat_start(&blocks, blocks.len(), 80);
        let earlier = earlier_chat_start(&blocks, start, 0);
        assert!(matches!(blocks[start], TranscriptBlock::User { turn: 23, .. }));
        assert!(matches!(blocks[earlier], TranscriptBlock::User { turn: 15, .. }));
        assert_eq!(earlier_chat_start(&blocks, 24, 0), 0);
    }
}

/// Keep complete user turns. The initial view additionally has a minimum block count;
/// subsequent pages only add a fixed number of turns, avoiding a large layout burst.
pub fn earlier_chat_start(blocks: &[TranscriptBlock], end: usize, min_blocks: usize) -> usize {
    let mut turns = 0;
    for (index, block) in blocks[..end].iter().enumerate().rev() {
        if matches!(block, TranscriptBlock::User { interjection: false, .. }) {
            turns += 1;
            if turns >= 8 && end - index >= min_blocks {
                return index;
            }
        }
    }
    0
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max).collect();
        out.push('…');
        out
    }
}

fn parse_json_payload(v: Option<&Value>) -> Value {
    match v {
        None | Some(Value::Null) => Value::Null,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if (trimmed.starts_with('{') && trimmed.ends_with('}'))
                || (trimmed.starts_with('[') && trimmed.ends_with(']'))
            {
                serde_json::from_str::<Value>(trimmed).unwrap_or_else(|_| Value::String(s.clone()))
            } else {
                Value::String(s.clone())
            }
        }
        Some(other) => other.clone(),
    }
}

fn stringify_payload(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    }
}

/// Project raw `AgentEventItem` stream into display-ready `TranscriptBlock`s
/// (supports streaming `assistant/delta`, reasoning, tool call+result pairing,
/// subagents, interjections, observer cards, and turn errors).
pub fn build_transcript_blocks(events: &[AgentEventItem]) -> Vec<TranscriptBlock> {
    let mut blocks = Vec::new();
    extend_transcript(&mut blocks, &mut TranscriptCursor::default(), events);
    blocks
}

#[derive(Default)]
pub struct TranscriptCursor {
    tool_indices: HashMap<String, usize>,
    turn: usize,
}

fn extend_transcript(
    blocks: &mut Vec<TranscriptBlock>,
    cursor: &mut TranscriptCursor,
    events: &[AgentEventItem],
) {
    let tool_index_by_call = &mut cursor.tool_indices;
    let mut turn = cursor.turn;
    for ev in events {
        let et = ev.event_type.as_str();
        match et {
            "turn/start" => {
                turn += 1;
            }
            "user" | "user/message" | "user/interjection" => {
                let is_interj = et == "user/interjection";
                if !is_interj && turn == 0 {
                    turn = 1;
                }
                let raw = {
                    let from_msg = ev.message_text();
                    if !from_msg.trim().is_empty() {
                        from_msg
                    } else {
                        ev.data
                            .get("text")
                            .or_else(|| ev.data.get("prompt"))
                            .or_else(|| ev.data.get("content"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string()
                    }
                };
                let (studio_ctx, clean) = split_studio_view_context(&raw);
                let studio_badge = studio_ctx.map(|c| {
                    if !c.label.is_empty() {
                        c.label
                    } else {
                        truncate_chars(&c.text, 48)
                    }
                });
                let mut attachments = extract_user_attachments(ev);
                let clean = if attachments.is_empty() {
                    let (text, legacy) = split_legacy_user_attachments(clean);
                    attachments = legacy;
                    text
                } else {
                    clean
                };
                if !clean.trim().is_empty() || !attachments.is_empty() {
                    blocks.push(TranscriptBlock::User {
                        seq: ev.seq,
                        turn,
                        text: clean,
                        studio_badge,
                        attachments,
                        interjection: is_interj,
                    });
                }
            }
            "assistant/delta" | "assistant/reasoning" | "reasoning/delta" => {
                let is_reasoning = et != "assistant/delta"
                    || ev.data.get("channel").and_then(|v| v.as_str()) == Some("reasoning")
                    || ev.data.get("reasoning").is_some()
                    || ev.data.get("reasoning_delta").is_some();
                let delta = ev
                    .data
                    .get("delta")
                    .or_else(|| ev.data.get("text"))
                    .or_else(|| ev.data.get("reasoning"))
                    .or_else(|| ev.data.get("reasoning_delta"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if delta.is_empty() {
                    continue;
                }
                if let Some(TranscriptBlock::Assistant {
                    text,
                    reasoning,
                    streaming,
                    ..
                }) = blocks.last_mut()
                {
                    if *streaming {
                        if is_reasoning {
                            reasoning.push_str(delta);
                        } else {
                            text.push_str(delta);
                        }
                        continue;
                    }
                }
                blocks.push(TranscriptBlock::Assistant {
                    seq: ev.seq,
                    turn,
                    text: if is_reasoning {
                        String::new()
                    } else {
                        delta.to_string()
                    },
                    reasoning: if is_reasoning {
                        delta.to_string()
                    } else {
                        String::new()
                    },
                    streaming: true,
                    question: None,
                });
            }
            "assistant" | "assistant/message" => {
                let question: Option<UserQuestion> = serde_json::from_value(ev.data["user_question"].clone()).ok()
                    .filter(|question: &UserQuestion| !question.options.is_empty());
                let msg = ev.message_text();
                let mut reason = String::new();
                if let Some(parts) = ev.data["message"]["content"].as_array() {
                    for part in parts {
                        if matches!(part["type"].as_str(), Some("reasoning" | "thinking")) {
                            if let Some(r) = part["text"].as_str() {
                                if !reason.is_empty() {
                                    reason.push('\n');
                                }
                                reason.push_str(r);
                            }
                        }
                    }
                }
                if reason.is_empty() {
                    if let Some(r) = ev
                        .data
                        .get("reasoning")
                        .and_then(|v| v.as_str())
                        .or_else(|| ev.data["message"]["reasoning_content"].as_str())
                    {
                        reason = r.to_string();
                    }
                }
                // Replace preceding streaming bubble if present
                if let Some(TranscriptBlock::Assistant {
                    text,
                    reasoning,
                    streaming,
                    seq,
                    question: current_question,
                    ..
                }) = blocks.last_mut()
                {
                    if *streaming {
                        if !msg.is_empty() {
                            *text = msg;
                        }
                        if !reason.is_empty() {
                            *reasoning = reason;
                        }
                        *streaming = false;
                        *seq = ev.seq;
                        *current_question = question;
                        continue;
                    }
                }
                if !msg.trim().is_empty() || !reason.trim().is_empty() {
                    blocks.push(TranscriptBlock::Assistant {
                        seq: ev.seq,
                        turn,
                        text: msg,
                        reasoning: reason,
                        streaming: false,
                        question,
                    });
                }
            }
            "tool/call" | "tool_call" | "call/start" => {
                let call_id = ev
                    .data
                    .get("callId")
                    .or_else(|| ev.data.get("call_id"))
                    .or_else(|| ev.data.get("id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let name = ev
                    .data
                    .get("name")
                    .or_else(|| ev.data.get("tool"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("tool")
                    .to_string();
                let args_val = parse_json_payload(
                    ev.data
                        .get("input")
                        .or_else(|| ev.data.get("arguments"))
                        .or_else(|| ev.data.get("args")),
                );
                let full_args = stringify_payload(&args_val);
                let meta = classify_tool(&name, &args_val, &Value::Null, "running", None);
                let idx = blocks.len();
                blocks.push(TranscriptBlock::Tool {
                    seq: ev.seq,
                    call_id: call_id.clone(),
                    name,
                    meta,
                    status: "running".into(),
                    args_val,
                    result_val: Value::Null,
                    full_args,
                    full_result: String::new(),
                    result_preview: String::new(),
                });
                if !call_id.is_empty() {
                    tool_index_by_call.insert(call_id, idx);
                }
            }
            "tool/result" | "tool_result" | "call/end" => {
                let call_id = ev
                    .data
                    .get("message")
                    .and_then(|m| {
                        m.get("source")
                            .and_then(|s| s.get("callId").or_else(|| s.get("call_id")))
                            .or_else(|| m.get("toolCallId"))
                            .or_else(|| m.get("tool_call_id"))
                    })
                    .or_else(|| ev.data.get("callId"))
                    .or_else(|| ev.data.get("call_id"))
                    .or_else(|| ev.data.get("id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let is_err = ev
                    .data
                    .get("message")
                    .and_then(|m| m.get("isError").or_else(|| m.get("is_error")))
                    .and_then(|v| v.as_bool())
                    == Some(true)
                    || ev.data.get("error").is_some()
                    || ev.data.get("isError").and_then(|v| v.as_bool()) == Some(true)
                    || ev.data.get("is_error").and_then(|v| v.as_bool()) == Some(true)
                    || ev.data.get("ok").and_then(|v| v.as_bool()) == Some(false);
                let msg_text = ev.message_text();
                let raw_result_opt = ev
                    .data
                    .get("output")
                    .or_else(|| ev.data.get("result"))
                    .or_else(|| ev.data.get("content"))
                    .or_else(|| ev.data.get("meta").and_then(|m| m.get("result")))
                    .or_else(|| ev.data.get("summary"))
                    .or_else(|| ev.data.get("error"));
                let result_val = if !msg_text.trim().is_empty() {
                    let t = msg_text.trim();
                    if (t.starts_with('{') && t.ends_with('}'))
                        || (t.starts_with('[') && t.ends_with(']'))
                    {
                        serde_json::from_str::<Value>(t)
                            .unwrap_or_else(|_| Value::String(msg_text.clone()))
                    } else {
                        Value::String(msg_text.clone())
                    }
                } else {
                    parse_json_payload(raw_result_opt)
                };
                let duration_ms = ev
                    .data
                    .get("meta")
                    .and_then(|m| m.get("durationMs").or_else(|| m.get("duration_ms")))
                    .or_else(|| ev.data.get("durationMs"))
                    .or_else(|| ev.data.get("duration_ms"))
                    .and_then(|v| v.as_u64());
                let full_result = stringify_payload(&result_val);
                let result_preview = truncate_chars(&full_result, 420);
                if let Some(&idx) = tool_index_by_call.get(&call_id) {
                    if let Some(TranscriptBlock::Tool {
                        name,
                        meta,
                        status,
                        args_val,
                        result_val: rv,
                        result_preview: rp,
                        full_result: fr,
                        ..
                    }) = blocks.get_mut(idx)
                    {
                        let is_ask_user_pause = matches!(name.as_str(), "ask_user" | "request_input")
                            && result_val.get("code").and_then(|v| v.as_str()) == Some("NEEDS_USER");
                        let new_status = if is_err && !is_ask_user_pause { "error" } else { "done" };
                        *status = new_status.into();
                        *meta = classify_tool(name, args_val, &result_val, new_status, duration_ms);
                        *rv = result_val;
                        *rp = result_preview;
                        *fr = full_result;
                        continue;
                    }
                }
            }
            "subagent/start" | "subagent/end" | "subagent/spawn" => {
                let task_id = ev
                    .data
                    .get("agent_id")
                    .or_else(|| ev.data.get("taskId"))
                    .or_else(|| ev.data.get("task_id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let title = ev
                    .data
                    .get("name")
                    .or_else(|| ev.data.get("title"))
                    .or_else(|| ev.data.get("role"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("子代理任务")
                    .to_string();
                let status = if et == "subagent/end" {
                    "done"
                } else {
                    "running"
                }
                .to_string();
                let summary = ev
                    .data
                    .get("report")
                    .or_else(|| ev.data.get("summary"))
                    .or_else(|| ev.data.get("prompt"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                blocks.push(TranscriptBlock::Subagent {
                    seq: ev.seq,
                    task_id,
                    title,
                    status,
                    summary: truncate_chars(&summary, 200),
                });
            }
            "observer/review"
            | "observer/suggestion"
            | "observer/plan_review"
            | "observer/progress_review"
            | "observer/retrospective" => {
                let default_title = match et {
                    "observer/plan_review" => "观察者 · 计划评审",
                    "observer/progress_review" => "观察者 · 进度巡检",
                    "observer/retrospective" => "观察者 · 回合复盘",
                    _ => "观察者复盘建议",
                };
                let title = ev
                    .data
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or(default_title)
                    .to_string();
                let reason = ev
                    .data
                    .get("summary")
                    .or_else(|| ev.data.get("reason"))
                    .or_else(|| ev.data.get("verdict"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let severity = ev
                    .data
                    .get("severity")
                    .and_then(|v| v.as_str())
                    .unwrap_or("info")
                    .to_string();
                blocks.push(TranscriptBlock::ObserverCard {
                    seq: ev.seq,
                    title,
                    reason,
                    severity,
                });
            }
            "turn/end" | "task/error" | "error" => {
                if let Some(TranscriptBlock::Assistant { streaming, .. }) = blocks.last_mut() {
                    *streaming = false;
                }
                for blk in blocks.iter_mut() {
                    if let TranscriptBlock::Tool {
                        name,
                        meta,
                        status,
                        args_val,
                        result_val,
                        ..
                    } = blk
                    {
                        if status == "running" {
                            *status = "done".into();
                            *meta = classify_tool(name, args_val, result_val, "done", None);
                        }
                    }
                }
                let err = ev
                    .data
                    .get("error")
                    .or_else(|| ev.data.get("message"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let interrupted = ev
                    .data
                    .get("interrupted")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                    || ev.data.get("reason").and_then(|v| v.as_str()) == Some("interrupted");
                if !err.is_empty() || interrupted {
                    blocks.push(TranscriptBlock::TurnError {
                        seq: ev.seq,
                        message: if err.is_empty() {
                            "本轮对话已中断".into()
                        } else {
                            err.to_string()
                        },
                        interrupted,
                    });
                }
            }
            _ => {}
        }
    }

    cursor.turn = turn;
}

// =========================================================================
// MESSAGES
// =========================================================================

#[derive(Clone, Copy, Debug)]
pub enum QueueAction {
    Edit(usize),
    Send(usize),
    Delete(usize),
    Toggle,
}

#[derive(Debug, Clone)]
pub enum Message {
    // Kernel bootstrap & sync
    KernelConnected(Result<Arc<KernelClient>, String>),
    BootstrapLoaded {
        info: Option<ServerInfo>,
        settings: Option<SettingsSummary>,
        projects: Vec<ProjectItem>,
        tasks: Vec<TaskItem>,
        slash_commands: Vec<(String, String)>,
        plugins: Option<PluginsInventory>,
    },
    RefreshTick,
    TasksRefreshed(Vec<TaskItem>),
    ProjectsRefreshed(Vec<ProjectItem>),

    // Display & Master Theme controls
    WindowRescaled(f32),
    WindowResized(f32, f32),
    HoverResizer(Option<ResizeSide>),
    StartResize(ResizeSide),
    ResizeDragMove(f32),
    EndResize,
    ResetPanelWidth(ResizeSide),
    ToggleTheme,
    SetTone(PaperTone),
    CycleArtIntensity,
    CycleStampLayout,
    ToggleVeinedLogo,

    // Sidebar React-aligned controls
    ToggleSidebarCollapsed,
    ToggleSidebarSearch,
    SetSidebarMode(SidebarMode),
    HoverSidebarRow(Option<RowMenuTarget>),
    ToggleRowMenu(Option<RowMenuTarget>),
    OpenRenameDialog(RenameTarget, String),
    RenameDraftChanged(String),
    SubmitRenameDialog,
    CloseRenameDialog,
    RenameDone(Result<String, String>),

    // Dev visual self-verification screenshot hook (only when QUICKAGENT_SHOT_OUT is set)
    TriggerDebugShot,
    DebugShotCaptured(iced::window::Screenshot),

    // Navigation
    SelectDock(ActiveDock),
    SelectChatSubView(ChatSubView),
    ToggleRightPanel,
    SelectInspectorTab(InspectorTab),
    OpenModal(ModalKind),
    OpenSettingsTab(SettingsTab),
    CloseModal,
    RequestConfirm(ConfirmDialogState),
    CancelConfirm,
    ExecuteConfirm,
    DismissToast(u64),
    CopyToClipboard(String, String),
    OpenLink(String),

    // Sidebar & Session management
    SidebarSearchChanged(String),
    SidebarSearchResults(String, Vec<(String, String)>),
    ToggleArchivedSessions,
    ToggleProjectCollapsed(String),
    SelectWorkspace(Option<String>),
    StartNewChat,
    SelectTask(String),
    TaskEventsLoaded {
        task_id: String,
        events: Vec<AgentEventItem>,
    },
    TaskPolled {
        task_id: String,
        task: Option<TaskItem>,
        events: Option<Vec<AgentEventItem>>,
    },
    PinTask(String, bool),
    ArchiveTask(String, bool),
    AddProjectSubmit,
    NewProjectPathChanged(String),
    NewProjectTitleChanged(String),

    // Chat Transcript interactions
    ToggleToolExpand(i64),
    ToggleJsonNode(String),
    VisualArtifactCached(String, std::path::PathBuf),
    OpenUserAttachment { task_id: String, attachment: UserAttachmentInfo },
    UserAttachmentLoaded {
        key: String,
        task_id: String,
        attachment: UserAttachmentInfo,
        open: bool,
        result: Result<std::path::PathBuf, String>,
    },
    ToggleProcessExpand(i64),
    TogglePlanExpand,
    SelectEditorAction(text_editor::Action),
    ChatScrolled { distance_from_bottom: f32 },
    ChatScrollUp { near_top: bool },
    LoadEarlierChat,
    ScrollChatToBottom,
    DecideApproval {
        call_id: String,
        decision: String,
    },
    ApprovalDecided(Result<String, String>),
    RewindToTurn(usize),
    RewindDone(Result<String, String>),
    AcceptNoteProposal(String, String),
    DismissNoteProposal(String),

    // Composer
    DraftEditorAction(text_editor::Action),
    ComposerPaste,
    ComposerPasteResolved {
        files: Vec<String>,
        fallback_text: Option<String>,
    },
    ToggleWorkspaceMenu,
    SendPrompt,
    ResumeInterruptedTask,
    QueuePrompt,
    CancelRunningTask,
    OpenModelPicker(ModelPickerTarget),
    CloseModelPicker,
    FocusModelInPicker(String, String),
    CommitModelSelection {
        target: ModelPickerTarget,
        provider: String,
        model: String,
        effort: String,
    },
    ModelSaved { task_id: String, result: Result<TaskItem, String> },
    ToggleFastMode(ModelPickerTarget),
    SelectModel(String, String),
    TogglePermMenu,
    SelectPermissionMode(PermissionTarget, String),
    PermissionSaved { task_id: String, result: Result<TaskItem, String> },
    PermissionTaskLoaded(Option<TaskItem>),
    ToggleRiskAcknowledge,
    CancelRiskConfirm,
    ConfirmFullAccess,
    PickAttachment,
    AttachmentsPicked(Vec<String>),
    RemoveAttachment(usize),
    ApplyAutocomplete(String),
    WorkspaceFileMatches(Vec<String>),
    SendStarterPrompt(String),
    AnswerQuestion(PermissionTarget, String, i64, usize),
    QueueAction(PermissionTarget, QueueAction),
    ComposerSent {
        target: PermissionTarget,
        session: Option<String>,
        task_id: String,
        request_id: String,
        item: QueuedPrompt,
        queue_index: Option<usize>,
        result: Result<SendReceipt, String>,
    },

    // Right Panel (Diff / File Preview)
    SelectDiffFile(usize, String),
    DiffLoaded(String, Result<FileDiff, String>),
    LoadWorkspaceFiles,
    WorkspaceFilesLoaded { workspace: String, files: Vec<String> },
    PreviewFile(String),
    PreviewFileAt {
        path: String,
        lines: Option<(usize, usize)>,
    },
    SelectPreviewTab(usize),
    ClosePreviewTab(usize),
    RefreshActivePreviewTab,
    WorkspaceDocLoaded(String, Result<WorkspaceDoc, String>),
    TogglePreviewMarkdown,
    ToggleEditorOverview,
    ToggleEditorChanges,
    ToggleEditorFolder(String),
    ResizeEditorStack(iced::widget::pane_grid::ResizeEvent),
    ResizeInspectorChanges(iced::widget::pane_grid::ResizeEvent),
    EditorPage(i32, bool),
    PreviewEditorAction(text_editor::Action),
    PreviewSaveActiveFile,
    PreviewFileSaved(String, String, Result<PatchDocResponse, String>),

    // FlowView
    LoadTaskFrames,
    TaskFramesLoaded(Vec<TaskFrameItem>),
    SelectFlowTurn(Option<usize>),
    SelectFlowFrame(Option<String>),

    // Blueprint Observer Drawer & Per-Session Toggle
    ObserverStateLoaded(Result<ObserverStateResponse, String>),
    ObserverEventsLoaded {
        observer_task_id: String,
        events: Vec<AgentEventItem>,
    },
    ObserverToggleSessionEnabled,
    ObserverOpenTab,
    ObserverDraftChanged(String),
    ObserverInspectNow,
    ObserverSendChat,
    ObserverToggleAutoInspect,
    ObserverDismissSuggestion(String),
    ObserverInterjectSuggestion(String),
    ObserverActionDone(Result<String, String>),

    // Blueprint Workbench (G10 interactive canvas + KG JS modules + 9-mode InspectorDrawer + BlueprintAgentDock)
    SelectBlueprintTab(BlueprintTab),
    LoadBlueprint,
    BlueprintLoaded(Result<(BlueprintStateSummary, BlueprintKgResponse), String>),
    BlueprintSelectKg(String),
    SelectBlueprintGraph(String),
    BlueprintGraphLoaded(Result<KgGraph, String>),
    SelectBlueprintNode(Option<String>),
    BlueprintNodeSourceLoaded(Result<String, String>),
    BlueprintAutoLayout,
    BlueprintZoom(f32),
    BlueprintPan(f32, f32),
    BlueprintResetView,
    BlueprintMoveNode {
        id: String,
        x: f32,
        y: f32,
    },
    BlueprintCommitLayout,
    BlueprintSetInspectorMode(BlueprintInspectorMode),
    BlueprintFieldChanged(BlueprintField, String),
    BlueprintSaveEntity,
    BlueprintAddEdge,
    BlueprintRemoveEdge(String, String),
    BlueprintDeleteRelation(String),
    BlueprintLoadImpact(String),
    BlueprintImpactLoaded(Result<String, String>),
    BlueprintSavePlaybook,
    BlueprintOpenModule(Option<String>),
    BlueprintModuleEditorAction(text_editor::Action),
    BlueprintSaveModule,
    BlueprintModuleSaved(Result<BlueprintModule, String>),
    BlueprintToggleAgentDock,
    BlueprintAgentDraftChanged(String),
    BlueprintAgentSend(Option<String>),
    BlueprintAgentSent {
        task_id: String,
        result: Result<(), String>,
    },
    BlueprintAgentEventsLoaded {
        task_id: String,
        events: Vec<AgentEventItem>,
        running: bool,
    },
    BlueprintAgentStop,
    BlueprintAgentReset,
    BlueprintNewGraphTitleChanged(String),
    BlueprintCreateGraph,
    BlueprintVerify,
    BlueprintSetInboxFilter(String),
    BlueprintApplyAllInbox,
    BlueprintUndoInbox(String),
    BlueprintSetInboxStatus(String, String),
    BlueprintSaveInboxAsPlaybook(String),
    BlueprintOpenInboxSession(String),
    BlueprintDeleteInbox(String),
    BlueprintActionDone(Result<String, String>),

    // Git Workbench
    SelectGitTab(GitTab),
    LoadGit,
    GitLoaded(GitSnapshot, Vec<String>),
    GitFilterChanged(String),
    GitCommitMsgChanged(String),
    GitStageFile(String),
    GitUnstageFile(String),
    GitStageAll,
    GitCommitSubmit,
    GitCheckout(String),
    GitFetch,
    GitPull,
    GitPush,
    GitStashPush,
    GitStashApply(String),
    GitStashPop(String),
    GitStashDrop(String),
    GitSelectCommit(String),
    GitCommitDetailLoaded(Result<GitCommitDetail, String>),
    GitSelectWorkingDiff(String, bool),
    GitDiffLoaded(String, String),
    GitSelectRepoFile(String),
    GitRepoFileLoaded(String, Result<WorkspaceDoc, String>),
    GitEditorAction(text_editor::Action),
    GitSaveActiveFile,
    GitFileSaved(String, Result<PatchDocResponse, String>),
    GitSendFileToChat(String),
    GitOpDone(Result<String, String>),

    // Daily Report Workbench
    SelectDailyReportTab(DailyReportTab),
    LoadDailyReport,
    DailyReportLoaded(Result<DailyReportSnapshot, String>),
    DailyReportFieldChanged(DailyField, String),
    DailyReportShiftMonth(i32),
    DailyReportSelectDate(String),
    DailyReportLoadHistoryRow(String),
    DailyReportCarryYesterday,
    DailyReportToggleProjectPicker,
    DailyReportProjectFilterChanged(String),
    DailyReportPickProject(String),
    DailyReportWorkAction(text_editor::Action),
    DailyReportProblemsAction(text_editor::Action),
    DailyReportRemarkAction(text_editor::Action),
    DailyReportGuideAction(text_editor::Action),
    DailyReportSetOvertime(u32),
    DailyReportSetLeave(u32),
    DailyReportSaveDraft,
    DailyReportSubmit,
    DailyReportSaveGuide,
    DailyReportLogin,
    DailyReportLogout,
    DailyReportOpDone(Result<String, String>),

    // SSH Workbench (G11 interactive TerminalPane + ServerModal + full SFTP)
    SelectSshTab(SshTab),
    LoadSsh,
    SshLoaded(Vec<SshServerItem>, Vec<SshAiStreamItem>),
    SshAiStreamTailLoaded(String, String, Vec<String>),
    SelectSshServer(String),
    SshHistoryLoaded(Vec<SshUsageItem>),
    SshTestServer(String),
    SshOpenServerModal(Option<String>),
    SshCloseServerModal,
    SshModalFieldChanged(SshField, String),
    SshSaveServerModal,
    SshTermInputChanged(String),
    SshTermRun,
    SshTermCommandDone(Result<(i32, String, String), String>),
    SshTermHistoryStep(i32),
    SshTermClear,
    SshOpenWebTerminal,
    SshSftpList(String),
    SshSftpLoaded(Result<(String, Vec<SshSftpEntry>), String>),
    SshSftpPreview(String),
    SshSftpPreviewLoaded(Result<String, String>),
    SshSftpMkdirDraftChanged(String),
    SshSftpMkdirSubmit,
    SshSftpUploadPick,
    SshSftpUploadFiles(Vec<String>),
    SshSftpDownload(String),
    SshOpDone(Result<String, String>),

    // Office Studio & Skills (G12 cross-platform native + built-in Web editor)
    LoadOfficeRecents,
    OfficeRecentsLoaded(Vec<OfficeRecentDoc>),
    OpenOfficePath(String),
    OpenOfficeInWebEditor {
        path: String,
        slot_id: String,
    },
    PickLocalOfficeFile,
    LocalOfficeFilesPicked(Vec<String>),
    RevealOfficeFolder(String),
    LoadPluginsInventory,
    PluginsInventoryLoaded(Result<PluginsInventory, String>),
    ToggleSkillPackage(String, bool),
    ReloadSkillPackage(String),
    SkillInstallPathChanged(String),
    InstallSkillPackage,
    OpenPluginPage(Option<String>),
    OpenPluginWebPage {
        owner: String,
        page: String,
    },
    OpenPluginNativeUi {
        owner: String,
        page: String,
        file: Option<String>,
    },
    NativeUiOpened(Result<String, String>),
    StudioContextsLoaded(Vec<ExternalStudioContext>),
    RefreshStudioContexts,
    DismissExternalStudioContext(String),
    StudioContextCleared,
    SkillOpDone(Result<String, String>),

    // Modals: Settings / History / Workspace
    SelectSettingsTab(SettingsTab),
    FullSettingsLoaded(Result<FullSettingsData, String>),
    ShellStatusLoaded(Result<ShellEnvStatus, String>),
    DetectShellNow,
    HistoryQueryChanged(String),
    SelectHistoryTab(HistoryTab),
    SelectHistoryScope(HistoryScope),
    SearchHistorySubmit,
    HistoryLoaded(Vec<HistoryMessageItem>, Vec<HistoryMediaItem>),
    JumpToHistoryTask(String),
    PickWorkspaceFolder,
    WorkspaceFolderPicked(Option<String>),

    // Keyboard shortcut dispatch
    KeyShortcut(ShortcutKey),

    // Companion CodeChatDock (G03 — full main-composer capabilities)
    ToggleCodeChatDock,
    OpenCodeChatDock,
    CodeChatSetMode(SidebarMode),
    CodeChatToggleSessions,
    CodeChatSessionQueryChanged(String),
    CodeChatSessionScopeChanged(CodeChatScope),
    CodeChatSelectTask(String),
    CodeChatNewSession,
    CodeChatEventsLoaded {
        task_id: String,
        events: Vec<AgentEventItem>,
    },
    CodeChatEditorAction(text_editor::Action),
    CodeChatTogglePermMenu,
    CodeChatPickAttachment,
    CodeChatRemoveAttachment(usize),
    CodeChatSend,
    CodeChatQueuePrompt,
    CodeChatInterjectPrompt,

    CodeChatStop,
    CodeChatOpenInMain(String),
    CodeChatDismissContext(String),

    // Dock #2 Workbench Dual Mode + SkillWorkbench (G04)
    SelectWorkbenchMode(WorkbenchMode),
    SkillWbLoadDrafts,
    SkillWbDraftsLoaded(Vec<WorkflowDraftItem>),
    SkillWbQueryChanged(String),
    SkillWbSelectTask(String),
    SkillWbProgramsLoaded {
        task_id: String,
        programs: Result<Vec<(usize, String)>, String>,
    },
    SkillWbSelectTurn(usize),
    SkillWbSelectCodeTab(SkillCodeTab),
    SkillWbSelectFile(Option<String>),
    SkillWbDraftFilesLoaded {
        draft_id: String,
        files: Vec<WorkflowDraftFile>,
    },
    SkillWbCreateDraft(String),
    SkillWbDraftCreated(Result<String, String>),
    SkillWbOpenDraftChat(String),
    SkillWbDraftChatOpened(Result<String, String>),
    SkillWbDistillToBlueprint(String),

    // Settings full editing & ShellSetupDialog (G05)
    SettingsEditProvider(Option<usize>),
    SettingsAddProvider,
    SettingsDeleteProvider(usize),
    SettingsProviderField(usize, ProviderField, String),
    SettingsSetSpecialModel(SpecialModelRole, String, String),
    SettingsSetWebSearch(String),
    SettingsShellPathChanged(bool, String), // is_pwsh, value
    SettingsSave,
    SettingsSaved(Result<FullSettingsData, String>),
    SettingsDiscard,
    ShellSetupToggleManual,
    ShellSetupManualPathChanged(String),
    ShellSetupDetectManual,
    ShellSetupStartInstall,
    ShellSetupInstallResult(Result<String, String>),
    ShellSetupCancelInstall,

    // History calendar & global ImageLightbox (G06)
    HistoryCalendarLoaded(HistoryCalendarData),
    HistoryShiftMonth(i32),
    HistorySelectDate(Option<String>),
    OpenLightbox {
        items: Vec<LightboxItem>,
        index: usize,
    },
    CloseLightbox,
    LightboxStep(i32),
    LightboxZoom(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderField {
    Id,
    DisplayName,
    Url,
    ApiType,
    ApiKey,
    ModelsCsv,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpecialModelRole {
    Visual,
    Delegate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutKey {
    Escape,
    FocusSearch,
    OpenHistory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DailyField {
    Date,
    Reimbursement,
    ReimbursementReason,
    BaseUrl,
    Username,
    Password,
    Token,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlueprintField {
    EntityId,
    EntityName,
    EntityKind,
    EntityFile,
    EntitySummary,
    EdgeSource,
    EdgeTarget,
    EdgeRelation,
    ScopeQuery,
    ScopeNamespace,
    PlaybookId,
    PlaybookTitle,
    PlaybookTrigger,
    PlaybookSummary,
    PlaybookCode,
    ModuleNamespace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SshField {
    Name,
    Host,
    Port,
    Username,
    AuthType,
    KeyPath,
    Secret,
    EnvTier,
    DefaultDir,
    Notes,
}

// =========================================================================
// SUB-STATES FOR WORKBENCHES & MODALS
// =========================================================================

#[derive(Default)]
pub struct BlueprintAgentState {
    pub open: bool,
    pub task_id: Option<String>,
    pub events: Vec<AgentEventItem>,
    pub blocks: Vec<TranscriptBlock>,
    pub draft: String,
    pub sending: bool,
    pub running: bool,
}

#[derive(Default)]
pub struct BlueprintUiState {
    pub tab: Option<BlueprintTab>,
    pub summary: Option<BlueprintStateSummary>,
    pub kg: Option<BlueprintKgResponse>,
    pub view_kg_mode: bool,
    pub active_namespace: String,
    pub active_graph_id: String,
    pub selected_node_id: Option<String>,
    pub node_source: String,
    pub zoom: f32,
    pub pan_x: f32,
    pub pan_y: f32,
    pub inspector_mode: BlueprintInspectorMode,
    pub scope_query: String,
    pub scope_namespace: String,
    pub impact_report: String,
    pub impact_loading: bool,
    pub entity_id: String,
    pub entity_name: String,
    pub entity_kind: String,
    pub entity_file: String,
    pub entity_summary: String,
    pub edge_source: String,
    pub edge_target: String,
    pub edge_relation: String,
    pub pb_id: String,
    pub pb_title: String,
    pub pb_trigger: String,
    pub pb_summary: String,
    pub pb_code: String,
    pub selected_module_ns: Option<String>,
    pub module_ns: String,
    pub module_code: String,
    pub module_editor: text_editor::Content,
    pub module_error: String,
    pub module_saving: bool,
    pub inbox_filter: String,
    pub agent: BlueprintAgentState,
    pub new_graph_title: String,
    pub loading: bool,
    pub status_banner: String,
}

#[derive(Default)]
pub struct GitUiState {
    pub tab: Option<GitTab>,
    pub snapshot: Option<GitSnapshot>,
    pub repo_files: Vec<String>,
    pub filter: String,
    pub commit_message: String,
    pub selected_commit: Option<GitCommitDetail>,
    pub active_diff_title: String,
    pub active_diff_text: String,
    pub active_file_path: String,
    pub active_file_text: String,
    pub active_file_editor: text_editor::Content,
    pub active_file_version: String,
    pub active_file_dirty: bool,
    pub active_file_saving: bool,
    pub active_file_image: Option<std::path::PathBuf>,
    pub active_file_is_svg: bool,
    pub loading: bool,
}

#[derive(Default)]
pub struct DailyReportUiState {
    pub tab: Option<DailyReportTab>,
    pub snapshot: Option<DailyReportSnapshot>,
    pub calendar_month: String,
    pub draft_date: String,
    pub draft_project: String,
    pub project_picker_open: bool,
    pub project_filter: String,
    pub draft_work: String,
    pub work_editor: text_editor::Content,
    pub draft_problems: String,
    pub problems_editor: text_editor::Content,
    pub draft_remark: String,
    pub remark_editor: text_editor::Content,
    pub draft_overtime: u32,
    pub draft_leave: u32,
    pub draft_reimbursement: String,
    pub draft_reimbursement_reason: String,
    pub draft_report_id: Option<String>,
    pub guide_text: String,
    pub guide_editor: text_editor::Content,
    pub guide_dirty: bool,
    pub auth_url: String,
    pub auth_user: String,
    pub auth_pass: String,
    pub auth_token: String,
    pub loading: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SshTermLineKind {
    Prompt,
    Output,
    Error,
    Info,
}

#[derive(Debug, Clone)]
pub struct SshTermLine {
    pub kind: SshTermLineKind,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct SshServerModalState {
    pub editing_id: Option<String>,
    pub name: String,
    pub host: String,
    pub port: String,
    pub username: String,
    pub auth_type: String,
    pub key_path: String,
    pub secret: String,
    pub env_tier: String,
    pub default_dir: String,
    pub notes: String,
    pub saving: bool,
}

#[derive(Default)]
pub struct SshUiState {
    pub tab: Option<SshTab>,
    pub servers: Vec<SshServerItem>,
    pub ai_streams: Vec<SshAiStreamItem>,
    pub selected_id: Option<String>,
    pub history: Vec<SshUsageItem>,
    pub sftp_dir: String,
    pub sftp_entries: Vec<SshSftpEntry>,
    pub sftp_preview: String,
    pub sftp_mkdir_draft: String,
    pub term_lines: Vec<SshTermLine>,
    pub term_input: String,
    pub term_history: Vec<String>,
    pub term_history_idx: Option<usize>,
    pub term_running: bool,
    /// Tracks AI `ssh__exec` blocks already mirrored into `term_lines`:
    /// `(task_id, seq) -> completed_output_mirrored`.
    pub mirrored_ssh_calls: std::collections::HashMap<(String, i64), bool>,
    /// Live tail output lines fetched from `/agent/ssh/ai-streams/{task_id}/{server_id}/tail`.
    pub ai_stream_tails: std::collections::HashMap<(String, String), Vec<String>>,
    pub server_modal: Option<SshServerModalState>,
    pub loading: bool,
}

#[derive(Default)]
pub struct FlowUiState {
    pub frames: Vec<TaskFrameItem>,
    pub selected_turn: Option<usize>,
    pub selected_frame_id: Option<String>,
    pub loading: bool,
}

#[derive(Default)]
pub struct ObserverUiState {
    pub open: bool,
    pub state: Option<ObserverStateResponse>,
    pub events: Vec<AgentEventItem>,
    pub blocks: Vec<TranscriptBlock>,
    pub cached_context: Option<ContextUsageSummary>,
    pub draft: String,
    pub loading: bool,
    pub sending: bool,
    pub model_menu_open: bool,
    /// Per-session explicit toggle state keyed by `watched_task_id`.
    pub enabled_sessions: std::collections::HashMap<String, bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CodeChatScope {
    #[default]
    All,
    Workspace,
    Chat,
}

#[derive(Debug, Clone)]
pub struct StudioContextTag {
    pub id: String,
    pub badge: String,
    pub detail: String,
    pub prompt_text: String,
}

#[derive(Clone, Debug, Default)]
pub struct EditableProvider {
    pub id: String,
    pub display_name: String,
    pub url: String,
    pub api_type: String,
    pub api_key_input: String,
    pub has_api_key: bool,
    pub models_csv: String,
}

#[derive(Default)]
pub struct SettingsDraftState {
    pub dirty: bool,
    pub saving: bool,
    pub bash_path: String,
    pub pwsh_path: String,
    pub web_search_provider: String,
    pub visual_provider: String,
    pub visual_model: String,
    pub delegate_provider: String,
    pub delegate_model: String,
    pub providers: Vec<EditableProvider>,
    pub editing_provider_idx: Option<usize>,
}

impl SettingsDraftState {
    pub fn load_from(&mut self, fs: &FullSettingsData) {
        self.dirty = false;
        self.saving = false;
        self.bash_path = fs.bash_path.clone();
        self.pwsh_path = fs.pwsh_path.clone();
        self.web_search_provider = fs.web_search_provider.clone();
        self.visual_provider = fs.visual_provider.clone();
        self.visual_model = fs.visual_model.clone();
        self.delegate_provider = fs.delegate_provider.clone();
        self.delegate_model = fs.delegate_model.clone();
        self.providers = fs
            .providers
            .iter()
            .map(|p| EditableProvider {
                id: p.id.clone(),
                display_name: p.display_name.clone(),
                url: p.url.clone(),
                api_type: p.api_type.clone(),
                api_key_input: String::new(),
                has_api_key: p.has_api_key,
                models_csv: p.models.join(", "),
            })
            .collect();
        self.editing_provider_idx = None;
    }
}

#[derive(Clone, Debug)]
pub struct LightboxItem {
    pub title: String,
    pub subtitle: String,
    pub path: std::path::PathBuf,
    pub task_id: Option<String>,
}

#[derive(Clone, Debug)]
pub struct LightboxState {
    pub items: Vec<LightboxItem>,
    pub index: usize,
    pub zoom: f32,
}

#[derive(Default)]
pub struct ShellSetupUiState {
    pub manual_open: bool,
    pub manual_path: String,
    pub busy: bool,
    pub log_text: String,
    pub error: String,
}

#[derive(Default)]
pub struct SkillWorkbenchState {
    pub query: String,
    pub selected_task_id: Option<String>,
    pub loading_programs: bool,
    pub load_error: String,
    pub programs: Vec<(usize, String)>,
    pub selected_turn_idx: usize,
    pub drafts: Vec<WorkflowDraftItem>,
    pub active_draft_id: Option<String>,
    pub draft_files: Vec<WorkflowDraftFile>,
    pub selected_file_path: Option<String>,
    pub code_tab: SkillCodeTab,
    pub creating_draft: bool,
}

#[derive(Default)]
pub struct CodeChatDockState {
    pub open: bool,
    pub mode: Option<SidebarMode>,
    pub task_id: Option<String>,
    pub events: Vec<AgentEventItem>,
    pub blocks: Vec<TranscriptBlock>,
    pub cached_context: Option<ContextUsageSummary>,
    pub draft: String,
    pub draft_editor: text_editor::Content,
    pub attachments: Vec<String>,
    pub perm_menu_open: bool,
    pub model_menu_open: bool,
    pub sending: bool,
    pub sessions_open: bool,
    pub session_scope: CodeChatScope,
    pub session_query: String,
    pub dismissed_context_id: Option<String>,
    pub new_chat_permission: Option<String>,
}

pub(crate) fn vertical_split(ratio: f32) -> iced::widget::pane_grid::State<bool> {
    use iced::widget::pane_grid::{Axis, Configuration, State};
    State::with_configuration(Configuration::Split {
        axis: Axis::Horizontal,
        ratio,
        a: Box::new(Configuration::Pane(true)),
        b: Box::new(Configuration::Pane(false)),
    })
}

#[derive(Debug)]
pub struct OpenPreviewTab {
    pub path: String,
    pub doc: Option<WorkspaceDoc>,
    pub editor_columns: usize,
    pub editor_viewport: std::cell::Cell<Option<iced::Rectangle>>,
    pub highlight_lines: Option<(usize, usize)>,
    pub is_image: bool,
    pub is_svg: bool,
    pub image_path: Option<std::path::PathBuf>,
    pub markdown_source: bool,

    pub editor: text_editor::Content,
    pub dirty: bool,
    pub saving: bool,
    pub loading: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeSide {
    /// Home left session sidebar
    Left,
    /// Right inspector / observer / companion CodeChatDock
    Right,
    /// Home FlowView right frame inspector
    FlowRight,
    /// Blueprint Canvas left KG rail
    BlueprintLeft,
    /// Blueprint Canvas right Inspector / Agent dock
    BlueprintRight,
    /// Blueprint Modules tab right SWC outline
    BlueprintModulesOutline,
    /// SkillWorkbench left session rail
    SkillLeft,
    /// Git left repository file tree
    GitLeft,
    /// Git Changes & Commits middle vs right diff split
    GitInnerSplit,
    /// Git Branches vs Stash split
    GitBranchesSplit,
    /// SSH left servers rail
    SshLeft,
    /// SSH SFTP remote files vs preview split
    SshSftpSplit,
    /// Daily Report Compose left form vs right calendar/history rail
    DailyRight,
    /// Daily Report Guide markdown editor vs live preview split
    DailyGuideSplit,
    /// Plugins MCP servers vs builtin runtime plugins split
    PluginsSplit,
}

#[derive(Debug, Clone)]
pub struct PanelSplits {
    pub flow_right_width: f32,
    pub blueprint_left_width: f32,
    pub blueprint_right_width: f32,
    pub blueprint_modules_outline_width: f32,
    pub skill_left_width: f32,
    pub git_left_width: f32,
    pub git_inner_ratio: f32,
    pub git_branches_ratio: f32,
    pub ssh_left_width: f32,
    pub ssh_sftp_ratio: f32,
    pub daily_right_width: f32,
    pub daily_guide_ratio: f32,
    pub plugins_split_ratio: f32,
}

impl Default for PanelSplits {
    fn default() -> Self {
        Self {
            flow_right_width: 310.0,
            blueprint_left_width: 242.0,
            blueprint_right_width: 340.0,
            blueprint_modules_outline_width: 296.0,
            skill_left_width: 248.0,
            git_left_width: 248.0,
            git_inner_ratio: 0.50,
            git_branches_ratio: 0.40,
            ssh_left_width: 272.0,
            ssh_sftp_ratio: 0.50,
            daily_right_width: 318.0,
            daily_guide_ratio: 0.50,
            plugins_split_ratio: 0.50,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuedPrompt {
    pub text: String,
    pub attachments: Vec<String>,
    pub context: Option<String>,
}

#[derive(Default)]
pub struct PromptQueue {
    pub items: Vec<QueuedPrompt>,
    pub collapsed: bool,
    pub paused: bool,
}

#[derive(Debug)]
pub struct PendingUserMessage {
    pub request_id: String,
    pub target: PermissionTarget,
    pub session: Option<String>,
    pub body: String,
    pub badge: Option<String>,
    pub attachments: Vec<UserAttachmentInfo>,
    pub receipt: Option<SendReceipt>,
    pub detached: bool,
}

impl PendingUserMessage {
    pub fn new(request_id: String, target: PermissionTarget, session: Option<String>, prompt: &str, paths: &[String]) -> Self {
        let (context, mut body) = split_studio_view_context(prompt);
        let badge = context.map(|ctx| if ctx.label.is_empty() { truncate_chars(&ctx.text, 48) } else { ctx.label });
        let mut attachments = Vec::new();
        for path in paths {
            if copied_file_link(path).is_some() {
                if !body.is_empty() {
                    body.push_str("\n\n");
                }
                body.push_str(path);
            } else {
                attachments.push(UserAttachmentInfo {
                    name: workspace_basename(path), is_image: is_image_path(path),
                    attachment_id: String::new(), local_path: Some(path.into()),
                });
            }
        }
        Self { request_id, target, session, body, badge, attachments, receipt: None, detached: false }
    }

    fn matches_event(&self, ev: &AgentEventItem) -> bool {
        if !matches!(ev.event_type.as_str(), "user/message" | "user/interjection") {
            return false;
        }
        if let Some(id) = ev.data["requestId"].as_str() {
            return id == self.request_id;
        }
        // Older kernels still identify the admitted turn / interjection in the POST response.
        self.receipt.as_ref().is_some_and(|receipt| {
            if ev.event_type == "user/interjection" {
                receipt.seq == Some(ev.seq)
            } else {
                receipt.turn.is_some_and(|turn| ev.data["turn"].as_u64() == Some(turn))
            }
        })
    }
}

pub struct AppRuntime {
    pub client: Option<Arc<KernelClient>>,
    pub connect_error: Option<String>,
    pub server_info: Option<ServerInfo>,
    pub settings_summary: Option<SettingsSummary>,
    pub full_settings: Option<FullSettingsData>,
    pub settings_draft: SettingsDraftState,
    pub shell_status: Option<ShellEnvStatus>,
    pub shell_setup: ShellSetupUiState,
    pub plugins_inventory: Option<PluginsInventory>,
    pub studio_catalog: Vec<StudioModuleCard>,
    pub office_recents: Vec<OfficeRecentDoc>,
    pub external_studio_context: Option<ExternalStudioContext>,
    pub dismissed_external_studio_ctx: Option<String>,

    // Visual & prefs
    pub scale_factor: f32,
    pub window_width: f32,
    pub window_height: f32,
    pub sidebar_width: f32,
    pub right_panel_width: f32,
    pub prefer_left_panel: bool,
    pub splits: PanelSplits,
    pub resizing_side: Option<ResizeSide>,
    pub hovered_resizer: Option<ResizeSide>,
    pub tone: PaperTone,
    pub last_light_tone: PaperTone,
    pub art_intensity: ArtIntensity,
    pub stamp_layout: StampLayout,
    pub veined_logo: bool,

    // Navigation & overlays
    pub active_dock: ActiveDock,
    pub chat_sub_view: ChatSubView,
    pub right_open: bool,
    pub inspector_tab: InspectorTab,
    pub active_modal: Option<ModalKind>,
    pub settings_tab: SettingsTab,
    pub confirm_dialog: Option<ConfirmDialogState>,
    pub rename_dialog: Option<RenameDialogState>,
    pub toasts: Vec<ToastNotice>,
    pub next_toast_id: u64,

    // Sidebar & projects
    pub sidebar_mode: SidebarMode,
    pub sidebar_collapsed: bool,
    pub sidebar_search_open: bool,
    pub hovered_sidebar_row: Option<RowMenuTarget>,
    pub open_row_menu: Option<RowMenuTarget>,
    pub projects: Vec<ProjectItem>,
    pub tasks: Vec<TaskItem>,
    pub collapsed_projects: HashSet<String>,
    pub sidebar_search: String,
    pub search_snippets: HashMap<String, String>,
    pub show_archived: bool,
    pub selected_workspace: Option<String>,
    pub new_project_path: String,
    pub new_project_title: String,

    // Active conversation
    pub active_task_id: Option<String>,
    pub hero_mode: bool,
    pub loading_task: bool,
    pub events: Vec<AgentEventItem>,
    pub events_fingerprint: (usize, i64),
    pub transcript_cursor: TranscriptCursor,
    pub transcript_blocks: Vec<TranscriptBlock>,
    pub cached_changes: Vec<TurnChangeSummary>,
    pub cached_approvals: Vec<PendingApproval>,
    pub cached_plan: Vec<PlanStepItem>,
    pub cached_notes: Vec<NoteProposalItem>,
    pub cached_context: Option<ContextUsageSummary>,
    pub cached_visuals: Vec<VisualEvidenceItem>,
    pub visual_cache_paths: HashMap<String, std::path::PathBuf>,
    pub user_attachment_paths: HashMap<String, Option<std::path::PathBuf>>,
    pub dismissed_notes: HashSet<String>,
    pub expanded_tools: HashSet<i64>,
    pub toggled_json_paths: HashSet<String>,
    pub expanded_process: HashSet<i64>,
    pub plan_expanded: Option<bool>,
    pub chat_history_start: Option<usize>,
    pub chat_scrolled_away: bool,
    pub chat_disclosure_revision: u64,

    // Native free text selection mode (real mouse-drag selectable text_editor!)
    pub select_mode: bool,
    pub select_editor: text_editor::Content,

    // Composer (G08 multiline adaptive text_editor + hero workspace switcher)
    pub draft: String,
    pub draft_editor: text_editor::Content,
    pub session_drafts: HashMap<String, String>,
    pub prompt_queues: HashMap<(PermissionTarget, String), PromptQueue>,
    pub composer_attachments: Vec<String>,
    pub pending_user_messages: Vec<PendingUserMessage>,
    pub pending_thumbnail_paths: HashMap<String, std::path::PathBuf>,
    pub new_chat_permission: String,
    pub saving_permissions: HashSet<String>,
    pub saving_models: HashSet<String>,
    pub model_picker: ModelPickerPopoverState,
    pub workspace_menu_open: bool,
    pub model_menu_open: bool,
    pub perm_menu_open: bool,
    pub risk_confirm_target: Option<(PermissionTarget, Option<String>)>,
    pub risk_acknowledged: bool,
    pub slash_commands: Vec<(String, String)>,
    pub file_suggestions: Vec<String>,
    pub sending: bool,

    // Right inspector state (G07 multi-tab file preview + #L line highlight)
    pub selected_diff_path: String,
    pub active_diff: Option<FileDiff>,
    pub workspace_files: Vec<String>,
    pub workspace_files_root: Option<String>,
    pub open_preview_tabs: Vec<OpenPreviewTab>,
    pub active_preview_idx: usize,
    pub editor_overview: bool,
    pub editor_changes_open: bool,
    pub editor_collapsed_folders: std::collections::BTreeSet<String>,
    pub editor_stack: iced::widget::pane_grid::State<bool>,
    pub inspector_changes_stack: iced::widget::pane_grid::State<bool>,


    // Workbenches & modals
    pub workbench_mode: WorkbenchMode,
    pub skill_wb: SkillWorkbenchState,
    pub flow: FlowUiState,
    pub observer: ObserverUiState,
    pub code_chat: CodeChatDockState,
    pub blueprint: BlueprintUiState,
    pub git: GitUiState,
    pub daily: DailyReportUiState,
    pub ssh: SshUiState,
    pub skill_install_path: String,
    pub active_plugin_page: Option<String>,
    pub history_query: String,
    pub history_tab: HistoryTab,
    pub history_scope: HistoryScope,
    pub history_messages: Vec<HistoryMessageItem>,
    pub history_media: Vec<HistoryMediaItem>,
    pub history_calendar: HistoryCalendarData,
    pub history_month: String,
    pub history_selected_date: Option<String>,
    pub lightbox: Option<LightboxState>,
}

impl AppRuntime {
    pub fn set_draft(&mut self, next: impl Into<String>) {
        self.draft = next.into();
        self.draft_editor = text_editor::Content::with_text(&self.draft);
    }

    pub fn estimate_composer_height(&self, composer_width: f32) -> f32 {
        let usable_w = (composer_width - 36.0).max(200.0);
        let chars_per_line = (usable_w / 10.5).max(20.0) as usize;
        let mut visual_lines = 0usize;
        for line in self.draft.split('\n') {
            let count = line.chars().count();
            visual_lines += (count / chars_per_line) + 1;
        }
        let lines = visual_lines.max(1);
        let raw_h = 16.0 + (lines as f32) * 21.5;
        raw_h.clamp(44.0, 180.0)
    }

    pub fn active_preview_tab(&self) -> Option<&OpenPreviewTab> {
        self.open_preview_tabs.get(self.active_preview_idx)
    }

    pub fn active_preview_tab_mut(&mut self) -> Option<&mut OpenPreviewTab> {
        self.open_preview_tabs.get_mut(self.active_preview_idx)
    }

    pub fn supports_code_chat_dock(&self) -> bool {
        matches!(
            self.active_dock,
            ActiveDock::Git | ActiveDock::Ssh | ActiveDock::Office | ActiveDock::Plugins
        ) || (self.active_dock == ActiveDock::Workbench
            && self.workbench_mode == WorkbenchMode::Flows)
    }

    pub fn code_chat_is_running(&self) -> bool {
        let Some(tid) = self.code_chat.task_id.as_deref() else {
            return false;
        };
        self.tasks
            .iter()
            .find(|t| t.task_id == tid)
            .map(|t| matches!(t.status.as_str(), "running" | "queued" | "in_progress"))
            .unwrap_or(false)
    }

    /// Derive the live `StudioViewContext` badge & prompt snippet for the active non-chat workbench.
    pub fn active_studio_context(&self) -> Option<StudioContextTag> {
        let ctx = match self.active_dock {
            ActiveDock::Git => {
                let ws_name = workspace_basename(&self.active_workspace());
                let branch = self
                    .git
                    .snapshot
                    .as_ref()
                    .map(|s| s.branch.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("HEAD");
                let changed = self
                    .git
                    .snapshot
                    .as_ref()
                    .map(|s| s.status.len())
                    .unwrap_or(0);
                let active_file = self.git.active_file_path.trim();
                let detail = if !active_file.is_empty() {
                    format!("{branch} · {active_file}")
                } else {
                    format!("{ws_name} ({branch} · {changed} 改动)")
                };
                StudioContextTag {
                    id: format!("git:{ws_name}:{branch}:{active_file}:{changed}"),
                    badge: "Git 工作台".into(),
                    detail,
                    prompt_text: format!(
                        "当前处于 Git 工作台，仓库：{ws_name}，分支：{branch}，未提交改动：{changed} 项{}",
                        if active_file.is_empty() {
                            String::new()
                        } else {
                            format!("，当前选中文件：{active_file}")
                        }
                    ),
                }
            }
            ActiveDock::Ssh => {
                let srv = self.ssh.selected_id.as_deref().and_then(|id| {
                    self.ssh.servers.iter().find(|s| s.id == id)
                });
                let (id, detail, prompt_text) = if let Some(s) = srv {
                    (
                        format!("ssh:{}:{}", s.id, self.ssh.sftp_dir),
                        format!("{} ({})", s.name, s.host),
                        format!(
                            "当前处于 SSH 运维页，选中服务器：{} ({}@{}:{})，当前 SFTP 目录：{}",
                            s.name, s.username, s.host, s.port, self.ssh.sftp_dir
                        ),
                    )
                } else {
                    (
                        format!("ssh:list:{}", self.ssh.servers.len()),
                        format!("{} 台服务器", self.ssh.servers.len()),
                        format!("当前处于 SSH 运维页，共配置 {} 台服务器。", self.ssh.servers.len()),
                    )
                };
                StudioContextTag {
                    id,
                    badge: "SSH 运维".into(),
                    detail,
                    prompt_text,
                }
            }
            ActiveDock::Office => {
                if let Some(ext) = self.visible_external_studio_context() {
                    StudioContextTag {
                        id: format!("ext:{}:{}", ext.plugin_id, ext.updated_at_ms),
                        badge: ext.badge.clone(),
                        detail: ext.detail.clone(),
                        prompt_text: ext.prompt_text.clone(),
                    }
                } else {
                    let ws_name = workspace_basename(&self.active_workspace());
                    StudioContextTag {
                        id: format!("office:{ws_name}:{}", self.office_recents.len()),
                        badge: "Office Studio".into(),
                        detail: format!("{ws_name} · {} 份文档", self.office_recents.len()),
                        prompt_text: format!(
                            "当前处于 Office Studio，工作区：{ws_name}，最近文档数：{}。",
                            self.office_recents.len()
                        ),
                    }
                }
            }
            ActiveDock::Plugins => {
                if self.active_plugin_page.as_deref() == Some("daily-report") {
                    let is_guide = self.daily.tab == Some(DailyReportTab::Guide);
                    let date = if self.daily.draft_date.is_empty() {
                        "今日"
                    } else {
                        self.daily.draft_date.as_str()
                    };
                    let proj = if self.daily.draft_project.trim().is_empty() {
                        "未选项目"
                    } else {
                        self.daily.draft_project.trim()
                    };
                    StudioContextTag {
                        id: format!(
                            "daily:{}:{}:{}:{}",
                            if is_guide { "guide" } else { "fill" },
                            date,
                            proj,
                            self.daily.draft_work.len()
                        ),
                        badge: if is_guide { "日报规范".into() } else { "日报填报".into() },
                        detail: format!("{date} · {proj}"),
                        prompt_text: format!(
                            "当前处于工作日报插件（{}），日期：{date}，项目：{proj}。\n当前草稿：\n{}",
                            if is_guide { "写作规范" } else { "日报填报" },
                            self.daily.draft_work.trim()
                        ),
                    }
                } else {
                    let pkg_cnt = self
                        .plugins_inventory
                        .as_ref()
                        .map(|inv| inv.packages.len())
                        .unwrap_or(0);
                    StudioContextTag {
                        id: format!("plugins:{pkg_cnt}"),
                        badge: "技能与插件".into(),
                        detail: format!("{pkg_cnt} 技能包"),
                        prompt_text: format!("当前处于技能与插件管理页，已发现 {pkg_cnt} 个技能包。"),
                    }
                }
            }
            _ => return None,
        };

        if self.code_chat.dismissed_context_id.as_deref() == Some(ctx.id.as_str()) {
            None
        } else {
            Some(ctx)
        }
    }

    pub fn active_workspace(&self) -> String {
        if let Some(tid) = &self.active_task_id {
            if let Some(t) = self.tasks.iter().find(|x| &x.task_id == tid) {
                if let Some(ws) = &t.workspace {
                    if !ws.trim().is_empty() {
                        return ws.clone();
                    }
                }
            }
        }
        if let Some(ws) = &self.selected_workspace {
            if !ws.trim().is_empty() {
                return ws.clone();
            }
        }
        if let Some(p) = self.projects.first() {
            return p.path.clone();
        }
        std::env::current_dir()
            .map(|d| d.to_string_lossy().to_string())
            .unwrap_or_else(|_| ".".into())
    }

    pub fn chat_history_start(&self) -> usize {
        let total = self.transcript_blocks.len();
        self.chat_history_start
            .filter(|&start| start <= total)
            .unwrap_or_else(|| earlier_chat_start(&self.transcript_blocks, total, 80))
    }

    pub fn latest_question(&self, target: PermissionTarget) -> Option<(i64, &UserQuestion)> {
        let blocks = match target {
            PermissionTarget::Main => &self.transcript_blocks,
            PermissionTarget::CodeChat => &self.code_chat.blocks,
        };
        for block in blocks.iter().rev() {
            match block {
                TranscriptBlock::User { .. } => return None,
                TranscriptBlock::Assistant { seq, text, question, .. } if !text.trim().is_empty() => {
                    return question.as_ref().map(|question| (*seq, question));
                }
                _ => {}
            }
        }
        None
    }

    pub fn visible_pending(&self, target: PermissionTarget) -> impl Iterator<Item = &PendingUserMessage> {
        self.pending_user_messages.iter().filter(move |pending| {
            !pending.detached && pending.target == target && pending.session.as_deref() == self.permission_task(target)
        })
    }

    /// Confirm only messages from this session, in the same update as the durable snapshot.
    pub fn reconcile_pending(&mut self, task_id: &str, events: &[AgentEventItem]) {
        self.pending_user_messages.retain(|pending| {
            if pending.session.as_deref() != Some(task_id) { return true; }
            let Some(event) = events.iter().rev().find(|ev| pending.matches_event(ev)) else { return true; };
            for (saved, local) in extract_user_attachments(event).iter().zip(&pending.attachments) {
                if saved.is_image && saved.name == local.name
                    && let Some(key) = saved.download_url(task_id)
                    && let Some(path) = &local.local_path
                {
                    self.pending_thumbnail_paths.insert(key, path.clone());
                }
            }
            false
        });
    }

    pub fn prompt_queue(&self, target: PermissionTarget) -> Option<&PromptQueue> {
        self.prompt_queues.get(&(target, self.permission_task(target).unwrap_or_default().to_owned()))
    }

    pub fn prompt_queue_mut(&mut self, target: PermissionTarget, session: Option<&str>) -> &mut PromptQueue {
        self.prompt_queues.entry((target, session.unwrap_or_default().to_owned())).or_default()
    }

    pub fn composer_has_content(&self, target: PermissionTarget) -> bool {
        match target {
            PermissionTarget::Main => !self.draft.trim().is_empty() || !self.composer_attachments.is_empty(),
            PermissionTarget::CodeChat => !self.code_chat.draft.trim().is_empty() || !self.code_chat.attachments.is_empty(),
        }
    }

    pub fn visible_external_studio_context(&self) -> Option<&ExternalStudioContext> {
        let ext = self.external_studio_context.as_ref()?;
        let key = format!("{}:{}", ext.plugin_id, ext.updated_at_ms);
        if self.dismissed_external_studio_ctx.as_deref() == Some(key.as_str()) {
            None
        } else {
            Some(ext)
        }
    }

    pub fn take_composer(&mut self, target: PermissionTarget) -> QueuedPrompt {
        let context = match target {
            PermissionTarget::Main => self
                .visible_external_studio_context()
                .map(|ctx| {
                    let wire = crate::kernel::format_studio_view_context(&crate::kernel::StudioViewContext {
                        plugin: ctx.plugin_id.clone(),
                        id: ctx.plugin_id.clone(),
                        badge: ctx.badge.clone(),
                        detail: ctx.detail.clone(),
                        text: ctx.prompt_text.clone(),
                    });
                    format!("{wire}\n\n")
                }),
            PermissionTarget::CodeChat => self
                .active_studio_context()
                .map(|ctx| {
                    let wire = crate::kernel::format_studio_view_context(&crate::kernel::StudioViewContext {
                        plugin: ctx.id.clone(),
                        id: ctx.id.clone(),
                        badge: ctx.badge.clone(),
                        detail: ctx.detail.clone(),
                        text: ctx.prompt_text.clone(),
                    });
                    format!("{wire}\n\n")
                }),
        };
        let (text, attachments) = match target {
            PermissionTarget::Main => {
                let text = std::mem::take(&mut self.draft);
                self.set_draft("");
                (text, std::mem::take(&mut self.composer_attachments))
            }
            PermissionTarget::CodeChat => {
                let text = std::mem::take(&mut self.code_chat.draft);
                self.set_code_chat_draft("");
                (text, std::mem::take(&mut self.code_chat.attachments))
            }
        };
        QueuedPrompt { text, attachments, context }
    }

    /// Rewrite any mirrored `[AI] <server_id>:` prompt prefixes once `ssh.servers` finishes loading.
    pub fn resolve_ssh_term_server_prefixes(&mut self) {
        self.ssh.resolve_term_server_prefixes();
    }

    /// Mirror AI `ssh__*` tool calls (`ssh__exec`, `ssh__list_dir`, `ssh__read_file`,
    /// `ssh__tail_log`, `ssh__write_file`, `ssh__edit_file`, `ssh__upload`, `ssh__download`)
    /// from a transcript into the SSH terminal pane (and keep SFTP state synced) so the user sees
    /// every live AI remote operation directly inside the SSH workbench.
    pub fn mirror_ssh_blocks_to_terminal(&mut self, task_id: &str, blocks: &[TranscriptBlock]) -> bool {
        self.ssh
            .mirror_blocks_to_terminal(task_id, blocks, self.active_dock == ActiveDock::Ssh)
    }
}

impl SshUiState {
    pub fn resolve_term_server_prefixes(&mut self) {
        if self.servers.is_empty() || self.term_lines.is_empty() {
            return;
        }
        for line in &mut self.term_lines {
            if line.kind != SshTermLineKind::Prompt {
                continue;
            }
            for srv in &self.servers {
                let raw_pat = format!("[AI] {}:", srv.id);
                if line.text.starts_with(&raw_pat) {
                    let pretty = format!("[AI] {}@{}:", srv.username, srv.host);
                    line.text = line.text.replacen(&raw_pat, &pretty, 1);
                    break;
                }
            }
        }
    }

    pub fn mirror_blocks_to_terminal(
        &mut self,
        task_id: &str,
        blocks: &[TranscriptBlock],
        on_ssh_dock: bool,
    ) -> bool {
        if task_id.trim().is_empty() {
            return false;
        }
        let mut changed = false;
        for blk in blocks {
            let TranscriptBlock::Tool {
                seq,
                name,
                status,
                args_val,
                result_val,
                full_result,
                ..
            } = blk
            else {
                continue;
            };
            let is_exec = matches!(
                name.as_str(),
                "ssh__exec" | "ssh_exec" | "ssh_run" | "ssh_command"
            );
            let is_sftp_op = matches!(
                name.as_str(),
                "ssh__list_dir"
                    | "ssh__read_file"
                    | "ssh__tail_log"
                    | "ssh__write_file"
                    | "ssh__edit_file"
                    | "ssh__upload"
                    | "ssh__download"
            );
            if !is_exec && !is_sftp_op {
                continue;
            }

            let key = (task_id.to_owned(), *seq);
            let done_already = self.mirrored_ssh_calls.get(&key).copied();
            let is_running = status == "running";
            if done_already == Some(true) || (is_running && done_already == Some(false)) {
                continue;
            }

            let req_server = args_val["server_id"]
                .as_str()
                .or_else(|| args_val["server"].as_str())
                .or_else(|| result_val["server_id"].as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());

            let matched_srv = req_server
                .and_then(|sid| {
                    self.servers
                        .iter()
                        .find(|s| s.id == sid || s.name == sid || s.host == sid)
                })
                .or_else(|| {
                    self.selected_id
                        .as_deref()
                        .and_then(|id| self.servers.iter().find(|s| s.id == id))
                })
                .or_else(|| self.servers.first())
                .cloned();

            if let Some(ref srv) = matched_srv
                && on_ssh_dock
                && self.selected_id.is_none()
            {
                self.selected_id = Some(srv.id.clone());
            }

            let host_prefix = match matched_srv {
                Some(ref srv) => format!("{}@{}", srv.username, srv.host),
                None => req_server.unwrap_or("ssh").to_owned(),
            };

            let prompt_line: Option<String> = if is_exec {
                let command = args_val["command"]
                    .as_str()
                    .or_else(|| args_val["cmd"].as_str())
                    .map(str::trim)
                    .unwrap_or("");
                if command.is_empty() {
                    None
                } else {
                    let cwd = args_val["cwd"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("~");
                    Some(format!("[AI] {host_prefix}:{cwd}$ {command}"))
                }
            } else {
                let path = result_val["path"]
                    .as_str()
                    .or_else(|| args_val["path"].as_str())
                    .or_else(|| args_val["remote_path"].as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(".");
                let cmd_desc = match name.as_str() {
                    "ssh__list_dir" => format!("ls -la {path}  # ssh__list_dir"),
                    "ssh__read_file" => format!("cat {path}  # ssh__read_file"),
                    "ssh__tail_log" => {
                        let n = args_val["lines"].as_u64().unwrap_or(100);
                        format!("tail -n {n} {path}  # ssh__tail_log")
                    }
                    "ssh__write_file" => format!("write {path}  # ssh__write_file"),
                    "ssh__edit_file" => format!("edit {path}  # ssh__edit_file"),
                    "ssh__upload" => format!("upload -> {path}  # ssh__upload"),
                    "ssh__download" => format!("download {path}  # ssh__download"),
                    _ => format!("{name} {path}"),
                };
                Some(format!("[AI] {host_prefix}:~$ {cmd_desc}"))
            };

            let Some(prompt_text) = prompt_line else {
                continue;
            };

            if done_already.is_none() {
                self.term_lines.push(SshTermLine {
                    kind: SshTermLineKind::Prompt,
                    text: prompt_text,
                });
                changed = true;
            }

            if is_running {
                self.mirrored_ssh_calls.insert(key, false);
                continue;
            }

            let mut push_capped = |kind: SshTermLineKind, raw: &str| {
                let trimmed = raw.trim_end();
                if trimmed.is_empty() {
                    return;
                }
                let lines: Vec<&str> = trimmed.lines().collect();
                const MAX_LINES: usize = 160;
                if lines.len() > MAX_LINES {
                    let body = lines[..MAX_LINES].join("\n");
                    self.term_lines.push(SshTermLine { kind, text: body });
                    self.term_lines.push(SshTermLine {
                        kind: SshTermLineKind::Info,
                        text: format!("…（已截断，共 {} 行）", lines.len()),
                    });
                } else {
                    self.term_lines.push(SshTermLine {
                        kind,
                        text: trimmed.to_owned(),
                    });
                }
            };

            if is_exec {
                let stdout_str = result_val["stdout"]
                    .as_str()
                    .map(crate::kernel::strip_ansi_escapes)
                    .unwrap_or_default();
                let stderr_str = result_val["stderr"]
                    .as_str()
                    .map(crate::kernel::strip_ansi_escapes)
                    .unwrap_or_default();
                let err_str = result_val["error"]
                    .as_str()
                    .map(crate::kernel::strip_ansi_escapes)
                    .unwrap_or_default();
                let exit_code = result_val["exit_code"]
                    .as_i64()
                    .or_else(|| result_val["exitCode"].as_i64());

                if !stdout_str.trim().is_empty()
                    || !stderr_str.trim().is_empty()
                    || !err_str.trim().is_empty()
                {
                    push_capped(SshTermLineKind::Output, &stdout_str);
                    push_capped(SshTermLineKind::Error, &stderr_str);
                    push_capped(SshTermLineKind::Error, &err_str);
                } else if !full_result.trim().is_empty() {
                    let fallback = crate::kernel::strip_ansi_escapes(full_result);
                    push_capped(
                        if status == "error" {
                            SshTermLineKind::Error
                        } else {
                            SshTermLineKind::Output
                        },
                        &fallback,
                    );
                }
                if let Some(code) = exit_code
                    && code != 0
                {
                    self.term_lines.push(SshTermLine {
                        kind: SshTermLineKind::Info,
                        text: format!("[AI 退出码 {code}]"),
                    });
                }
            } else if name == "ssh__list_dir" {
                let resolved_path = result_val["path"]
                    .as_str()
                    .or_else(|| args_val["path"].as_str())
                    .unwrap_or(".")
                    .to_owned();
                if let Some(entries) = result_val["entries"].as_array() {
                    let mut formatted = Vec::with_capacity(entries.len());
                    let mut parsed_sftp = Vec::with_capacity(entries.len());
                    for entry in entries {
                        let ename = entry["name"].as_str().unwrap_or("");
                        if ename.is_empty() {
                            continue;
                        }
                        let kind = entry["kind"].as_str().unwrap_or("file");
                        let size = entry["size"].as_u64();
                        let tag = match kind {
                            "dir" | "directory" => "d",
                            "symlink" | "link" => "l",
                            _ => "-",
                        };
                        let suffix = if tag == "d" { "/" } else { "" };
                        let size_col = match (tag, size) {
                            ("d", _) => "<DIR>".to_owned(),
                            (_, Some(b)) if b >= 1024 * 1024 => {
                                format!("{:.1} MB", b as f64 / (1024.0 * 1024.0))
                            }
                            (_, Some(b)) if b >= 1024 => format!("{:.1} KB", b as f64 / 1024.0),
                            (_, Some(b)) => format!("{b} B"),
                            _ => String::new(),
                        };
                        formatted.push(format!("{tag}  {size_col:>9}  {ename}{suffix}"));
                        parsed_sftp.push(SshSftpEntry {
                            name: ename.to_owned(),
                            kind: kind.to_owned(),
                            size,
                        });
                    }
                    let total = result_val["total"].as_u64().unwrap_or(formatted.len() as u64);
                    let header = format!("目录 {resolved_path}（共 {total} 项）：");
                    push_capped(SshTermLineKind::Info, &header);
                    if !formatted.is_empty() {
                        push_capped(SshTermLineKind::Output, &formatted.join("\n"));
                    }
                    self.sftp_dir = resolved_path;
                    self.sftp_entries = parsed_sftp;
                } else if let Some(err) = result_val["error"].as_str() {
                    push_capped(SshTermLineKind::Error, err);
                } else if !full_result.trim().is_empty() {
                    push_capped(
                        if status == "error" {
                            SshTermLineKind::Error
                        } else {
                            SshTermLineKind::Output
                        },
                        &crate::kernel::strip_ansi_escapes(full_result),
                    );
                }
            } else if matches!(name.as_str(), "ssh__read_file" | "ssh__tail_log") {
                let content = result_val["content"]
                    .as_str()
                    .or_else(|| result_val["text"].as_str())
                    .or_else(|| result_val["lines"].as_str())
                    .map(crate::kernel::strip_ansi_escapes)
                    .unwrap_or_default();
                if !content.trim().is_empty() {
                    push_capped(SshTermLineKind::Output, &content);
                    self.sftp_preview = content;
                } else if let Some(err) = result_val["error"].as_str() {
                    push_capped(SshTermLineKind::Error, err);
                }
            } else if let Some(err) = result_val["error"].as_str() {
                push_capped(SshTermLineKind::Error, err);
            } else if let Some(bytes) = result_val["bytes_written"].as_u64() {
                self.term_lines.push(SshTermLine {
                    kind: SshTermLineKind::Info,
                    text: format!("已写入 {bytes} bytes"),
                });
            } else if !full_result.trim().is_empty() {
                push_capped(
                    if status == "error" {
                        SshTermLineKind::Error
                    } else {
                        SshTermLineKind::Info
                    },
                    &crate::kernel::strip_ansi_escapes(full_result),
                );
            }

            if self.term_lines.len() > 600 {
                let excess = self.term_lines.len() - 600;
                self.term_lines.drain(..excess);
            }
            self.mirrored_ssh_calls.insert(key, true);
            changed = true;
        }
        changed
    }
}

impl AppRuntime {

    pub fn recall_prompt(&mut self, target: PermissionTarget, item: QueuedPrompt) {
        let (draft, attachments) = match target {
            PermissionTarget::Main => (&self.draft, &mut self.composer_attachments),
            PermissionTarget::CodeChat => (&self.code_chat.draft, &mut self.code_chat.attachments),
        };
        let text = if item.text.trim().is_empty() { draft.clone() }
            else if draft.trim().is_empty() { item.text }
            else { format!("{}\n{draft}", item.text) };
        for path in item.attachments {
            if !attachments.contains(&path) {
                attachments.push(path);
            }
        }
        match target {
            PermissionTarget::Main => self.set_draft(text),
            PermissionTarget::CodeChat => self.set_code_chat_draft(text),
        }
    }

    pub fn permission_task(&self, target: PermissionTarget) -> Option<&str> {
        match target {
            PermissionTarget::Main => self.active_task_id.as_deref(),
            PermissionTarget::CodeChat => self.code_chat.task_id.as_deref(),
        }
    }

    pub fn permission_mode(&self, target: PermissionTarget) -> &str {
        if let Some(id) = self.permission_task(target) {
            self.tasks.iter().find(|task| task.task_id == id)
                .and_then(|task| task.permission_mode.as_deref())
                .filter(|mode| known_permission_mode(mode))
                .unwrap_or(DEFAULT_PERMISSION_MODE)
        } else {
            match target {
                PermissionTarget::Main => self.new_chat_permission.as_str(),
                PermissionTarget::CodeChat => self.code_chat.new_chat_permission
                    .as_deref().unwrap_or(DEFAULT_PERMISSION_MODE),
            }
        }
    }

    /// Keep older in-flight list/poll replies from rolling back a saved model.
    pub fn retain_newer_generation(&self, incoming: &mut TaskItem) {
        if let Some(current) = self.tasks.iter().find(|task| task.task_id == incoming.task_id)
            && current.updated_at > incoming.updated_at
        {
            incoming.model.clone_from(&current.model);
            incoming.provider_name.clone_from(&current.provider_name);
            incoming.reasoning_effort.clone_from(&current.reasoning_effort);
            incoming.fast_mode = current.fast_mode;
            incoming.updated_at = current.updated_at;
        }
    }

    pub fn apply_saved_generation(&mut self, task: TaskItem) {
        if let Some(current) = self.tasks.iter_mut().find(|current| current.task_id == task.task_id) {
            if task.updated_at >= current.updated_at {
                current.model = task.model;
                current.provider_name = task.provider_name;
                current.reasoning_effort = task.reasoning_effort;
                current.fast_mode = task.fast_mode;
                current.updated_at = task.updated_at;
            }
        } else {
            self.tasks.push(task);
        }
    }

    pub fn upsert_permission_task(&mut self, task: TaskItem, saved: bool) {
        if let Some(slot) = self.tasks.iter_mut().find(|slot| slot.task_id == task.task_id) {
            if saved || slot.permission_mode.is_none() {
                slot.permission_mode = task.permission_mode;
            }
        } else if saved || self.active_task_id.as_deref() == Some(task.task_id.as_str())
            || self.code_chat.task_id.as_deref() == Some(task.task_id.as_str())
        {
            self.tasks.push(task);
        }
    }

    pub fn permission_saving(&self, target: PermissionTarget) -> bool {
        self.permission_task(target).is_some_and(|id| self.saving_permissions.contains(id))
    }

    pub fn active_task(&self) -> Option<&TaskItem> {
        let tid = self.active_task_id.as_deref()?;
        self.tasks.iter().find(|t| t.task_id == tid)
    }

    pub fn is_active_running(&self) -> bool {
        self.active_task()
            .map(|t| matches!(t.status.as_str(), "running" | "queued" | "in_progress"))
            .unwrap_or(false)
    }

    /// Recompute cached transcript blocks & derived panels only when events fingerprint changes (O(1) steady-state).
    pub fn recompute_event_caches(&mut self) {
        let fp = (
            self.events.len(),
            self.events.last().map(|e| e.seq).unwrap_or(-1),
        );
        if fp == self.events_fingerprint && (!self.events.is_empty() || self.transcript_blocks.is_empty()) {
            return;
        }
        self.events_fingerprint = fp;
        self.transcript_cursor = TranscriptCursor::default();
        self.transcript_blocks.clear();
        extend_transcript(&mut self.transcript_blocks, &mut self.transcript_cursor, &self.events);
        self.refresh_derived_event_caches();
    }

    /// Reuse projected blocks and their tool/turn state when polling adds a suffix.
    /// The server may compact older deltas on completion; non-prefix snapshots must be rebuilt.
    pub fn apply_chat_events(&mut self, events: Vec<AgentEventItem>) -> bool {
        if events == self.events || events.last().map(|e| e.seq) < self.events.last().map(|e| e.seq) {
            return false;
        }
        let from = if events.starts_with(&self.events) {
            self.events.len()
        } else {
            self.transcript_blocks.clear();
            self.transcript_cursor = TranscriptCursor::default();
            0
        };
        extend_transcript(&mut self.transcript_blocks, &mut self.transcript_cursor, &events[from..]);
        self.events_fingerprint = (events.len(), events.last().map(|e| e.seq).unwrap_or(-1));
        self.events = events;
        self.refresh_derived_event_caches();
        true
    }

    fn refresh_derived_event_caches(&mut self) {
        self.cached_changes = extract_turn_changes(&self.events);
        self.cached_approvals = extract_pending_approvals(&self.events);
        self.cached_plan = extract_latest_plan(&self.events);
        self.cached_notes = extract_note_proposals(&self.events);
        self.cached_context = extract_context_usage(&self.events);
        let tid = self.active_task_id.as_deref().unwrap_or("");
        self.cached_visuals = extract_visual_evidence(&self.events, tid);

        // Refresh selectable transcript buffer when user is in free-selection mode
        if self.select_mode {
            self.sync_select_editor();
        }
    }

    pub fn sync_select_editor(&mut self) {
        let mut buf = String::new();
        for blk in &self.transcript_blocks {
            match blk {
                TranscriptBlock::User { text, .. } => {
                    buf.push_str("【用户】\n");
                    buf.push_str(text);
                    buf.push_str("\n\n");
                }
                TranscriptBlock::Assistant { text, .. } if !text.trim().is_empty() => {
                    buf.push_str("【QuickAgent】\n");
                    buf.push_str(text);
                    buf.push_str("\n\n");
                }
                TranscriptBlock::Tool {
                    meta,
                    name,
                    result_preview,
                    ..
                } if !result_preview.is_empty() => {
                    buf.push_str(&format!("[工具: {} ({name})]\n{result_preview}\n\n", meta.title));
                }
                _ => {}
            }
        }
        self.select_editor = text_editor::Content::with_text(&buf);
    }

    pub fn composer_task(&self, target: PermissionTarget) -> Option<&TaskItem> {
        let id = self.permission_task(target)?;
        self.tasks.iter().find(|task| task.task_id == id)
    }

    pub fn composer_generation(&self, target: PermissionTarget) -> ChatGeneration {
        let mut pick = if self.permission_task(target).is_some() {
            let Some(task) = self.composer_task(target) else { return ChatGeneration::default(); };
            ChatGeneration {
                provider: task.provider_name.clone().unwrap_or_default(),
                model: task.model.clone(),
                effort: task.reasoning_effort.clone().unwrap_or_default(),
                fast: task.fast_mode,
            }
        } else if let Some(summary) = &self.settings_summary {
            ChatGeneration {
                provider: summary.orchestrator_provider.clone(),
                model: summary.orchestrator_model.clone(),
                effort: summary.reasoning_effort.clone(),
                fast: summary.fast_mode,
            }
        } else {
            return ChatGeneration::default();
        };
        if let Some(option) = self.generation_capability(&pick) {
            pick.provider = option.provider_id.clone();
            pick.effort = resolve_effort(
                Some(&pick.effort), &option.reasoning_efforts, option.default_effort.as_deref(),
            );
            pick.fast &= option.fast_mode;
        }
        pick
    }

    pub fn generation_capability(&self, pick: &ChatGeneration) -> Option<&ModelOption> {
        let mut matches = self.settings_summary.as_ref()?.models.iter().filter(|option| {
            option.model_id == pick.model
                && (pick.provider.is_empty() || option.provider_id == pick.provider)
        });
        let first = matches.next()?;
        (matches.next().is_none()).then_some(first)
    }

    /// Resuming a saved conversation lets the kernel use its stored configuration.
    /// The first send carries the draft selection even if saving defaults is still in flight.
    pub fn new_turn_generation(&self, target: PermissionTarget) -> Option<ChatGeneration> {
        if self.permission_task(target).is_none() {
            return self.settings_summary.as_ref().map(|_| self.composer_generation(target));
        }
        self.composer_task(target)
            .filter(|task| task.status == "draft" && !task.model.is_empty())
            .map(|_| self.composer_generation(target))
    }

    pub fn model_saving(&self, target: PermissionTarget) -> bool {
        self.permission_task(target).is_some_and(|id| self.saving_models.contains(id))
    }

    /// Resolve the Observer's active `(provider, model)` (falling back to main orchestrator model)
    /// and its valid reasoning effort strictly against that model's declared capabilities.
    pub fn resolved_observer_model_and_effort(&self) -> (String, String, bool, String) {
        let cfg = self.observer.state.as_ref().map(|s| &s.config);
        let explicit_p = cfg
            .and_then(|c| c.provider.as_deref())
            .filter(|s| !s.trim().is_empty());
        let explicit_m = cfg
            .and_then(|c| c.model.as_deref())
            .filter(|s| !s.trim().is_empty());
        let is_follow_main = explicit_m.is_none();
        let (prov, model) = if let Some(m) = explicit_m {
            (explicit_p.unwrap_or("").to_owned(), m.to_owned())
        } else {
            let main = self.composer_generation(PermissionTarget::Main);
            (main.provider, main.model)
        };
        let eff_raw = cfg
            .and_then(|c| c.reasoning_effort.as_deref())
            .filter(|s| !s.trim().is_empty());
        let main = is_follow_main.then(|| self.composer_generation(PermissionTarget::Main));
        let effort = if let Some(opt) = self
            .settings_summary
            .as_ref()
            .and_then(|s| s.find_model(&prov, &model))
        {
            resolve_effort(
                eff_raw.or_else(|| main.as_ref().map(|pick| pick.effort.as_str())),
                &opt.reasoning_efforts,
                opt.default_effort.as_deref(),
            )
        } else {
            eff_raw.unwrap_or("").to_owned()
        };
        (prov, model, is_follow_main, effort)
    }

    pub fn set_code_chat_draft(&mut self, text: impl Into<String>) {
        let s = text.into();
        self.code_chat.draft_editor = text_editor::Content::with_text(&s);
        self.code_chat.draft = s;
    }

    /// True when the active session is a normal user session that can bind a Blueprint Observer.
    pub fn can_observe_active_task(&self) -> bool {
        if self.hero_mode {
            return false;
        }
        let Some(task) = self.active_task() else {
            return false;
        };
        let title = task.title.as_deref().unwrap_or("");
        !title.starts_with("[观察者]")
    }

    /// Whether the Blueprint Observer is switched ON for the currently active session (`watched_task_id`).
    pub fn observer_enabled_for_active(&self) -> bool {
        if !self.can_observe_active_task() {
            return false;
        }
        let Some(tid) = self.active_task_id.as_deref() else {
            return false;
        };
        if let Some(&explicit) = self.observer.enabled_sessions.get(tid) {
            return explicit;
        }
        self.observer
            .state
            .as_ref()
            .map(|s| s.config.enabled && s.link.observer_task_id.is_some())
            .unwrap_or(false)
    }

    pub fn observer_is_running(&self) -> bool {
        if self.observer.sending {
            return true;
        }
        let Some(obs_tid) = self
            .observer
            .state
            .as_ref()
            .and_then(|s| s.link.observer_task_id.as_deref())
        else {
            return false;
        };
        self.tasks
            .iter()
            .find(|t| t.task_id == obs_tid)
            .map(|t| t.is_running())
            .unwrap_or(false)
    }

    pub fn push_toast(&mut self, text: impl Into<String>, is_error: bool) -> u64 {
        let id = self.next_toast_id;
        self.next_toast_id += 1;
        self.toasts.push(ToastNotice {
            id,
            text: text.into(),
            is_error,
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
        id
    }

    pub(crate) fn workspace_columns(&self) -> WorkspaceColumns {
        let home = self.active_dock == ActiveDock::Home;
        let collapsed = home && self.sidebar_collapsed && !self.editor_overview;
        let inspector = home && (self.editor_overview || (!self.hero_mode && self.right_open));
        let companion = self.supports_code_chat_dock() && self.code_chat.open;
        WorkspaceColumns::fit(
            self.window_width,
            if collapsed { COLLAPSED_WIDTH } else { 0.0 },
            (home && !collapsed).then_some(self.sidebar_width),
            if inspector {
                Some(self.right_panel_width)
            } else if companion {
                Some(self.right_panel_width.max(MIN_COMPANION_WIDTH))
            } else {
                None
            },
            self.prefer_left_panel,
        )
    }

    /// The chat and editor keep a stable layout width when the visible column becomes a sliver.
    pub fn center_content_width(&self) -> f32 {
        let columns = self.workspace_columns();
        if self.editor_overview && self.active_dock == ActiveDock::Home {
            return (columns.right.max(MIN_INSPECTOR_WIDTH) - 52.0).max(200.0);
        }
        let avail = (columns.center.max(MIN_CENTER_LAYOUT) - 64.0).min(860.0);
        (avail / 8.0).floor() * 8.0
    }
}

#[cfg(test)]
mod ssh_mirror_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mirrors_ssh_list_dir_and_resolves_server_id_prefix() {
        let mut ssh = SshUiState::default();
        let blocks = vec![TranscriptBlock::Tool {
            seq: 10,
            call_id: "c1".into(),
            name: "ssh__list_dir".into(),
            meta: classify_tool("ssh__list_dir", &json!({"path": "/opt/rag-go"}), &Value::Null, "done", None),
            status: "done".into(),
            args_val: json!({"server_id": "srv-uuid-201", "path": "/opt/rag-go"}),
            result_val: json!({
                "server_id": "srv-uuid-201",
                "path": "/opt/rag-go",
                "total": 2,
                "entries": [
                    {"name": "bin", "kind": "dir"},
                    {"name": "run-linux.sh", "kind": "file", "size": 2048}
                ]
            }),
            full_args: String::new(),
            full_result: String::new(),
            result_preview: String::new(),
        }];

        // Mirror before servers arrive -> temporarily shows UUID, syncs SFTP entries
        assert!(ssh.mirror_blocks_to_terminal("task-1", &blocks, true));
        assert_eq!(ssh.sftp_dir, "/opt/rag-go");
        assert_eq!(ssh.sftp_entries.len(), 2);
        assert!(ssh.term_lines[0].text.contains("[AI] srv-uuid-201:~$ ls -la /opt/rag-go"));
        assert!(ssh.term_lines.iter().any(|l| l.text.contains("run-linux.sh")));

        // Once servers load, UUID prefix resolves cleanly to username@host
        ssh.servers.push(SshServerItem {
            id: "srv-uuid-201".into(),
            name: "服务器3 A100".into(),
            host: "10.10.10.201".into(),
            port: 22,
            username: "root".into(),
            auth_type: "password".into(),
            key_path: None,
            env_tier: "dev".into(),
            require_approval: false,
            default_dir: None,
            host_key_fingerprint: None,
        });
        ssh.resolve_term_server_prefixes();
        assert!(ssh.term_lines[0].text.starts_with("[AI] root@10.10.10.201:~$ "));
    }
}
