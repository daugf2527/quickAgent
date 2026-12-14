use crate::icons::{UiIcon, ui_icon};
use crate::state::{AppRuntime, Message, PermissionTarget, SideTranscriptAction, TranscriptBlock};
use crate::text_cache::MacTextCache;
use crate::theme::*;
use crate::views::chat_viewport;
use crate::views::{bold_font, leaf_primary_btn, mono_font, semibold_font};
use iced::widget::{Id, button, column, container, row, space, text};
use iced::{Alignment, Color, Element, Length, Padding};

use super::changes_card::{inline_changes_for_latest_turn, view_changes_card};
use super::chat_scroll_id;
use super::message_blocks::{MessageBlockContext, view_conversation_user, view_message_block};
use super::plan_and_media::{approval_tool_label, view_plan_progress};
use super::process_row::{TranscriptRow, transcript_rows, view_process_header};

/// Draw the session selected by `target`; the caller owns headers and composer chrome.
pub(in crate::views) fn view_chat_transcript<'a>(
    app: &'a AppRuntime,
    p: Palette,
    cache: &MacTextCache,
    target: PermissionTarget,
    content_w: f32,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let coral = rgba(p.coral);
    let main = target == PermissionTarget::Main;
    let side = &app.code_chat;
    let task_id = app.permission_task(target);
    let active_task = app.composer_task(target);
    let markdown_workspace = app.transcript_workspace(target);
    let (blocks, expanded_process, expanded_tools, tool_details, pending_tool_details, toggled_json_paths,
        visuals, changes, approvals, start_idx, running) = if main {
        (&app.transcript_blocks, &app.expanded_process, &app.expanded_tools, &app.tool_details,
            &app.pending_tool_details, &app.toggled_json_paths, &app.cached_visuals,
            &app.cached_changes, &app.cached_approvals, app.chat_history_start(), app.is_active_running())
    } else {
        (&side.blocks, &side.expanded_process, &side.expanded_tools, &side.tool_details,
            &side.pending_tool_details, &side.toggled_json_paths, &side.evidence.visuals,
            &side.evidence.changes, &side.evidence.approvals, side.history_start(), app.code_chat_is_running())
    };
    let widget_id = |suffix: &str| if main { format!("chat-{suffix}") }
        else { format!("code-chat-{}-{suffix}", task_id.unwrap_or_default()) };

    let mut stream = column![]
        .spacing(18)
        .width(Length::Fixed(content_w))
        .padding(Padding {
            top: 6.0,
            right: 4.0,
            bottom: 14.0,
            left: 0.0,
        });

    if main && app.loading_task {
        stream = stream.push(
            text("正在加载会话事件…")
                .size(13.5)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
    }

    // Keep the marker's height when the first page is reached so existing rows stay put.
    let history_marker: Element<'a, Message> = if start_idx > 0 {
        button(text("加载更早的对话").size(11.5).shaping(text::Shaping::Advanced))
            .padding([2, 8]).style(ghost_button(ink3, ink1))
            .on_press(Message::LoadEarlierChat).into()
    } else {
        space::vertical().height(Length::Fixed(1.0)).into()
    };
    stream = stream.push(container(history_marker).width(Length::Fill)
        .height(Length::Fixed(24.0)).align_x(Alignment::Center).align_y(Alignment::Center));

    // Use standard `column!` instead of `iced::widget::keyed_column` because
    // iced_widget 0.14.2's `keyed::Column::diff` calls `child.as_widget().diff(tree)`
    // directly without checking `tree.tag`, panicking with "Downcast on stateless state"
    // whenever keys shift or conversations switch between stateless/stateful rows.
    let mut history = column![].spacing(18).width(Length::Fill);
    let rows = transcript_rows(
        &blocks[start_idx..], expanded_process,
        running && app.visible_pending(target).next().is_none(),
    );
    let open_calls: std::collections::HashSet<_> = rows.iter().filter_map(|entry| match entry {
        TranscriptRow::Detail { block: TranscriptBlock::Tool { seq, call_id, .. }, .. }
            if expanded_tools.contains(seq) => Some(call_id.as_str()),
        _ => None,
    }).collect();
    // When a picture is visible inside an open detail card, omit it from the outside strips.
    let mut outside_visuals: std::collections::HashSet<_> = visuals.iter()
        .filter(|v| v.call_id.as_deref().is_some_and(|id| open_calls.contains(id)))
        .map(|v| (&v.task_id, &v.artifact_id)).collect();
    let block_context = MessageBlockContext {
        app, target, task_id, markdown_workspace: &markdown_workspace, cache, content_w, p, main,
        expanded_tools, tool_details, pending_tool_details, toggled_json_paths, visuals,
    };
    for entry in rows {
        let (blk, detail, show_body, evidence_only) = match entry {
            TranscriptRow::Process { key, items, live } => {
                history = history.push(view_process_header(key, items, live, content_w, expanded_process.contains(&key), app.tone.is_dark(), Id::from(widget_id(&format!("process-{key}"))), p));
                continue;
            }
            TranscriptRow::Detail { block, show_body } => (block, true, show_body, false),
            TranscriptRow::Body(block) => (block, false, true, false),
            TranscriptRow::Evidence(block) => (block, false, false, true),
        };
        if let Some(rendered) = view_message_block(
            &block_context, blk, detail, show_body, evidence_only, &widget_id, &mut outside_visuals,
        ) {
            history = history.push(rendered);
        }
    }
    let mut has_pending = false;
    for pending in app.visible_pending(target) {
        has_pending = true;
        history = history.push(view_conversation_user(
            app, task_id, &markdown_workspace, &pending.body, pending.badge.as_deref(), &pending.attachments, None, content_w, p, cache,
            widget_id(&format!("user-pending-{}", pending.request_id)), main,
        ));
    }
    if start_idx < blocks.len() || has_pending {
        stream = stream.push(history);
    }

    // T11 · Inline Pure-Paper ChangesCard (only for edits made in the latest turn)
    if active_task.is_some_and(|task| crate::kernel::show_finished_task_changes(&task.status))
        && let Some(latest_turn) = inline_changes_for_latest_turn(blocks, changes, has_pending)
    {
        stream = stream.push(view_changes_card(latest_turn, task_id, content_w, app.tone.is_dark(), p));
    }

    // T11 · Inline NoteProposals (AGENTS.md suggestions)
    for note in app.cached_notes.iter().filter(|_| main) {
        if app.dismissed_notes.contains(&note.call_id) {
            continue;
        }
        stream = stream.push(
            container(
                column![
                    row![
                        container(ui_icon(UiIcon::Doc, 13.5, rgba(p.brand_deep)))
                            .width(Length::Fixed(24.0))
                            .height(Length::Fixed(24.0))
                            .align_x(Alignment::Center)
                            .align_y(Alignment::Center)
                            .style(move |_| flat_surface(p.brand_soft, leaf_stamp_radius())),
                        text("提议写入项目规则 (AGENTS.md)")
                            .size(12.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(rgba(p.brand_deep)),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    text(note.note.clone())
                        .size(13.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    row![
                        leaf_primary_btn(
                            "采纳写入",
                            p,
                            Message::AcceptNoteProposal(note.call_id.clone(), note.note.clone()),
                        ),
                        button(
                            text("忽略")
                                .size(12.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        )
                        .padding([6, 10])
                        .style(ghost_button(ink3, ink1))
                        .on_press(Message::DismissNoteProposal(note.call_id.clone())),
                    ]
                    .spacing(10),
                ]
                .spacing(9),
            )
            .padding(Padding::from([14, 16]))
            .width(Length::Fixed(content_w))
            .style(move |_| flat_surface(p.brand_mist, 18.0.into())),
        );
    }

    // T11 · Pending ApprovalCards (matching React `ApprovalCards.tsx`)
    for ap in approvals {
        let action_label = approval_tool_label(&ap.tool);
        let mut actions = row![
            leaf_primary_btn(
                "允许这一次",
                p,
                Message::DecideApproval {
                    call_id: ap.call_id.clone(),
                    decision: "once".into(),
                },
            ),
            button(
                text("本会话允许")
                    .size(12.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            )
            .padding([7, 13])
            .style(flat_button(
                p.bg_paper,
                p.bg_tint_hover,
                ink1,
                capsule_cut_radius(),
            ))
            .on_press(Message::DecideApproval {
                call_id: ap.call_id.clone(),
                decision: "session".into(),
            }),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if ap.allow_project {
            actions = actions.push(
                button(
                    text("该项目允许")
                        .size(12.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(rgba(p.brand_deep)),
                )
                .padding([7, 13])
                .style(flat_button(
                    p.brand_soft,
                    p.bg_tint_hover,
                    rgba(p.brand_deep),
                    capsule_cut_radius(),
                ))
                .on_press(Message::DecideApproval {
                    call_id: ap.call_id.clone(),
                    decision: "project".into(),
                }),
            );
        }

        if main {
            actions = actions.push(space::horizontal());
        }
        actions = actions.push(
            button(
                text("拒绝")
                    .size(12.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(coral),
            )
            .padding([6, 12])
            .style(flat_button(
                Color::TRANSPARENT,
                p.bg_paper,
                coral,
                capsule_cut_radius(),
            ))
            .on_press(Message::DecideApproval {
                call_id: ap.call_id.clone(),
                decision: "deny".into(),
            }),
        );

        stream = stream.push(
            container(
                column![
                    row![
                        container(ui_icon(UiIcon::ShieldAsk, 14.5, coral))
                            .width(Length::Fixed(28.0))
                            .height(Length::Fixed(28.0))
                            .align_x(Alignment::Center)
                            .align_y(Alignment::Center)
                            .style(move |_| flat_surface(p.bg_paper, leaf_stamp_radius())),
                        column![
                            text(format!("需要确认 · {action_label}"))
                                .size(13.0)
                                .font(bold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            text(ap.tool.clone())
                                .size(10.5)
                                .font(mono_font())
                                .color(ink3),
                        ]
                        .spacing(1),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                    container(
                        text(ap.summary.clone())
                            .size(12.5)
                            .font(mono_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                    )
                    .padding(Padding::from([8, 12]))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
                    if main { actions.into() } else { Element::from(paper_scroll_x(actions, p).width(Length::Fill)) },
                ]
                .spacing(10),
            )
            .padding(Padding::from([14, 16]))
            .width(Length::Fixed(content_w))
            .style(move |_| flat_surface(p.coral_soft, 18.0.into())),
        );
    }

    let centered_stream = container(stream)
        .width(Length::Fill)
        .align_x(Alignment::Center);
    if main {
        return chat_viewport::preserve_chat_viewport(
            paper_scroll(centered_stream, p)
                .id(chat_scroll_id())
                .anchor_bottom()
                .on_scroll(|vp| Message::ChatScrolled { distance_from_bottom: vp.absolute_offset().y })
                .width(Length::Fill)
                .height(Length::Fill),
            app.chat_disclosure_revision,
            app.chat_history_start(),
            app.chat_scrolled_away,
            app.active_task_id.clone(),
        );
    }

    let session = task_id.unwrap_or_default().to_owned();
    let scroll_content: Element<'a, Message> = centered_stream.into();
    let scroll_content = scroll_content.map({
        let session = session.clone();
        move |msg| side_transcript_message(&session, msg)
    });
    let scroll = chat_viewport::preserve_side_chat_viewport(
        paper_scroll(scroll_content, p)
            .id(Id::from(widget_id("scroll")))
            .anchor_bottom()
            .width(Length::Fill)
            .height(Length::Fill),
        side.disclosure_revision,
        side.history_start(),
        session.clone(),
    );
    let mut body = column![scroll].spacing(8).width(Length::Fill).height(Length::Fill);
    if !side.evidence.plan.is_empty() {
        let plan = view_plan_progress(
            &side.evidence.plan, side.plan_expanded, running, p, app.tone.is_dark(), content_w,
            |expanded| Message::SideTranscript(session, SideTranscriptAction::TogglePlan(expanded)),
        );
        body = body.push(container(paper_scroll(plan, p).height(Length::Shrink))
            .width(Length::Fill).max_height(240.0).align_x(Alignment::Center));
    }
    body.into()
}

pub(super) fn side_transcript_message(task_id: &str, msg: Message) -> Message {
    let action = match msg {
        Message::ToggleProcessExpand(seq) => SideTranscriptAction::ToggleProcess(seq),
        Message::ToggleToolExpand(seq) => SideTranscriptAction::ToggleTool(seq),
        Message::ToggleJsonNode(path) => SideTranscriptAction::ToggleJson(path),
        Message::LoadEarlierChat => SideTranscriptAction::LoadEarlier,
        Message::OpenLink(link) => SideTranscriptAction::OpenLink(link, false),
        Message::PreviewFile(link) => SideTranscriptAction::OpenLink(link, true),
        Message::SelectDiffFile(turn, path) => SideTranscriptAction::OpenDiff(turn, path),
        Message::DecideApproval { call_id, decision } => SideTranscriptAction::DecideApproval(call_id, decision),
        other => return other,
    };
    Message::SideTranscript(task_id.to_owned(), action)
}
