//! Transcript projection, turn grouping, and O(1) fingerprinted transcript cursor.

use super::*;
use crate::kernel::*;
use crate::tool_format::{ToolDisplayMeta, classify_tool};
use serde_json::Value;
use std::collections::HashMap;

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

pub(super) fn truncate_chars(s: &str, max: usize) -> String {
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

pub(super) fn extend_transcript(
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
