//! Central Elm-architecture state, `Message` definitions, 60+ tool title mappings,
//! and O(1) fingerprinted transcript projection for `quickagent-iced`.

use crate::kernel::*;
use crate::theme::PaperTone;
use crate::tool_format::{ToolDisplayMeta, classify_tool};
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
    let mut blocks: Vec<TranscriptBlock> = Vec::new();
    let mut tool_index_by_call: HashMap<String, usize> = HashMap::new();
    let mut turn: usize = 0;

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
                let attachments = extract_user_attachments(ev);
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
                });
            }
            "assistant" | "assistant/message" => {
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
                        let new_status = if is_err { "error" } else { "done" };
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

    blocks
}

// =========================================================================
// MESSAGES
// =========================================================================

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
        events: Vec<AgentEventItem>,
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
    ToggleReasoningExpand(i64),
    TogglePlanExpand,
    SelectEditorAction(text_editor::Action),
    ChatScrolled {
        offset_y: f32,
        content_height: f32,
        viewport_height: f32,
    },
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
    ToggleFastMode(ModelPickerTarget),
    SelectModel(String, String),
    TogglePermMenu,
    SelectPermissionMode(String),
    ToggleRiskAcknowledge,
    CancelRiskConfirm,
    ConfirmFullAccess,
    PickAttachment,
    AttachmentsPicked(Vec<String>),
    RemoveAttachment(usize),
    ApplyAutocomplete(String),
    WorkspaceFileMatches(Vec<String>),
    SendStarterPrompt(String),
    PopNextQueuedPrompt,
    RemoveQueuedPrompt(usize),
    PromptSent {
        task_id: String,
        result: Result<(), String>,
    },

    // Right Panel (Diff / File Preview)
    SelectDiffFile(usize, String),
    DiffLoaded(String, Result<FileDiff, String>),
    LoadWorkspaceFiles,
    WorkspaceFilesLoaded(Vec<String>),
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
    PreviewToggleEditMode,
    PreviewEditorAction(text_editor::Action),
    PreviewSaveActiveFile,
    PreviewFileSaved(String, Result<PatchDocResponse, String>),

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
    CodeChatSent {
        task_id: String,
        result: Result<(), String>,
    },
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
}

#[derive(Debug)]
pub struct OpenPreviewTab {
    pub path: String,
    pub doc: Option<WorkspaceDoc>,
    pub(crate) syntax: std::cell::RefCell<crate::preview_syntax::PreviewSyntax>,
    pub highlight_lines: Option<(usize, usize)>,
    pub is_image: bool,
    pub is_svg: bool,
    pub image_path: Option<std::path::PathBuf>,
    pub markdown_source: bool,
    pub edit_mode: bool,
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

    // Visual & prefs
    pub scale_factor: f32,
    pub window_width: f32,
    pub window_height: f32,
    pub sidebar_width: f32,
    pub right_panel_width: f32,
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
    pub transcript_blocks: Vec<TranscriptBlock>,
    pub cached_changes: Vec<TurnChangeSummary>,
    pub cached_approvals: Vec<PendingApproval>,
    pub cached_plan: Vec<PlanStepItem>,
    pub cached_notes: Vec<NoteProposalItem>,
    pub cached_context: Option<ContextUsageSummary>,
    pub cached_visuals: Vec<VisualEvidenceItem>,
    pub visual_cache_paths: HashMap<String, std::path::PathBuf>,
    pub dismissed_notes: HashSet<String>,
    pub expanded_tools: HashSet<i64>,
    pub toggled_json_paths: HashSet<String>,
    pub expanded_reasoning: HashSet<i64>,
    pub plan_expanded: Option<bool>,
    pub visible_limit: usize,
    pub chat_scroll_content_h: f32,
    pub pending_scroll_anchor: Option<f32>,
    pub chat_scrolled_away: bool,

    // Native free text selection mode (real mouse-drag selectable text_editor!)
    pub select_mode: bool,
    pub select_editor: text_editor::Content,

    // Composer (G08 multiline adaptive text_editor + hero workspace switcher)
    pub draft: String,
    pub draft_editor: text_editor::Content,
    pub session_drafts: HashMap<String, String>,
    pub queued_prompts: Vec<String>,
    pub composer_attachments: Vec<String>,
    pub permission_mode: String,
    pub reasoning_effort: String,
    pub fast_mode: bool,
    pub model_picker: ModelPickerPopoverState,
    pub workspace_menu_open: bool,
    pub model_menu_open: bool,
    pub perm_menu_open: bool,
    pub risk_confirm_open: bool,
    pub risk_acknowledged: bool,
    pub slash_commands: Vec<(String, String)>,
    pub file_suggestions: Vec<String>,
    pub sending: bool,

    // Right inspector state (G07 multi-tab file preview + #L line highlight)
    pub selected_diff_path: String,
    pub active_diff: Option<FileDiff>,
    pub workspace_files: Vec<String>,
    pub open_preview_tabs: Vec<OpenPreviewTab>,
    pub active_preview_idx: usize,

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
        self.transcript_blocks = build_transcript_blocks(&self.events);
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

    /// Resolve the active main/companion model's valid reasoning effort strictly
    /// against its declared `reasoning_efforts` (empty when model has no thinking levels).
    pub fn resolved_main_effort(&self) -> String {
        let Some(summary) = self.settings_summary.as_ref() else {
            return String::new();
        };
        let Some(opt) = summary.active_model() else {
            return String::new();
        };
        let pref = if !self.reasoning_effort.is_empty() {
            Some(self.reasoning_effort.as_str())
        } else if !summary.reasoning_effort.is_empty() {
            Some(summary.reasoning_effort.as_str())
        } else {
            None
        };
        resolve_effort(pref, &opt.reasoning_efforts, opt.default_effort.as_deref())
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
        } else if let Some(s) = self.settings_summary.as_ref() {
            (s.orchestrator_provider.clone(), s.orchestrator_model.clone())
        } else {
            (String::new(), String::new())
        };
        let eff_raw = cfg
            .and_then(|c| c.reasoning_effort.as_deref())
            .filter(|s| !s.trim().is_empty());
        let effort = if let Some(opt) = self
            .settings_summary
            .as_ref()
            .and_then(|s| s.find_model(&prov, &model))
        {
            resolve_effort(
                eff_raw.or(if is_follow_main {
                    Some(self.reasoning_effort.as_str())
                } else {
                    None
                }),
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

    /// Responsive centered width for the middle Chat column, adapting automatically
    /// to live window size and draggable left/right panel widths.
    pub fn center_content_width(&self) -> f32 {
        let dock_w = 48.0;
        let left_w = if self.active_dock == ActiveDock::Home {
            if self.sidebar_collapsed {
                40.0
            } else {
                self.sidebar_width + 10.0
            }
        } else {
            0.0
        };
        let right_w = if self.active_dock == ActiveDock::Home
            && !self.hero_mode
            && (self.observer.open || self.right_open)
        {
            self.right_panel_width + 10.0
        } else {
            0.0
        };
        let avail = (self.window_width - dock_w - left_w - right_w - 64.0).max(320.0);
        let clamped = avail.min(860.0);
        ((clamped / 8.0).floor() * 8.0).max(320.0)
    }
}
