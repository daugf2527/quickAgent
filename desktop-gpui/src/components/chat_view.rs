//! 1:1 GPUI translation of `frontend/src/components/ChatView.tsx` + `ProcessList.tsx`
//! + `ToolRow.tsx`.
//!
//! - Centered `760px` column on clean canvas (`#ffffff` light / `#18191d` dark)
//! - User turns: right-aligned `#f5f6f7` / `#1c2b25` rounded bubble, strictly clamped to column
//! - Consecutive tool calls grouped into a React-style collapsible process disclosure row
//!   (`已完成 N 个步骤 · blueprint_search · read_file ×3`), expandable to view each tool +
//!   clickable blue source path that opens directly in `CodexRightPanel` `预览`
//! - Assistant turns: frameless clean Markdown via `TextView::markdown` with sanitized
//!   `[label](url)` links (fixing `gpui-component` overlapping InlineCode+Link highlight drops)

use crate::{
    app::QuickAgentApp,
    assets::QuickIcon,
    components::{approval_cards::render_approval_cards, markdown::render_markdown_document},
    kernel::{
        AgentEventItem, UserAttachmentInfo, extract_note_proposals, extract_user_attachments,
        extract_visual_evidence,
    },
    theme::{CONVERSATION_MAX_WIDTH, QuickPalette},
};
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::input::Input;
use std::collections::BTreeMap;

struct ToolStep {
    seq: i64,
    name: String,
    file_path: Option<String>,
    summary: Option<String>,
    raw_args: String,
    result_text: Option<String>,
    is_error: bool,
}

enum TranscriptBlock {
    User {
        seq: i64,
        turn: usize,
        text: String,
        attachments: Vec<UserAttachmentInfo>,
    },
    Process {
        key: i64,
        steps: Vec<ToolStep>,
    },
    Assistant {
        seq: i64,
        reasoning: String,
        markdown: String,
    },
}

fn extract_tool_args(ev: &AgentEventItem) -> (Option<String>, Option<String>) {
    let args_val = if let Some(s) = ev.data["arguments"].as_str() {
        serde_json::from_str::<serde_json::Value>(s).ok()
    } else if ev.data["arguments"].is_object() {
        Some(ev.data["arguments"].clone())
    } else if ev.data["args"].is_object() {
        Some(ev.data["args"].clone())
    } else {
        None
    };

    let Some(v) = args_val else {
        return (None, None);
    };
    let file_path = v["path"]
        .as_str()
        .or_else(|| v["file"].as_str())
        .or_else(|| v["paths"][0].as_str())
        .map(str::to_owned);
    let summary = v["query"]
        .as_str()
        .or_else(|| v["command"].as_str())
        .or_else(|| v["pattern"].as_str())
        .map(|s| s.chars().take(64).collect());
    (file_path, summary)
}

fn friendly_tool_title(name: &str) -> &str {
    match name {
        "read_file" | "read_files" => "读取文件",
        "stat_paths" => "查看路径",
        "list_dir" => "列出目录",
        "search_files" | "grep_search" => "搜索代码",
        "blueprint_search" => "查询蓝图",
        "apply_patch" | "edit_file" | "write_file" => "修改文件",
        "run_command" | "bash" | "shell" => "运行命令",
        other => other,
    }
}

