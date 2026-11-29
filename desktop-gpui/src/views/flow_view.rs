//! 1:1 GPUI translation of `frontend/src/components/FlowView.tsx` + `FlowNode.tsx`
//! + `frontend/src/flowGraph.ts`.
//!
//! Features:
//! - Top bar with Turn Selector pills (`第 1 轮`, `第 2 轮`, ...), turn summary (`完成 · N 步 · M 次工具 · Xs`),
//!   live status badge, and zoom/reset controls (`−`, `100%`, `+`, `回到开头`).
//! - Interactive pan & zoom canvas with native GPU Bezier curve edges + dashed branch curves +
//!   arrowheads drawn via `gpui::canvas` + `PathBuilder`.
//! - Structured `FlowNode` cards (`请求` / `步骤` / `函数调用` / `回复` / `结束`) folding tools,
//!   program runs, subagents, and interjections with tone-colored tool chips.
//! - Right-side Node Inspector Drawer (`360px`) showing user prompt, assistant reasoning (`思考`) +
//!   native Markdown answer (`写下的话` with clickable workspace links), full pretty-printed JSON
//!   tool arguments & outputs, program source code, and ending details.

use crate::{
    app::QuickAgentApp,
    components::markdown::render_markdown_document,
    kernel::{AgentEventItem, format_duration_ms},
    theme::QuickPalette,
};
use gpui::{
    AnyElement, Bounds, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, PathBuilder,
    Pixels, Point, StatefulInteractiveElement as _, Styled as _, canvas, div,
    prelude::FluentBuilder as _, px,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub const FLOW_WIDTH: f32 = 340.0;
pub const FLOW_GAP: f32 = 22.0;
pub const FLOW_INDENT: f32 = 40.0;
const DEEPEST_INDENT: usize = 4;

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowStatus {
    Pending,
    Running,
    Done,
    Failed,
    Interrupted,
}

impl FlowStatus {
    fn label(self) -> &'static str {
        match self {
            Self::Pending => "等待",
            Self::Running => "进行中",
            Self::Done => "完成",
            Self::Failed => "失败",
            Self::Interrupted => "已中断",
        }
    }

    fn color(self, p: QuickPalette) -> Hsla {
        match self {
            Self::Done => p.sprout_strong,
            Self::Running => p.amber,
            Self::Failed => p.danger,
            Self::Interrupted => p.amber,
            Self::Pending => p.text_muted,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowKind {
    Request,
    Step,
    Call,
    Reply,
    End,
}

impl FlowKind {
    fn card_height(self) -> f32 {
        match self {
            Self::Request => 106.0,
            Self::Step => 108.0,
            Self::Call => 96.0,
            Self::Reply => 104.0,
            Self::End => 66.0,
        }
    }

    fn short_label(self) -> &'static str {
        match self {
            Self::Request => "请求",
            Self::Step => "步骤",
            Self::Call => "函数调用",
            Self::Reply => "回复",
            Self::End => "结束",
        }
    }

    fn drawer_label(self) -> &'static str {
        match self {
            Self::Request => "用户请求",
            Self::Step => "AI 步骤",
            Self::Call => "函数调用",
            Self::Reply => "回复",
            Self::End => "结束",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FlowTone {
    Read,
    Edit,
    Run,
    Search,
    Task,
    Agent,
    Context,
    Web,
    Neutral,
}

impl FlowTone {
    fn classify(name: &str) -> Self {
        let lower = name.to_lowercase();
        if lower.starts_with("exec_command")
            || lower.starts_with("write_stdin")
            || lower.starts_with("run_program")
            || lower.starts_with("run_project_script")
            || lower.starts_with("install_dependencies")
            || lower.starts_with("run_readonly_command")
            || lower.starts_with("process_")
        {
            Self::Run
        } else if ["write", "edit", "replace", "apply", "patch", "create", "rename", "mkdir", "delete"]
            .iter()
            .any(|k| lower.contains(k))
        {
            Self::Edit
        } else if ["search", "grep", "glob", "find", "list_"]
            .iter()
            .any(|k| lower.contains(k))
        {
            Self::Search
        } else if ["agent", "delegate", "handoff"]
            .iter()
            .any(|k| lower.contains(k))
        {
            Self::Agent
        } else if ["task", "plan", "step"].iter().any(|k| lower.contains(k)) {
            Self::Task
        } else if ["skill", "context", "memory", "remember", "history", "asset", "compact"]
            .iter()
            .any(|k| lower.contains(k))
        {
            Self::Context
        } else if ["web", "http", "browser", "fetch", "url"]
            .iter()
            .any(|k| lower.contains(k))
        {
            Self::Web
        } else if ["read", "cat", "open", "attachment", "inspect"]
            .iter()
            .any(|k| lower.contains(k))
        {
            Self::Read
        } else {
            Self::Neutral
        }
    }

    fn word(self) -> &'static str {
        match self {
            Self::Read => "读取",
            Self::Edit => "修改",
            Self::Run => "运行",
            Self::Search => "搜索",
            Self::Task => "任务",
            Self::Agent => "子代理",
            Self::Context => "上下文",
            Self::Web => "网络",
            Self::Neutral => "工具",
        }
    }

    fn color(self, p: QuickPalette) -> Hsla {
        match self {
            Self::Read => gpui::rgb(0x2563eb).into(),
            Self::Edit => gpui::rgb(0x059669).into(),
            Self::Run => gpui::rgb(0xd97706).into(),
            Self::Search => gpui::rgb(0x7c3aed).into(),
            Self::Agent => gpui::rgb(0xdb2777).into(),
            Self::Web => gpui::rgb(0x0891b2).into(),
            Self::Task | Self::Context | Self::Neutral => p.text_secondary,
        }
    }
}

#[derive(Clone, Debug)]
pub struct FlowToolDetail {
    pub name: String,
    pub tone: FlowTone,
    pub arguments: String,
    pub result_text: Option<String>,
    pub is_error: bool,
    pub file_path: Option<String>,
}

#[derive(Clone, Debug)]
pub struct FlowProgramDetail {
    pub event: String,
    pub title: String,
    pub source: String,
    pub output: String,
    pub failed: bool,
}

#[derive(Clone, Debug)]
pub struct FlowNode {
    pub id: String,
    pub parent: Option<String>,
    pub kind: FlowKind,
    pub title: String,
    pub summary: String,
    pub meta: String,
    pub status: FlowStatus,
    pub user_text: String,
    pub reasoning: String,
    pub assistant_text: String,
    pub tools: Vec<FlowToolDetail>,
    pub programs: Vec<FlowProgramDetail>,
    pub work_label: String,
    pub chips: Vec<(String, FlowTone)>,
    pub failed_count: usize,
    pub end_note: String,
}

#[derive(Clone, Debug)]
pub struct FlowEdge {
    pub source: String,
    pub target: String,
    pub branch: bool,
    pub status: FlowStatus,
}

#[derive(Clone, Debug)]
pub struct FlowTurn {
    pub turn: usize,
    pub title: String,
    pub status: FlowStatus,
    pub steps: usize,
    pub tools: usize,
    pub duration_ms: Option<i64>,
}

#[derive(Clone, Debug, Default)]
pub struct FlowGraph {
    pub nodes: Vec<FlowNode>,
    pub edges: Vec<FlowEdge>,
}

#[derive(Clone, Copy, Debug)]
pub struct FlowPlacement {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

fn plain_headline(raw: &str, max_chars: usize) -> String {
    let body = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .find(|l| !l.starts_with('#') && !l.starts_with('>') && !l.starts_with('|'))
        .or_else(|| raw.lines().map(str::trim).find(|l| !l.is_empty()))
        .unwrap_or("");
    let cleaned = body
        .trim_start_matches('#')
        .trim_start_matches(['-', '*', '+', ' '])
        .replace("**", "")
        .replace('`', "");
    let compact: String = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = compact.chars().take(max_chars).collect();
    if compact.chars().count() > max_chars {
        out.push('…');
    }
    out
}

fn pretty_json(raw: &str) -> String {
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|v| serde_json::to_string_pretty(&v).ok())
        .unwrap_or_else(|| raw.to_owned())
}

fn program_title(ev_name: &str) -> &'static str {
    match ev_name {
        "started" | "program/started" => "运行程序",
        "invalid" | "program/invalid" => "程序无效",
        "failed" | "program/failed" => "程序失败",
        "question" | "program/question" => "程序提问",
        "paused" | "program/paused" => "程序已暂停",
        "result_invalid" | "program/result_invalid" => "返回值无效",
        "module_loaded" | "program/module_loaded" => "加载模块",
        "module_fix" | "program/module_fix" => "修复模块",
        "visual_completed" | "program/visual_completed" => "视觉核对",
        _ => "程序执行",
    }
}

fn normalize_ms(ts: i64) -> i64 {
    if ts > 0 && ts < 1_000_000_000_000 {
        ts * 1000
    } else {
        ts
    }
}

fn group_events_by_turn(events: &[AgentEventItem]) -> Vec<(usize, Vec<&AgentEventItem>)> {
    let mut groups: Vec<(usize, Vec<&AgentEventItem>)> = Vec::new();
    let mut next_turn = 1usize;

    for ev in events {
        if ev.event_type == "turn/start" {
            let t = ev.data["turn"]
                .as_u64()
                .map(|n| n as usize)
                .unwrap_or(next_turn);
            next_turn = t + 1;
            groups.push((t, vec![ev]));
            continue;
        }
        if ev.event_type == "user/message" {
            let need_new = groups
                .last()
                .map(|(_, list)| list.iter().any(|e| e.event_type == "user/message"))
                .unwrap_or(true);
            if need_new {
                let t = next_turn;
                next_turn += 1;
                groups.push((t, vec![ev]));
                continue;
            }
        }
        if groups.is_empty() {
            let t = next_turn;
            next_turn += 1;
            groups.push((t, vec![ev]));
        } else if let Some((_, list)) = groups.last_mut() {
            list.push(ev);
        }
    }
    groups
}

pub fn build_flow_turns(events: &[AgentEventItem]) -> Vec<FlowTurn> {
    group_events_by_turn(events)
        .into_iter()
        .map(|(turn, list)| {
            let user_ev = list.iter().find(|e| e.event_type == "user/message");
            let end_ev = list.iter().rev().find(|e| e.event_type == "turn/end");
            let title = user_ev
                .map(|e| plain_headline(&e.message_text(), 42))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("第 {turn} 轮"));
            let status = match end_ev.and_then(|e| e.data["reason"].as_str()) {
                None => FlowStatus::Running,
                Some("completed") => FlowStatus::Done,
                Some("error") => FlowStatus::Failed,
                Some(_) => FlowStatus::Interrupted,
            };
            let steps = list
                .iter()
                .filter(|e| e.event_type == "assistant/message")
                .count();
            let tools = list
                .iter()
                .filter(|e| e.event_type == "tool/call")
                .count();
            let first_ts = list.iter().find(|e| e.time > 0).map(|e| normalize_ms(e.time));
            let last_ts = list
                .iter()
                .rev()
                .find(|e| e.time > 0)
                .map(|e| normalize_ms(e.time));
            let duration_ms = end_ev
                .and_then(|e| e.data["duration_ms"].as_i64())
                .or_else(|| match (first_ts, last_ts) {
                    (Some(a), Some(b)) if b >= a => Some(b - a),
                    _ => None,
                });
            FlowTurn {
                turn,
                title,
                status,
                steps,
                tools,
                duration_ms,
            }
        })
        .collect()
}

pub fn build_flow_graph(events: &[AgentEventItem], turn: usize) -> FlowGraph {
    let groups = group_events_by_turn(events);
    let Some((_, list)) = groups.into_iter().find(|(t, _)| *t == turn) else {
        return FlowGraph::default();
    };

    // Index tool/result events by call_id so every tool call shows its exact output & error flag.
    let mut results_by_id: HashMap<&str, (String, bool)> = HashMap::new();
    for ev in &list {
        if ev.event_type == "tool/result"
            && let Some(cid) = ev.data["call_id"].as_str()
        {
            let text = ev.data["content"]
                .as_str()
                .or_else(|| ev.data["output"].as_str())
                .or_else(|| ev.data["result"].as_str())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    serde_json::to_string_pretty(&ev.data["result"])
                        .or_else(|_| serde_json::to_string_pretty(&ev.data))
                        .unwrap_or_default()
                });
            let is_err = ev.data["is_error"].as_bool().unwrap_or(false)
                || ev.data["isError"].as_bool().unwrap_or(false)
                || ev.data["error"].is_string();
            results_by_id.insert(cid, (text, is_err));
        }
    }

    let mut nodes: Vec<FlowNode> = Vec::new();
    let mut edges: Vec<FlowEdge> = Vec::new();
    let mut counter = 0usize;
    let mut next_id = || {
        let id = format!("{turn}:{counter}");
        counter += 1;
        id
    };

    let end_ev = list.iter().rev().find(|e| e.event_type == "turn/end");
    let turn_status = match end_ev.and_then(|e| e.data["reason"].as_str()) {
        None => FlowStatus::Running,
        Some("completed") => FlowStatus::Done,
        Some("error") => FlowStatus::Failed,
        Some(_) => FlowStatus::Interrupted,
    };

    let asked = list.iter().find(|e| e.event_type == "user/message");
    let user_text = asked.map(|e| e.message_text()).unwrap_or_default();
    let req_id = next_id();
    nodes.push(FlowNode {
        id: req_id.clone(),
        parent: None,
        kind: FlowKind::Request,
        title: {
            let h = plain_headline(&user_text, 56);
            if h.is_empty() {
                format!("第 {turn} 轮请求")
            } else {
                h
            }
        },
        summary: String::new(),
        meta: format!("第 {turn} 轮"),
        status: turn_status,
        user_text,
        reasoning: String::new(),
        assistant_text: String::new(),
        tools: Vec::new(),
        programs: Vec::new(),
        work_label: String::new(),
        chips: Vec::new(),
        failed_count: 0,
        end_note: String::new(),
    });

    // Fold events into Step bundles (1:1 with `bundles()` in `flowGraph.ts`).
    struct StepAcc {
        step_num: usize,
        reasoning: String,
        text: String,
        tools: Vec<FlowToolDetail>,
        programs: Vec<FlowProgramDetail>,
        calls: Vec<(String, String, String, FlowStatus)>,
    }

    let mut steps: Vec<StepAcc> = Vec::new();
    let mut step_counter = 0usize;
    for ev in &list {
        match ev.event_type.as_str() {
            "assistant/message" => {
                step_counter += 1;
                let mut reasoning = String::new();
                if let Some(parts) = ev.data["message"]["content"].as_array() {
                    for part in parts {
                        if matches!(part["type"].as_str(), Some("reasoning" | "thinking"))
                            && let Some(t) = part["text"].as_str()
                        {
                            if !reasoning.is_empty() {
                                reasoning.push('\n');
                            }
                            reasoning.push_str(t);
                        }
                    }
                }
                if reasoning.is_empty()
                    && let Some(r) = ev.data["reasoning"].as_str()
                {
                    reasoning = r.to_owned();
                }
                steps.push(StepAcc {
                    step_num: step_counter,
                    reasoning,
                    text: ev.message_text(),
                    tools: Vec::new(),
                    programs: Vec::new(),
                    calls: Vec::new(),
                });
            }
            "tool/call" => {
                if steps.is_empty() {
                    step_counter += 1;
                    steps.push(StepAcc {
                        step_num: step_counter,
                        reasoning: String::new(),
                        text: String::new(),
                        tools: Vec::new(),
                        programs: Vec::new(),
                        calls: Vec::new(),
                    });
                }
                let name = ev.data["name"].as_str().unwrap_or("tool").to_owned();
                let raw_args = if let Some(s) = ev.data["arguments"].as_str() {
                    s.to_owned()
                } else {
                    serde_json::to_string(&ev.data["arguments"]).unwrap_or_default()
                };
                let parsed = serde_json::from_str::<Value>(&raw_args).ok();
                let file_path = parsed.as_ref().and_then(|v| {
                    v["path"]
                        .as_str()
                        .or_else(|| v["paths"][0].as_str())
                        .map(str::to_owned)
                });
                let cid = ev.data["call_id"].as_str().unwrap_or("");
                let (result_text, is_error) = results_by_id
                    .get(cid)
                    .map(|(txt, err)| (Some(txt.clone()), *err))
                    .unwrap_or((None, false));
                let tone = FlowTone::classify(&name);
                if let Some(acc) = steps.last_mut() {
                    acc.tools.push(FlowToolDetail {
                        name,
                        tone,
                        arguments: pretty_json(&raw_args),
                        result_text,
                        is_error,
                        file_path,
                    });
                }
            }
            ty if ty.starts_with("program/") => {
                if steps.is_empty() {
                    step_counter += 1;
                    steps.push(StepAcc {
                        step_num: step_counter,
                        reasoning: String::new(),
                        text: String::new(),
                        tools: Vec::new(),
                        programs: Vec::new(),
                        calls: Vec::new(),
                    });
                }
                let failed = matches!(
                    ty,
                    "program/failed" | "program/invalid" | "program/result_invalid"
                );
                let source = ev.data["source"]
                    .as_str()
                    .or_else(|| ev.data["code"].as_str())
                    .unwrap_or("")
                    .to_owned();
                let output = ev.data["output"]
                    .as_str()
                    .or_else(|| ev.data["message"].as_str())
                    .or_else(|| ev.data["error"].as_str())
                    .unwrap_or("")
                    .to_owned();
                if let Some(acc) = steps.last_mut() {
                    acc.programs.push(FlowProgramDetail {
                        event: ty.to_owned(),
                        title: program_title(ty).to_owned(),
                        source,
                        output,
                        failed,
                    });
                }
            }
            "frame/call" | "call/start" => {
                if let Some(acc) = steps.last_mut() {
                    let cname = ev.data["name"]
                        .as_str()
                        .or_else(|| ev.data["function"].as_str())
                        .unwrap_or("call")
                        .to_owned();
                    let desc = ev.data["description"].as_str().unwrap_or("").to_owned();
                    let meta = ev.data["line"]
                        .as_u64()
                        .map(|l| format!("第 {l} 行"))
                        .unwrap_or_else(|| "子调用".into());
                    let st = if ev.data["error"].is_string() {
                        FlowStatus::Failed
                    } else {
                        FlowStatus::Done
                    };
                    acc.calls.push((cname, desc, meta, st));
                }
            }
            _ => {}
        }
    }

    let mut spine_id = req_id.clone();
    let last_reply_idx = steps
        .iter()
        .rposition(|s| !s.text.trim().is_empty() && s.programs.is_empty());

    for (idx, acc) in steps.into_iter().enumerate() {
        let is_reply = Some(idx) == last_reply_idx;
        let failed_count = acc.tools.iter().filter(|t| t.is_error).count()
            + acc.programs.iter().filter(|p| p.failed).count();
        let has_pending_tool = acc.tools.iter().any(|t| t.result_text.is_none());
        let status = if failed_count > 0 {
            FlowStatus::Failed
        } else if has_pending_tool && turn_status == FlowStatus::Running {
            FlowStatus::Running
        } else {
            FlowStatus::Done
        };

        let mut tone_counts: Vec<(FlowTone, usize)> = Vec::new();
        let mut chips: Vec<(String, FlowTone)> = Vec::new();
        for t in &acc.tools {
            if let Some(entry) = tone_counts.iter_mut().find(|(tn, _)| *tn == t.tone) {
                entry.1 += 1;
            } else {
                tone_counts.push((t.tone, 1));
            }
            if chips.len() < 8 && !chips.iter().any(|(n, _)| n == &t.name) {
                chips.push((t.name.clone(), t.tone));
            }
        }
        for pg in &acc.programs {
            if let Some(entry) = tone_counts.iter_mut().find(|(tn, _)| *tn == FlowTone::Run) {
                entry.1 += 1;
            } else {
                tone_counts.push((FlowTone::Run, 1));
            }
            if chips.len() < 8 && !chips.iter().any(|(n, _)| n == &pg.title) {
                chips.push((pg.title.clone(), FlowTone::Run));
            }
        }
        let work_label = tone_counts
            .iter()
            .map(|(tn, cnt)| {
                if *cnt > 1 {
                    format!("{} ×{cnt}", tn.word())
                } else {
                    tn.word().to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join(" · ");

        let thought_head = plain_headline(&acc.reasoning, 60);
        let text_head = plain_headline(&acc.text, 64);
        let (kind, title, summary) = if is_reply {
            (FlowKind::Reply, text_head, String::new())
        } else {
            let t = if !thought_head.is_empty() {
                thought_head.clone()
            } else if !text_head.is_empty() {
                text_head.clone()
            } else if !chips.is_empty() {
                if acc.tools.len() > 1 {
                    format!("工具调用 ×{}", acc.tools.len())
                } else {
                    chips[0].0.clone()
                }
            } else {
                format!("第 {} 步", acc.step_num)
            };
            let sum = if !thought_head.is_empty() && !text_head.is_empty() {
                text_head
            } else {
                String::new()
            };
            (FlowKind::Step, t, sum)
        };

        let nid = next_id();
        edges.push(FlowEdge {
            source: spine_id.clone(),
            target: nid.clone(),
            branch: false,
            status,
        });
        nodes.push(FlowNode {
            id: nid.clone(),
            parent: Some(req_id.clone()),
            kind,
            title,
            summary,
            meta: format!("第 {} 步", acc.step_num),
            status,
            user_text: String::new(),
            reasoning: acc.reasoning,
            assistant_text: acc.text,
            tools: acc.tools,
            programs: acc.programs,
            work_label,
            chips,
            failed_count,
            end_note: String::new(),
        });
        spine_id = nid.clone();

        for (cname, desc, meta, st) in acc.calls {
            let cid = next_id();
            let title = if cname.ends_with(')') {
                cname
            } else {
                format!("{cname}()")
            };
            edges.push(FlowEdge {
                source: nid.clone(),
                target: cid.clone(),
                branch: true,
                status: st,
            });
            nodes.push(FlowNode {
                id: cid,
                parent: Some(nid.clone()),
                kind: FlowKind::Call,
                title,
                summary: plain_headline(&desc, 56),
                meta,
                status: st,
                user_text: String::new(),
                reasoning: String::new(),
                assistant_text: desc,
                tools: Vec::new(),
                programs: Vec::new(),
                work_label: String::new(),
                chips: Vec::new(),
                failed_count: usize::from(st == FlowStatus::Failed),
                end_note: String::new(),
            });
        }
    }

    if let Some(ev) = end_ev {
        let reason = ev.data["reason"].as_str().unwrap_or("completed");
        let (title, note) = match reason {
            "completed" => ("完成", "这一轮按计划收尾。"),
            "aborted" => ("已取消", "你取消了这一轮，已完成步骤保留在图上。"),
            "interrupted" => ("已中断", "流程停在最后一个完成的节点。"),
            "error" => (
                "失败",
                ev.data["message"].as_str().unwrap_or("这一轮执行出错"),
            ),
            other => (other, ""),
        };
        let first_ts = list.iter().find(|e| e.time > 0).map(|e| normalize_ms(e.time));
        let last_ts = list
            .iter()
            .rev()
            .find(|e| e.time > 0)
            .map(|e| normalize_ms(e.time));
        let meta = match (first_ts, last_ts) {
            (Some(a), Some(b)) if b >= a => format_duration_ms(b - a),
            _ => String::new(),
        };
        let eid = next_id();
        edges.push(FlowEdge {
            source: spine_id,
            target: eid.clone(),
            branch: false,
            status: turn_status,
        });
        nodes.push(FlowNode {
            id: eid,
            parent: Some(req_id),
            kind: FlowKind::End,
            title: title.to_owned(),
            summary: String::new(),
            meta,
            status: turn_status,
            user_text: String::new(),
            reasoning: String::new(),
            assistant_text: String::new(),
            tools: Vec::new(),
            programs: Vec::new(),
            work_label: String::new(),
            chips: Vec::new(),
            failed_count: 0,
            end_note: note.to_owned(),
        });
    }

    FlowGraph { nodes, edges }
}

/// 1:1 port of `layoutFlow` from `frontend/src/flowGraph.ts`.
pub fn layout_flow(nodes: &[FlowNode]) -> HashMap<String, FlowPlacement> {
    let by_id: HashMap<&str, &FlowNode> = nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut placed = HashMap::new();
    let mut y = 20.0f32;
    for node in nodes {
        let mut depth = 0usize;
        let mut seen = HashSet::new();
        seen.insert(node.id.as_str());
        let mut cursor = node.parent.as_deref().and_then(|pid| by_id.get(pid).copied());
        while let Some(parent) = cursor {
            if !seen.insert(parent.id.as_str()) {
                break;
            }
            depth += 1;
            cursor = parent
                .parent
                .as_deref()
                .and_then(|pid| by_id.get(pid).copied());
        }
        let indent = if node.parent.is_none() {
            0
        } else {
            depth.saturating_sub(1).min(DEEPEST_INDENT)
        };
        let height = node.kind.card_height();
        placed.insert(
            node.id.clone(),
            FlowPlacement {
                x: 28.0 + (indent as f32) * FLOW_INDENT,
                y,
                width: FLOW_WIDTH,
                height,
            },
        );
        y += height + FLOW_GAP;
    }
    placed
}

pub fn render_flow_view(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let turns = build_flow_turns(&app.events);
    let shown_turn = app
        .flow_chosen_turn
        .and_then(|t| turns.iter().find(|entry| entry.turn == t))
        .or_else(|| turns.last())
        .cloned();
    let graph = shown_turn
        .as_ref()
        .map(|t| build_flow_graph(&app.events, t.turn))
        .unwrap_or_default();
    let placements = layout_flow(&graph.nodes);
    let selected_node = app
        .flow_selected_node
        .as_deref()
        .and_then(|id| graph.nodes.iter().find(|n| n.id == id))
        .cloned();

    let zoom = app.flow_zoom.clamp(0.5, 1.5);
    let (pan_x, pan_y) = app.flow_pan;
    let running = app.active_task().is_some_and(|t| t.is_running());

    let max_x = placements
        .values()
        .map(|pl| pl.x + pl.width)
        .fold(FLOW_WIDTH + 60.0, f32::max);
    let max_y = placements
        .values()
        .map(|pl| pl.y + pl.height)
        .fold(320.0, f32::max);

    let canvas_w = ((max_x + 80.0) * zoom).max(520.0);
    let canvas_h = ((max_y + 120.0) * zoom).max(460.0);

    // Precompute GPU Bezier edge geometry in canvas-local coordinates
    let mut edge_paths: Vec<(Point<Pixels>, Point<Pixels>, Point<Pixels>, Point<Pixels>, Hsla, bool)> =
        Vec::new();
    for edge in &graph.edges {
        let (Some(src), Some(dst)) = (placements.get(&edge.source), placements.get(&edge.target))
        else {
            continue;
        };
        let sx = (src.x + src.width * 0.5) * zoom + pan_x;
        let sy = (src.y + src.height) * zoom + pan_y;
        let tx = (dst.x + dst.width * 0.5) * zoom + pan_x;
        let ty = dst.y * zoom + pan_y;
        let dy = ((ty - sy).abs() * 0.5).max(16.0 * zoom);
        let color: Hsla = if edge.status == FlowStatus::Failed {
            p.danger
        } else if edge.branch {
            gpui::rgb(0x94a3b8).into()
        } else {
            gpui::rgb(0x7d8b9e).into()
        };
        edge_paths.push((
            Point::new(px(sx), px(sy)),
            Point::new(px(sx), px(sy + dy)),
            Point::new(px(tx), px(ty - dy)),
            Point::new(px(tx), px(ty)),
            color,
            edge.branch,
        ));
    }

    let node_elements: Vec<AnyElement> = graph
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(idx, node)| {
            let pl = placements.get(&node.id)?;
            let is_selected = app.flow_selected_node.as_deref() == Some(node.id.as_str());
            let nid = node.id.clone();
            let badge_bg = match node.kind {
                FlowKind::Request | FlowKind::Reply => p.active_pill,
                FlowKind::End => p.diff_add_bg,
                FlowKind::Call => p.amber_bg,
                FlowKind::Step => p.pill_track_bg,
            };
            let badge_fg = match node.kind {
                FlowKind::Request | FlowKind::Reply => p.sprout_strong,
                FlowKind::End => p.diff_add,
                FlowKind::Call => p.amber,
                FlowKind::Step => p.text_secondary,
            };
            let border_col = if is_selected {
                p.brand
            } else if node.status == FlowStatus::Failed {
                p.danger
            } else if node.kind == FlowKind::Request {
                p.accent_border
            } else {
                p.card_border
            };

            let x = pl.x * zoom + pan_x;
            let y = pl.y * zoom + pan_y;
            let w = pl.width * zoom;
            let h = pl.height * zoom;
            let shown_chips: Vec<_> = node.chips.iter().take(2).cloned().collect();
            let extra_chips = node.chips.len().saturating_sub(2);
            let status_text = if node.kind == FlowKind::End && !node.meta.is_empty() {
                format!("{} · {}", node.status.label(), node.meta)
            } else {
                node.status.label().to_owned()
            };

            Some(
                div()
                    .id(("flow-card", idx))
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
                    .px(px(12. * zoom))
                    .py(px(9. * zoom))
                    .rounded(px(12. * zoom))
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(border_col)
                    .cursor_pointer()
                    .hover(move |s| s.border_color(p.brand))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.flow_selected_node = Some(nid.clone());
                        cx.notify();
                    }))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .gap(px(4. * zoom))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .child(
                                        div()
                                            .px(px(6.))
                                            .py(px(1.))
                                            .rounded(px(5.))
                                            .bg(badge_bg)
                                            .text_size(px(10.5 * zoom))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(badge_fg)
                                            .child(node.kind.short_label()),
                                    )
                                    .when(
                                        node.kind != FlowKind::End && !node.meta.is_empty(),
                                        |el| {
                                            el.child(
                                                div()
                                                    .text_size(px(10.5 * zoom))
                                                    .text_color(p.text_muted)
                                                    .child(node.meta.clone()),
                                            )
                                        },
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .when(!node.tools.is_empty(), |el| {
                                        el.child(
                                            div()
                                                .px(px(5.))
                                                .py(px(1.))
                                                .rounded(px(999.))
                                                .bg(p.pill_track_bg)
                                                .text_size(px(10. * zoom))
                                                .text_color(p.text_secondary)
                                                .child(format!("{} 工具", node.tools.len())),
                                        )
                                    })
                                    .child(
                                        div()
                                            .text_size(px(10.5 * zoom))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(node.status.color(p))
                                            .child(status_text),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.5 * zoom))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .truncate()
                            .child(node.title.clone()),
                    )
                    .when(!node.summary.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(11. * zoom))
                                .text_color(p.text_muted)
                                .truncate()
                                .child(node.summary.clone()),
                        )
                    })
                    .when(!shown_chips.is_empty(), |el| {
                        el.child(
                            div()
                                .mt_auto()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .children(shown_chips.into_iter().map(|(name, tone)| {
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(5.))
                                        .bg(p.pill_track_bg)
                                        .text_size(px(10. * zoom))
                                        .text_color(tone.color(p))
                                        .truncate()
                                        .child(name)
                                }))
                                .when(extra_chips > 0, |row| {
                                    row.child(
                                        div()
                                            .text_size(px(10. * zoom))
                                            .text_color(p.text_muted)
                                            .child(format!("+{extra_chips}")),
                                    )
                                }),
                        )
                    })
                    .into_any_element(),
            )
        })
        .collect();

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .bg(p.sidebar_bg)
        .child(
            // Top bar: Turn selector pills + turn summary + zoom & reset controls
            div()
                .flex_none()
                .px(px(14.))
                .py(px(8.))
                .border_b_1()
                .border_color(p.border_subtle)
                .bg(p.bg_main)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("流程图"),
                        )
                        .children(turns.iter().enumerate().map(|(ti, turn)| {
                            let active = shown_turn.as_ref().is_some_and(|s| s.turn == turn.turn);
                            let tnum = turn.turn;
                            div()
                                .id(("flow-turn-pill", ti))
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(7.))
                                .border_1()
                                .border_color(if active {
                                    p.accent_border
                                } else {
                                    p.border_subtle
                                })
                                .bg(if active {
                                    p.active_pill
                                } else {
                                    p.pill_track_bg
                                })
                                .hover(move |s| s.bg(p.hover_bg))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.flow_chosen_turn = Some(tnum);
                                    this.flow_selected_node = None;
                                    this.flow_pan = (0.0, 0.0);
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .w(px(6.))
                                        .h(px(6.))
                                        .rounded(px(999.))
                                        .bg(turn.status.color(p)),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_weight(if active {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(if active {
                                            p.sprout_strong
                                        } else {
                                            p.text_secondary
                                        })
                                        .child(if active && !turn.title.is_empty() {
                                            format!("第 {} 轮 · {}", turn.turn, turn.title)
                                        } else {
                                            format!("第 {} 轮", turn.turn)
                                        }),
                                )
                        }))
                        .when_some(shown_turn.as_ref(), |el, st| {
                            let mut parts = vec![
                                st.status.label().to_owned(),
                                format!("{} 步", st.steps),
                            ];
                            if st.tools > 0 {
                                parts.push(format!("{} 次工具", st.tools));
                            }
                            if let Some(ms) = st.duration_ms {
                                parts.push(format_duration_ms(ms));
                            }
                            el.child(
                                div()
                                    .ml(px(4.))
                                    .text_size(px(11.5))
                                    .text_color(p.text_muted)
                                    .child(parts.join(" · ")),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .when(running, |el| {
                            el.child(
                                div()
                                    .px(px(7.))
                                    .py(px(2.))
                                    .rounded(px(999.))
                                    .bg(p.amber_bg)
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.amber)
                                    .child("运行中"),
                            )
                        })
                        .child(
                            div()
                                .id("flow-zoom-out")
                                .w(px(24.))
                                .h(px(24.))
                                .rounded(px(6.))
                                .bg(p.pill_track_bg)
                                .hover(move |s| s.bg(p.hover_bg))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(13.))
                                .text_color(p.text_secondary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.flow_zoom = (this.flow_zoom - 0.1).clamp(0.5, 1.5);
                                    cx.notify();
                                }))
                                .child("−"),
                        )
                        .child(
                            div()
                                .px(px(5.))
                                .text_size(px(11.))
                                .text_color(p.text_muted)
                                .child(format!("{}%", (zoom * 100.0).round() as i32)),
                        )
                        .child(
                            div()
                                .id("flow-zoom-in")
                                .w(px(24.))
                                .h(px(24.))
                                .rounded(px(6.))
                                .bg(p.pill_track_bg)
                                .hover(move |s| s.bg(p.hover_bg))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(13.))
                                .text_color(p.text_secondary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.flow_zoom = (this.flow_zoom + 0.1).clamp(0.5, 1.5);
                                    cx.notify();
                                }))
                                .child("+"),
                        )
                        .child(
                            div()
                                .id("flow-reset-view")
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .bg(p.pill_track_bg)
                                .hover(move |s| s.bg(p.hover_bg))
                                .text_size(px(11.5))
                                .text_color(p.text_secondary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.flow_zoom = 1.0;
                                    this.flow_pan = (0.0, 0.0);
                                    cx.notify();
                                }))
                                .child("回到开头"),
                        ),
                ),
        )
        .child(
            // Main body: scrollable & draggable GPU Bezier canvas + optional right Node Inspector Drawer
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .child(
                    div()
                        .id("flow-canvas-scroll")
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_scroll()
                        .bg(p.sidebar_bg)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, ev: &MouseDownEvent, _, _| {
                                this.flow_dragging = Some((
                                    f32::from(ev.position.x),
                                    f32::from(ev.position.y),
                                    this.flow_pan.0,
                                    this.flow_pan.1,
                                ));
                            }),
                        )
                        .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                            if let Some((sx, sy, px0, py0)) = this.flow_dragging {
                                this.flow_pan = (
                                    px0 + (f32::from(ev.position.x) - sx),
                                    py0 + (f32::from(ev.position.y) - sy),
                                );
                                cx.notify();
                            }
                        }))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseUpEvent, _, _| {
                                this.flow_dragging = None;
                            }),
                        )
                        .child(if graph.nodes.is_empty() {
                            div()
                                .w_full()
                                .py(px(64.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(13.))
                                .text_color(p.text_muted)
                                .child("当前对话暂无可绘制的流程节点")
                                .into_any_element()
                        } else {
                            div()
                                .relative()
                                .w(px(canvas_w))
                                .h(px(canvas_h))
                                .child(
                                    canvas(
                                        move |bounds, _, _| bounds,
                                        move |bounds: Bounds<Pixels>, _, window, _| {
                                            let ox = bounds.origin.x;
                                            let oy = bounds.origin.y;
                                            for (p0, c1, c2, p3, color, branch) in &edge_paths {
                                                let a = Point::new(ox + p0.x, oy + p0.y);
                                                let ca = Point::new(ox + c1.x, oy + c1.y);
                                                let cb = Point::new(ox + c2.x, oy + c2.y);
                                                let b = Point::new(ox + p3.x, oy + p3.y);

                                                let mut stroke = PathBuilder::stroke(px(if *branch {
                                                    1.4
                                                } else {
                                                    1.7
                                                }));
                                                if *branch {
                                                    stroke = stroke.dash_array(&[px(4.), px(3.)]);
                                                }
                                                stroke.move_to(a);
                                                stroke.cubic_bezier_to(b, ca, cb);
                                                if let Ok(path) = stroke.build() {
                                                    window.paint_path(path, *color);
                                                }

                                                // Small downward arrowhead at target top port
                                                let mut arrow = PathBuilder::fill();
                                                arrow.move_to(b);
                                                arrow.line_to(Point::new(b.x - px(4.5), b.y - px(7.)));
                                                arrow.line_to(Point::new(b.x + px(4.5), b.y - px(7.)));
                                                arrow.close();
                                                if let Ok(path) = arrow.build() {
                                                    window.paint_path(path, *color);
                                                }
                                            }
                                        },
                                    )
                                    .absolute()
                                    .inset_0()
                                    .size_full(),
                                )
                                .children(node_elements)
                                .into_any_element()
                        }),
                )
                .when_some(selected_node, |el, node| {
                    el.child(render_node_inspector_drawer(node, p, cx))
                }),
        )
}

fn render_node_inspector_drawer(
    node: FlowNode,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    div()
        .w(px(360.))
        .h_full()
        .flex_none()
        .bg(p.bg_main)
        .border_l_1()
        .border_color(p.border_subtle)
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            // Drawer header
            div()
                .flex_none()
                .px(px(14.))
                .py(px(10.))
                .border_b_1()
                .border_color(p.border_subtle)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(
                            div()
                                .flex_none()
                                .px(px(7.))
                                .py(px(2.))
                                .rounded(px(6.))
                                .bg(p.active_pill)
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.sprout_strong)
                                .child(node.kind.drawer_label()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(node.title.clone()),
                        ),
                )
                .child(
                    div()
                        .id("flow-drawer-close")
                        .w(px(24.))
                        .h(px(24.))
                        .rounded(px(6.))
                        .hover(move |s| s.bg(p.hover_bg))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.))
                        .text_color(p.text_muted)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.flow_selected_node = None;
                            cx.notify();
                        }))
                        .child("✕"),
                ),
        )
        .child(
            // Facts bar
            div()
                .flex_none()
                .px(px(14.))
                .py(px(7.))
                .border_b_1()
                .border_color(p.border_subtle)
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .px(px(7.))
                        .py(px(1.))
                        .rounded(px(999.))
                        .bg(p.pill_track_bg)
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(node.status.color(p))
                        .child(node.status.label()),
                )
                .when(!node.meta.is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.text_muted)
                            .child(node.meta.clone()),
                    )
                })
                .when(!node.tools.is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.text_muted)
                            .child(format!("{} 次工具", node.tools.len())),
                    )
                })
                .when(!node.programs.is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.text_muted)
                            .child(format!("{} 次程序", node.programs.len())),
                    )
                })
                .when(node.failed_count > 0, |el| {
                    el.child(
                        div()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(5.))
                            .bg(p.danger_bg)
                            .text_size(px(11.))
                            .text_color(p.danger)
                            .child(format!("{} 次失败", node.failed_count)),
                    )
                }),
        )
        .child(
            // Scrollable inspector body
            div()
                .id("flow-drawer-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(14.))
                .when(!node.user_text.trim().is_empty(), |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_muted)
                                    .child("提出的要求"),
                            )
                            .child(
                                div()
                                    .p(px(10.))
                                    .rounded(px(8.))
                                    .bg(p.user_bubble)
                                    .text_size(px(12.5))
                                    .line_height(px(19.))
                                    .text_color(p.text_primary)
                                    .child(node.user_text.clone()),
                            ),
                    )
                })
                .when(!node.reasoning.trim().is_empty(), |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_muted)
                                    .child("思考"),
                            )
                            .child(
                                div()
                                    .p(px(10.))
                                    .rounded(px(8.))
                                    .bg(p.sidebar_bg)
                                    .border_1()
                                    .border_color(p.border_subtle)
                                    .text_size(px(12.))
                                    .line_height(px(18.))
                                    .text_color(p.text_secondary)
                                    .child(node.reasoning.chars().take(2000).collect::<String>()),
                            ),
                    )
                })
                .when(!node.assistant_text.trim().is_empty(), |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_muted)
                                    .child("写下的话"),
                            )
                            .child(render_markdown_document(
                                &node.assistant_text,
                                999_001,
                                p,
                                cx,
                            )),
                    )
                })
                .when(!node.tools.is_empty(), |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text_muted)
                                            .child("这一步调用的工具"),
                                    )
                                    .when(!node.work_label.is_empty(), |r| {
                                        r.child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(p.text_muted)
                                                .child(node.work_label.clone()),
                                        )
                                    }),
                            )
                            .children(node.tools.iter().enumerate().map(|(ti, tool)| {
                                let fp_opt = tool.file_path.clone();
                                div()
                                    .p(px(10.))
                                    .rounded(px(9.))
                                    .bg(p.card_bg)
                                    .border_1()
                                    .border_color(if tool.is_error {
                                        p.danger
                                    } else {
                                        p.border_subtle
                                    })
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .child(
                                                        div()
                                                            .px(px(5.))
                                                            .py(px(1.))
                                                            .rounded(px(4.))
                                                            .bg(p.pill_track_bg)
                                                            .text_size(px(10.))
                                                            .text_color(tool.tone.color(p))
                                                            .child(tool.tone.word()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(p.text_primary)
                                                            .child(tool.name.clone()),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(if tool.is_error {
                                                        p.danger
                                                    } else if tool.result_text.is_none() {
                                                        p.amber
                                                    } else {
                                                        p.sprout_strong
                                                    })
                                                    .child(if tool.is_error {
                                                        "失败"
                                                    } else if tool.result_text.is_none() {
                                                        "进行中"
                                                    } else {
                                                        "完成"
                                                    }),
                                            ),
                                    )
                                    .when_some(fp_opt, |card, fp| {
                                        let label = fp.clone();
                                        card.child(
                                            div()
                                                .id(("flow-tool-file", ti))
                                                .text_size(px(11.5))
                                                .text_color(p.file_link)
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.open_doc_in_editor(
                                                        fp.clone(),
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child(format!("打开文件：{label}")),
                                        )
                                    })
                                    .when(!tool.arguments.trim().is_empty(), |card| {
                                        card.child(
                                            div()
                                                .p(px(7.))
                                                .rounded(px(6.))
                                                .bg(p.pill_track_bg)
                                                .text_size(px(11.))
                                                .line_height(px(16.))
                                                .text_color(p.text_secondary)
                                                .child(
                                                    tool.arguments
                                                        .chars()
                                                        .take(1200)
                                                        .collect::<String>(),
                                                ),
                                        )
                                    })
                                    .when_some(tool.result_text.as_ref(), |card, out| {
                                        card.child(
                                            div()
                                                .p(px(7.))
                                                .rounded(px(6.))
                                                .bg(if tool.is_error {
                                                    p.danger_bg
                                                } else {
                                                    p.sidebar_bg
                                                })
                                                .text_size(px(11.))
                                                .line_height(px(16.))
                                                .text_color(if tool.is_error {
                                                    p.danger
                                                } else {
                                                    p.text_secondary
                                                })
                                                .child(
                                                    out.chars().take(1500).collect::<String>(),
                                                ),
                                        )
                                    })
                            })),
                    )
                })
                .when(!node.programs.is_empty(), |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_muted)
                                    .child("程序执行记录"),
                            )
                            .children(node.programs.iter().map(|pg| {
                                div()
                                    .p(px(10.))
                                    .rounded(px(9.))
                                    .bg(p.card_bg)
                                    .border_1()
                                    .border_color(if pg.failed {
                                        p.danger
                                    } else {
                                        p.border_subtle
                                    })
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text_primary)
                                            .child(format!("{} ({})", pg.title, pg.event)),
                                    )
                                    .when(!pg.source.trim().is_empty(), |c| {
                                        c.child(
                                            div()
                                                .p(px(7.))
                                                .rounded(px(6.))
                                                .bg(p.pill_track_bg)
                                                .text_size(px(11.))
                                                .text_color(p.text_secondary)
                                                .child(
                                                    pg.source
                                                        .chars()
                                                        .take(1500)
                                                        .collect::<String>(),
                                                ),
                                        )
                                    })
                                    .when(!pg.output.trim().is_empty(), |c| {
                                        c.child(
                                            div()
                                                .p(px(7.))
                                                .rounded(px(6.))
                                                .bg(p.sidebar_bg)
                                                .text_size(px(11.))
                                                .text_color(if pg.failed {
                                                    p.danger
                                                } else {
                                                    p.text_secondary
                                                })
                                                .child(
                                                    pg.output
                                                        .chars()
                                                        .take(1500)
                                                        .collect::<String>(),
                                                ),
                                        )
                                    })
                            })),
                    )
                })
                .when(!node.end_note.is_empty(), |el| {
                    el.child(
                        div()
                            .p(px(10.))
                            .rounded(px(8.))
                            .bg(p.sidebar_bg)
                            .text_size(px(12.))
                            .text_color(p.text_secondary)
                            .child(node.end_note.clone()),
                    )
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn flow_turns_graph_and_branch_layout_match_react() {
        let events = vec![
            AgentEventItem {
                seq: 1,
                event_type: "turn/start".into(),
                time: 1000,
                data: json!({ "turn": 1 }),
            },
            AgentEventItem {
                seq: 2,
                event_type: "user/message".into(),
                time: 1001,
                data: json!({ "message": { "content": [{ "type": "text", "text": "检查构建状态" }] } }),
            },
            AgentEventItem {
                seq: 3,
                event_type: "assistant/message".into(),
                time: 1002,
                data: json!({ "message": { "content": [{ "type": "reasoning", "text": "先读取 Cargo.toml" }] } }),
            },
            AgentEventItem {
                seq: 4,
                event_type: "tool/call".into(),
                time: 1003,
                data: json!({ "call_id": "c1", "name": "read_file", "arguments": "{\"path\":\"Cargo.toml\"}" }),
            },
            AgentEventItem {
                seq: 5,
                event_type: "tool/result".into(),
                time: 1004,
                data: json!({ "call_id": "c1", "content": "[package]", "is_error": false }),
            },
            AgentEventItem {
                seq: 6,
                event_type: "frame/call".into(),
                time: 1005,
                data: json!({ "name": "verify_crate", "description": "校验依赖", "line": 12 }),
            },
            AgentEventItem {
                seq: 7,
                event_type: "assistant/message".into(),
                time: 1006,
                data: json!({ "message": { "content": [{ "type": "text", "text": "构建正常，全部通过。" }] } }),
            },
            AgentEventItem {
                seq: 8,
                event_type: "turn/end".into(),
                time: 1010,
                data: json!({ "reason": "completed" }),
            },
        ];

        let turns = build_flow_turns(&events);
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].turn, 1);
        assert_eq!(turns[0].tools, 1);
        assert_eq!(turns[0].status, FlowStatus::Done);

        let graph = build_flow_graph(&events, 1);
        assert_eq!(graph.nodes.len(), 5); // Request, Step, Call, Reply, End
        assert_eq!(graph.nodes[0].kind, FlowKind::Request);
        assert_eq!(graph.nodes[1].kind, FlowKind::Step);
        assert_eq!(graph.nodes[1].tools.len(), 1);
        assert_eq!(graph.nodes[1].tools[0].result_text.as_deref(), Some("[package]"));
        assert_eq!(graph.nodes[2].kind, FlowKind::Call);
        assert_eq!(graph.nodes[3].kind, FlowKind::Reply);
        assert_eq!(graph.nodes[4].kind, FlowKind::End);
        assert!(graph.edges.iter().any(|e| e.branch));

        let placed = layout_flow(&graph.nodes);
        let req_x = placed[&graph.nodes[0].id].x;
        let step_x = placed[&graph.nodes[1].id].x;
        let call_x = placed[&graph.nodes[2].id].x;
        assert_eq!(req_x, step_x);
        assert!(call_x > step_x);
    }
}