fn group_transcript_blocks(events: &[AgentEventItem]) -> Vec<TranscriptBlock> {
    // Map call_id -> (result text, error status) from tool/result events
    let mut results_by_call = std::collections::HashMap::<String, (String, bool)>::new();
    for ev in events {
        if ev.event_type == "tool/result" {
            if let Some(cid) = ev.data["callId"]
                .as_str()
                .or_else(|| ev.data["call_id"].as_str())
            {
                let text = ev.data["content"]
                    .as_str()
                    .or_else(|| ev.data["output"].as_str())
                    .or_else(|| ev.data["result"].as_str())
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        serde_json::to_string_pretty(&ev.data["result"]).unwrap_or_default()
                    });
                let is_err = ev.data["isError"].as_bool().unwrap_or(false)
                    || ev.data["is_error"].as_bool().unwrap_or(false);
                results_by_call.insert(cid.to_owned(), (text, is_err));
            }
        }
    }

    let mut blocks: Vec<TranscriptBlock> = Vec::new();
    let mut pending_tools: Vec<ToolStep> = Vec::new();

    let flush_tools = |pending: &mut Vec<ToolStep>, out: &mut Vec<TranscriptBlock>| {
        if !pending.is_empty() {
            let key = pending[0].seq;
            out.push(TranscriptBlock::Process {
                key,
                steps: std::mem::take(pending),
            });
        }
    };

    let mut current_turn = 0usize;
    for ev in events {
        match ev.event_type.as_str() {
            "turn/start" => {
                current_turn = ev.data["turn"]
                    .as_u64()
                    .map(|n| n as usize)
                    .unwrap_or(current_turn + 1);
            }
            "user/message" => {
                flush_tools(&mut pending_tools, &mut blocks);
                let txt = ev.message_text();
                let attachments = extract_user_attachments(ev);
                if !txt.trim().is_empty() || !attachments.is_empty() {
                    if current_turn == 0 {
                        current_turn = 1;
                    }
                    blocks.push(TranscriptBlock::User {
                        seq: ev.seq,
                        turn: current_turn,
                        text: txt,
                        attachments,
                    });
                }
            }
            "tool/call" => {
                let name = ev.data["name"].as_str().unwrap_or("tool").to_owned();
                if name == "propose_project_note" {
                    continue;
                }
                let call_id = ev.data["callId"]
                    .as_str()
                    .or_else(|| ev.data["call_id"].as_str())
                    .unwrap_or("");
                let (file_path, summary) = extract_tool_args(ev);
                let raw_args = if let Some(s) = ev.data["arguments"].as_str() {
                    s.to_owned()
                } else {
                    serde_json::to_string_pretty(&ev.data["arguments"]).unwrap_or_default()
                };
                let (result_text, is_error) = if !call_id.is_empty() {
                    results_by_call
                        .get(call_id)
                        .map(|(txt, err)| (Some(txt.clone()), *err))
                        .unwrap_or((None, false))
                } else {
                    (None, false)
                };
                pending_tools.push(ToolStep {
                    seq: ev.seq,
                    name,
                    file_path,
                    summary,
                    raw_args,
                    result_text,
                    is_error,
                });
            }
            "assistant/message" => {
                let txt = ev.message_text();
                let mut reasoning = String::new();
                if let Some(parts) = ev.data["message"]["content"].as_array() {
                    for part in parts {
                        if matches!(part["type"].as_str(), Some("reasoning" | "thinking"))
                            && let Some(r) = part["text"].as_str()
                        {
                            if !reasoning.is_empty() {
                                reasoning.push('\n');
                            }
                            reasoning.push_str(r);
                        }
                    }
                }
                if reasoning.is_empty()
                    && let Some(r) = ev.data["reasoning"].as_str()
                {
                    reasoning = r.to_owned();
                }
                if !txt.trim().is_empty() || !reasoning.trim().is_empty() {
                    flush_tools(&mut pending_tools, &mut blocks);
                    blocks.push(TranscriptBlock::Assistant {
                        seq: ev.seq,
                        reasoning,
                        markdown: txt,
                    });
                }
            }
            _ => {}
        }
    }
    flush_tools(&mut pending_tools, &mut blocks);
    blocks
}

/// Finds the rendered transcript block index matching `target_seq` so `chat_scroll_handle.scroll_to_item`
/// jumps directly to the exact historical message.
pub fn find_transcript_block_index_for_seq(
    events: &[AgentEventItem],
    target_seq: i64,
) -> Option<usize> {
    let blocks = group_transcript_blocks(events);
    if blocks.is_empty() {
        return None;
    }
    for (idx, b) in blocks.iter().enumerate() {
        match b {
            TranscriptBlock::User { seq, .. } | TranscriptBlock::Assistant { seq, .. }
                if *seq == target_seq =>
            {
                return Some(idx);
            }
            TranscriptBlock::Process { key, steps }
                if *key == target_seq || steps.iter().any(|s| s.seq == target_seq) =>
            {
                return Some(idx);
            }
            _ => {}
        }
    }
    // Nearest fallback by seq distance
    blocks
        .iter()
        .enumerate()
        .min_by_key(|(_, b)| {
            let bseq = match b {
                TranscriptBlock::User { seq, .. } | TranscriptBlock::Assistant { seq, .. } => *seq,
                TranscriptBlock::Process { key, .. } => *key,
            };
            (bseq - target_seq).abs()
        })
        .map(|(i, _)| i)
}

fn summarize_process_steps(steps: &[ToolStep]) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for s in steps {
        *counts.entry(friendly_tool_title(&s.name)).or_insert(0) += 1;
    }
    counts
        .into_iter()
        .map(|(title, count)| {
            if count > 1 {
                format!("{title} ×{count}")
            } else {
                title.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

pub fn render_chat_view(
    app: &QuickAgentApp,
    p: QuickPalette,
    _window: &mut Window,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let blocks = group_transcript_blocks(&app.events);
    let running = app.active_task().is_some_and(|t| t.is_running());

    let mut rendered: Vec<AnyElement> = Vec::with_capacity(blocks.len());
    for (block_idx, block) in blocks.into_iter().enumerate() {
        match block {
            TranscriptBlock::User {
                seq,
                turn,
                text,
                attachments,
            } => {
                let copy_text = text.clone();
                let confirming_rewind = app.confirm_rewind_turn == Some(turn);
                let is_hit = app.highlighted_event_seq == Some(seq);
                rendered.push(
                    div()
                        .w_full()
                        .min_w_0()
                        .when(is_hit, |el| {
                            el.p(px(8.))
                                .rounded(px(12.))
                                .bg(p.active_pill)
                                .border_2()
                                .border_color(p.brand)
                        })
                        .flex()
                        .flex_col()
                        .items_end()
                        .gap(px(5.))
                        .when(is_hit, |el| {
                            el.child(
                                div()
                                    .px(px(7.))
                                    .py(px(1.))
                                    .rounded(px(5.))
                                    .bg(p.brand)
                                    .text_size(px(10.5))
                                    .text_color(gpui::white())
                                    .child("历史检索定位命中"),
                            )
                        })
                        .when(!attachments.is_empty(), |el| {
                            el.child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .justify_end()
                                    .gap(px(6.))
                                    .children(attachments.iter().enumerate().map(|(ai, att)| {
                                        let aid = att.attachment_id.clone();
                                        let aname = att.name.clone();
                                        let aimg = att.is_image;
                                        div()
                                            .id(("chat-att-pill", seq as usize * 32 + ai))
                                            .px(px(9.))
                                            .py(px(4.))
                                            .rounded(px(8.))
                                            .bg(p.card_bg)
                                            .border_1()
                                            .border_color(p.border_subtle)
                                            .hover(move |s| s.bg(p.hover_bg))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_chat_attachment(
                                                    aid.clone(),
                                                    aname.clone(),
                                                    aimg,
                                                    cx,
                                                );
                                            }))
                                            .flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .text_size(px(11.5))
                                            .text_color(p.file_link)
                                            .child(if att.is_image { "🖼" } else { "📎" })
                                            .child(att.name.clone())
                                    })),
                            )
                        })
                        .when(!text.trim().is_empty(), |el| {
                            el.child(
                                div()
                                    .max_w_full()
                                    .px(px(14.))
                                    .py(px(10.))
                                    .rounded(px(14.))
                                    .bg(p.user_bubble)
                                    .text_size(px(14.))
                                    .line_height(px(22.))
                                    .text_color(p.text_primary)
                                    .child(text),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .when(!running && turn > 0 && !confirming_rewind, |row| {
                                    row.child(
                                        div()
                                            .id(("user-rewind", seq as usize))
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(5.))
                                            .text_size(px(11.))
                                            .text_color(p.text_muted)
                                            .cursor_pointer()
                                            .hover(move |s| {
                                                s.bg(p.hover_bg).text_color(p.text_primary)
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.confirm_rewind_turn = Some(turn);
                                                cx.notify();
                                            }))
                                            .child("↶ 回到这里"),
                                    )
                                })
                                .child(
                                    div()
                                        .id(("user-copy", seq as usize))
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded(px(5.))
                                        .text_size(px(11.))
                                        .text_color(p.text_muted)
                                        .cursor_pointer()
                                        .hover(move |s| {
                                            s.bg(p.hover_bg).text_color(p.text_primary)
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copy_text.clone(),
                                            ));
                                            this.toast = Some("已复制用户消息".into());
                                            cx.notify();
                                        }))
                                        .child("复制"),
                                ),
                        )
                        .when(confirming_rewind, |el| {
                            el.child(
                                div()
                                    .max_w(px(460.))
                                    .p(px(10.))
                                    .rounded(px(10.))
                                    .bg(p.amber_bg)
                                    .border_1()
                                    .border_color(p.amber_border)
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(p.text_primary)
                                            .child("撤销这一轮及之后 agent 改过的文件，并删除这之后的对话？这条消息会放回输入框，可以改了再发。"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .justify_end()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .id(("rewind-cancel", seq as usize))
                                                    .px(px(10.))
                                                    .py(px(4.))
                                                    .rounded(px(6.))
                                                    .bg(p.card_bg)
                                                    .border_1()
                                                    .border_color(p.border_subtle)
                                                    .text_size(px(11.5))
                                                    .text_color(p.text_secondary)
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.confirm_rewind_turn = None;
                                                        cx.notify();
                                                    }))
                                                    .child("取消"),
                                            )
                                            .child(
                                                div()
                                                    .id(("rewind-ok", seq as usize))
                                                    .px(px(10.))
                                                    .py(px(4.))
                                                    .rounded(px(6.))
                                                    .bg(p.brand)
                                                    .hover(move |s| s.bg(p.brand_hover))
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(gpui::white())
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.rewind_to_turn(turn, window, cx);
                                                        },
                                                    ))
                                                    .child("确认回退"),
                                            ),
                                    ),
                            )
                        })
                        .into_any_element(),
                );
            }
            TranscriptBlock::Process { key, steps } => {
                let is_expanded = app.expanded_processes.contains(&key);
                let summary_label = summarize_process_steps(&steps);
                let step_count = steps.len();
                let failed_count = steps.iter().filter(|s| s.is_error).count();

                let mut step_rows = Vec::new();
                if is_expanded {
                    for (si, st) in steps.iter().enumerate() {
                        let fp = st.file_path.clone();
                        let sum = st.summary.clone();
                        let step_seq = st.seq;
                        let step_open = app.expanded_tool_details.contains(&step_seq);
                        step_rows.push(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .id(("proc-step-row", block_idx * 1000 + si))
                                        .w_full()
                                        .min_w_0()
                                        .py(px(4.))
                                        .px(px(8.))
                                        .rounded(px(6.))
                                        .hover(move |s| s.bg(p.hover_bg))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !this.expanded_tool_details.remove(&step_seq) {
                                                this.expanded_tool_details.insert(step_seq);
                                            }
                                            cx.notify();
                                        }))
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .w(px(6.))
                                                .h(px(6.))
                                                .flex_none()
                                                .rounded_full()
                                                .bg(if st.is_error {
                                                    p.danger
                                                } else {
                                                    p.brand_mark
                                                }),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .text_size(px(12.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(p.text_secondary)
                                                .child(friendly_tool_title(&st.name).to_owned()),
                                        )
                                        .when_some(fp, |row, path| {
                                            let path_open = path.clone();
                                            row.child(
                                                div()
                                                    .id(("proc-file", block_idx * 1000 + si))
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(12.))
                                                    .text_color(p.file_link)
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            cx.stop_propagation();
                                                            this.open_doc_in_editor(
                                                                path_open.clone(),
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(path),
                                            )
                                        })
                                        .when_some(sum, |row, s| {
                                            row.child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(11.5))
                                                    .text_color(p.text_muted)
                                                    .child(s),
                                            )
                                        }),
                                )
                                .when(step_open, |col| {
                                    col.child(
                                        div()
                                            .ml(px(14.))
                                            .p(px(8.))
                                            .rounded(px(7.))
                                            .bg(p.sidebar_bg)
                                            .border_1()
                                            .border_color(if st.is_error {
                                                p.danger
                                            } else {
                                                p.border_subtle
                                            })
                                            .flex()
                                            .flex_col()
                                            .gap(px(5.))
                                            .when(!st.raw_args.trim().is_empty(), |box_el| {
                                                box_el.child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .line_height(px(16.))
                                                        .text_color(p.text_muted)
                                                        .child(
                                                            st.raw_args
                                                                .chars()
                                                                .take(600)
                                                                .collect::<String>(),
                                                        ),
                                                )
                                            })
                                            .when_some(st.result_text.as_ref(), |box_el, out| {
                                                box_el.child(
                                                    div()
                                                        .p(px(6.))
                                                        .rounded(px(5.))
                                                        .bg(if st.is_error {
                                                            p.danger_bg
                                                        } else {
                                                            p.card_bg
                                                        })
                                                        .text_size(px(11.))
                                                        .line_height(px(16.))
                                                        .text_color(if st.is_error {
                                                            p.danger
                                                        } else {
                                                            p.text_secondary
                                                        })
                                                        .child(
                                                            out.chars()
                                                                .take(1200)
                                                                .collect::<String>(),
                                                        ),
                                                )
                                            }),
                                    )
                                }),
                        );
                    }
                }

                rendered.push(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .id(("proc-toggle", key as usize))
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(8.))
                                .bg(p.sidebar_bg)
                                .border_1()
                                .border_color(p.border_subtle)
                                .hover(move |s| s.bg(p.hover_bg))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.expanded_processes.remove(&key) {
                                        this.expanded_processes.insert(key);
                                    }
                                    cx.notify();
                                }))
                                .flex()
                                .items_center()
                                .gap(px(7.))
                                .child(
                                    if is_expanded {
                                        QuickIcon::SidebarChevronDown
                                    } else {
                                        QuickIcon::SidebarChevronRight
                                    }
                                    .svg(12., p.text_muted),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.text_secondary)
                                        .child(format!("已执行 {step_count} 个步骤")),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(12.))
                                        .text_color(p.text_muted)
                                        .child(format!("· {summary_label}")),
                                )
                                .when(failed_count > 0, |row| {
                                    row.child(
                                        div()
                                            .flex_none()
                                            .text_size(px(11.5))
                                            .text_color(p.danger)
                                            .child(format!("{failed_count} 个失败")),
                                    )
                                }),
                        )
                        .when(is_expanded, |col| {
                            col.child(
                                div()
                                    .ml(px(12.))
                                    .pl(px(10.))
                                    .border_l_1()
                                    .border_color(p.border_subtle)
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .children(step_rows),
                            )
                        })
                        .into_any_element(),
                );
            }
            TranscriptBlock::Assistant {
                seq,
                reasoning,
                markdown,
            } => {
                let has_reasoning = !reasoning.trim().is_empty();
                let reasoning_open = app.expanded_reasoning.contains(&seq);
                let is_hit = app.highlighted_event_seq == Some(seq);
                let copy_md = markdown.clone();
                let has_md = !markdown.trim().is_empty();
                let md = if has_md {
                    Some(render_markdown_document(&markdown, seq as usize, p, cx))
                } else {
                    None
                };
                rendered.push(
                    div()
                        .w_full()
                        .min_w_0()
                        .when(is_hit, |el| {
                            el.p(px(10.))
                                .rounded(px(12.))
                                .bg(p.active_pill)
                                .border_2()
                                .border_color(p.brand)
                        })
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .when(is_hit, |el| {
                            el.child(
                                div().flex().child(
                                    div()
                                        .px(px(7.))
                                        .py(px(1.))
                                        .rounded(px(5.))
                                        .bg(p.brand)
                                        .text_size(px(10.5))
                                        .text_color(gpui::white())
                                        .child("历史检索定位命中"),
                                ),
                            )
                        })
                        .when(has_reasoning, |el| {
                            let preview_line: String = reasoning
                                .lines()
                                .map(str::trim)
                                .find(|l| !l.is_empty())
                                .unwrap_or("思考过程")
                                .replace("**", "")
                                .chars()
                                .take(58)
                                .collect();
                            el.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .id(("asst-reason-toggle", seq as usize))
                                            .px(px(9.))
                                            .py(px(4.))
                                            .rounded(px(7.))
                                            .bg(p.sidebar_bg)
                                            .border_1()
                                            .border_color(p.border_subtle)
                                            .hover(move |s| s.bg(p.hover_bg))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if !this.expanded_reasoning.remove(&seq) {
                                                    this.expanded_reasoning.insert(seq);
                                                }
                                                cx.notify();
                                            }))
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                if reasoning_open {
                                                    QuickIcon::SidebarChevronDown
                                                } else {
                                                    QuickIcon::SidebarChevronRight
                                                }
                                                .svg(11., p.text_muted),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(p.text_muted)
                                                    .child(format!("思考过程 · {preview_line}")),
                                            ),
                                    )
                                    .when(reasoning_open, |box_el| {
                                        box_el.child(
                                            div()
                                                .ml(px(10.))
                                                .pl(px(10.))
                                                .py(px(4.))
                                                .border_l_2()
                                                .border_color(p.border_subtle)
                                                .text_size(px(12.))
                                                .line_height(px(18.))
                                                .text_color(p.text_muted)
                                                .child(
                                                    reasoning
                                                        .chars()
                                                        .take(2400)
                                                        .collect::<String>(),
                                                ),
                                        )
                                    }),
                            )
                        })
                        .when_some(md, |el, doc| {
                            el.child(doc).child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .id(("asst-copy", seq as usize))
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(5.))
                                            .text_size(px(11.))
                                            .text_color(p.text_muted)
                                            .cursor_pointer()
                                            .hover(move |s| {
                                                s.bg(p.hover_bg).text_color(p.text_primary)
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    copy_md.clone(),
                                                ));
                                                this.toast = Some("已复制助手回复".into());
                                                cx.notify();
                                            }))
                                            .child("复制"),
                                    ),
                            )
                        })
                        .into_any_element(),
                );
            }
        }
    }

    // VisualEvidenceStrip (`VisualEvidenceStrip.tsx` parity)
    let visuals = extract_visual_evidence(
        &app.events,
        app.selected_task_id.as_deref().unwrap_or(""),
    );
    if !visuals.is_empty() {
        rendered.push(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .children(visuals.into_iter().take(8).enumerate().map(|(vi, v)| {
                    let tid = v.task_id.clone();
                    let aid = v.artifact_id.clone();
                    let label = format!("🖼 {} #{}", v.tool, vi + 1);
                    div()
                        .id(("vis-ev", vi))
                        .px(px(9.))
                        .py(px(5.))
                        .rounded(px(8.))
                        .bg(p.card_bg)
                        .border_1()
                        .border_color(p.accent_border)
                        .hover(move |s| s.bg(p.hover_bg))
                        .text_size(px(11.5))
                        .text_color(p.sprout_strong)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_visual_artifact_lightbox(tid.clone(), aid.clone(), cx);
                        }))
                        .child(label)
                }))
                .into_any_element(),
        );
    }

    // NoteProposal confirmation cards (1:1 with NoteProposal.tsx)
    let note_proposals = extract_note_proposals(&app.events);
    for (ni, prop) in note_proposals.into_iter().enumerate() {
        let state = app.handled_note_proposals.get(&prop.call_id).map(String::as_str);
        match state {
            Some("saved") => {
                rendered.push(
                    div()
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(8.))
                        .bg(p.active_pill)
                        .text_size(px(12.))
                        .text_color(p.sprout_strong)
                        .child(format!(
                            "已记到项目备注：{}",
                            prop.note.lines().next().unwrap_or("")
                        ))
                        .into_any_element(),
                );
            }
            Some("dismissed") => {
                rendered.push(
                    div()
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(px(8.))
                        .bg(p.sidebar_bg)
                        .text_size(px(11.5))
                        .text_color(p.text_muted)
                        .child("未记录备注")
                        .into_any_element(),
                );
            }
            _ => {
                let cid_save = prop.call_id.clone();
                let cid_edit = prop.call_id.clone();
                let cid_dismiss = prop.call_id.clone();
                let note_text = prop.note.clone();
                let note_for_edit = prop.note.clone();
                let is_editing = app.editing_note_proposal.as_deref() == Some(prop.call_id.as_str());
                rendered.push(
                    div()
                        .p(px(12.))
                        .rounded(px(12.))
                        .bg(p.card_bg)
                        .border_1()
                        .border_color(p.accent_border)
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("要把这条记到项目备注里吗？"),
                        )
                        .when(!prop.reason.is_empty(), |el| {
                            el.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(p.text_muted)
                                    .child(prop.reason),
                            )
                        })
                        .child(if is_editing {
                            div()
                                .p(px(6.))
                                .rounded(px(8.))
                                .bg(p.sidebar_bg)
                                .border_1()
                                .border_color(p.accent_border)
                                .child(
                                    Input::new(&app.note_proposal_edit_state)
                                        .bordered(false)
                                        .appearance(false),
                                )
                        } else {
                            div()
                                .p(px(9.))
                                .rounded(px(8.))
                                .bg(p.sidebar_bg)
                                .text_size(px(12.5))
                                .line_height(px(19.))
                                .text_color(p.text_primary)
                                .child(prop.note)
                        })
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(p.text_muted)
                                .child("保存到项目的 AGENTS.md，之后每次对话 AI 都会遵守。"),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .id(("note-edit-toggle", ni))
                                        .px(px(10.))
                                        .py(px(4.))
                                        .rounded(px(7.))
                                        .bg(p.pill_track_bg)
                                        .hover(move |s| s.bg(p.hover_bg))
                                        .text_size(px(12.))
                                        .text_color(p.text_secondary)
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if is_editing {
                                                this.editing_note_proposal = None;
                                                cx.notify();
                                            } else {
                                                this.start_edit_note_proposal(
                                                    cid_edit.clone(),
                                                    note_for_edit.clone(),
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }))
                                        .child(if is_editing { "取消编辑" } else { "编辑措辞" }),
                                )
                                .child(
                                    div()
                                        .id(("note-dismiss", ni))
                                        .px(px(10.))
                                        .py(px(4.))
                                        .rounded(px(7.))
                                        .bg(p.pill_track_bg)
                                        .hover(move |s| s.bg(p.hover_bg))
                                        .text_size(px(12.))
                                        .text_color(p.text_secondary)
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.editing_note_proposal = None;
                                            this.handled_note_proposals
                                                .insert(cid_dismiss.clone(), "dismissed".into());
                                            cx.notify();
                                        }))
                                        .child("不用了"),
                                )
                                .child(
                                    div()
                                        .id(("note-accept", ni))
                                        .px(px(10.))
                                        .py(px(4.))
                                        .rounded(px(7.))
                                        .bg(p.brand)
                                        .hover(move |s| s.bg(p.brand_hover))
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(gpui::white())
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if is_editing {
                                                this.save_edited_note_proposal(
                                                    cid_save.clone(),
                                                    cx,
                                                );
                                            } else {
                                                this.accept_note_proposal(
                                                    cid_save.clone(),
                                                    note_text.clone(),
                                                    cx,
                                                );
                                            }
                                        }))
                                        .child(if is_editing { "保存修改" } else { "添加备注" }),
                                ),
                        )
                        .into_any_element(),
                );
            }
        }
    }

    if let Some(approval_el) = render_approval_cards(app, p, cx) {
        rendered.push(approval_el);
    }

    if running {
        rendered.push(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .py(px(4.))
                .child(
                    div()
                        .w(px(7.))
                        .h(px(7.))
                        .rounded_full()
                        .bg(p.brand_mark),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(p.text_muted)
                        .child("Rust 内核实时执行中（SSE 已连接）…"),
                )
                .into_any_element(),
        );
    }

    let has_many = rendered.len() >= 4;
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .child(
            div()
                .id("chat-transcript-scroll")
                .track_scroll(&app.chat_scroll_handle)
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scroll()
                .px(px(24.))
                .py(px(20.))
                .flex()
                .flex_col()
                .gap(px(14.))
                .children(rendered.into_iter().map(|item| {
                    div()
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .w_full()
                                .max_w(px(CONVERSATION_MAX_WIDTH))
                                .child(item),
                        )
                })),
        )
        .when(has_many, |el| {
            el.child(
                div()
                    .id("chat-scroll-to-bottom")
                    .absolute()
                    .bottom(px(10.))
                    .right(px(24.))
                    .px(px(10.))
                    .py(px(4.))
                    .rounded_full()
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(p.card_border)
                    .hover(move |s| s.bg(p.hover_bg))
                    .text_size(px(11.5))
                    .text_color(p.text_secondary)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.chat_scroll_handle.scroll_to_bottom();
                        cx.notify();
                    }))
                    .child("↓ 回到底部"),
            )
        })
}
