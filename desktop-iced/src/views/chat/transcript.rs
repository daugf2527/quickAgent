use crate::icons::{
    UiIcon, chevron_icon, material_file_icon, ui_icon,
};
use crate::kernel::{
    FileOpenKind, classify_file_open_kind, workspace_basename,
};
use crate::markdown_view::{MarkdownMedia, render_markdown, render_reasoning};
use crate::state::*;
use crate::text_cache::MacTextCache;
use crate::theme::*;
use crate::views::{bold_font, leaf_primary_btn, mono_font, semibold_font, status_color, ui_font};
use crate::widgets::leaf_dot;
use iced::widget::{
    Id, button, column, container, image, row, space, stack, svg, text, text_editor,
    tooltip,
};
use iced::{Alignment, Background, Border, Color, ContentFit, Element, Length, Padding};

use super::composer::{attachment_type_label, composer_tip};
use super::plan_and_media::{approval_tool_label, view_plan_progress, view_visual_evidence_strip};
use super::{
    TranscriptRow, chat_scroll_id, edited_path_label, floating_picker_style,
    header_tip, truncate_single_line, view_composer, view_conversation_header, view_user_text,
};
use crate::views::chat_viewport;
use crate::views::ui::view_studio_context_chip;

pub(super) fn transcript_rows<'a>(
    blocks: &'a [TranscriptBlock],
    expanded: &std::collections::HashSet<i64>,
    running: bool,
) -> Vec<TranscriptRow<'a>> {
    use TranscriptBlock::{Assistant, Subagent, Tool};
    let process = |block: &TranscriptBlock| matches!(block, Assistant { .. } | Tool { .. } | Subagent { .. });
    let has_visible_body = |block: &TranscriptBlock| {
        matches!(block, Assistant { text, question, .. } if !text.trim().is_empty() || question.is_some())
    };
    let mut rows = Vec::new();
    let mut sections = blocks
        .chunk_by(|a, b| process(a) && process(b) && !has_visible_body(a))
        .peekable();
    while let Some(items) = sections.next() {
        if !process(&items[0]) {
            rows.push(TranscriptRow::Body(&items[0]));
            continue;
        }
        let live = running && sections.peek().is_none();
        let conclusion = items.last().filter(|block| has_visible_body(block));
        let has_detail = items.len() > 1 || match &items[0] {
            Assistant { reasoning, tool_progress, .. } => {
                !reasoning.trim().is_empty() || tool_progress.is_some()
            }
            _ => true,
        };
        if has_detail {
            let key = match items[0] {
                Assistant { seq, .. } | Tool { seq, .. } | Subagent { seq, .. } => seq,
                _ => unreachable!(),
            };
            rows.push(TranscriptRow::Process { key, items, live });
            for block in items {
                if expanded.contains(&key) {
                    rows.push(TranscriptRow::Detail {
                        block,
                        show_body: !conclusion.is_some_and(|final_block| std::ptr::eq(final_block, block)),
                    });
                }
                if matches!(block, Tool { .. }) {
                    rows.push(TranscriptRow::Evidence(block));
                }
            }
        }
        if let Some(conclusion) = conclusion {
            rows.push(TranscriptRow::Body(conclusion));
        }
    }
    rows
}

pub(super) fn process_summary(items: &[TranscriptBlock], live: bool) -> (String, bool) {
    use TranscriptBlock::{Assistant, Subagent, Tool};
    let tool_label = |meta: &crate::tool_format::ToolDisplayMeta| {
        if meta.summary.is_empty() { meta.title.clone() } else { format!("{} · {}", meta.title, meta.summary) }
    };
    let reasoning_line = crate::markdown_view::reasoning_summary;
    if live {
        for item in items.iter().rev() {
            match item {
                Tool { meta, status, .. } if status == "running" => return (tool_label(meta), true),
                Subagent { title, status, .. } if matches!(status.as_str(), "running" | "in_progress" | "queued") => {
                    return (title.clone(), true);
                }
                Assistant { reasoning, text, streaming, tool_progress, .. } => {
                    if *streaming && let Some(progress) = tool_progress {
                        return (progress.clone(), true);
                    }
                    if text.trim().is_empty() && let Some(line) = reasoning_line(reasoning) {
                        return (line, true);
                    }
                }
                _ => {}
            }
        }
    }
    for item in items.iter().rev() {
        match item {
            Tool { meta, .. } => return (tool_label(meta), false),
            Subagent { title, .. } => return (title.clone(), false),
            Assistant { reasoning, .. } => {
                if let Some(line) = reasoning_line(reasoning) {
                    return (line, false);
                }
            }
            _ => {}
        }
    }
    ("执行过程".into(), false)
}

fn view_process_header<'a>(key: i64, items: &[TranscriptBlock], live: bool, content_w: f32,
    app: &AppRuntime, p: Palette) -> Element<'a, Message> {
    let open = app.expanded_process.contains(&key);
    let (summary, active) = process_summary(items, live);
    let step_count = items
        .iter()
        .filter(|b| matches!(b, TranscriptBlock::Tool { .. } | TranscriptBlock::Subagent { .. }))
        .count();
    let ink = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);

    let mut header_row = row![
        container(leaf_dot(
            6.0,
            if active || live { brand } else { rgba(p.ink_4) },
        ))
        .padding(Padding { top: 6.0, ..Padding::ZERO }),
        container(
            text(summary)
                .size(12.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .wrapping(text::Wrapping::WordOrGlyph)
                .color(ink),
        )
        .max_width((content_w - 118.0).max(12.0)),
    ]
    .spacing(8)
    .align_y(Alignment::Start);

    if step_count >= 2 {
        header_row = header_row.push(
            container(
                text(format!("共 {step_count} 步"))
                    .size(10.5)
                    .font(mono_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([1, 7])
            .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into())),
        );
    }

    header_row = header_row.push(
        container(chevron_icon(open, app.tone.is_dark()))
            .padding(Padding { top: 2.0, ..Padding::ZERO }),
    );

    let toggle = button(header_row)
        .padding([3, 6])
        .style(ghost_button(ink, rgba(p.ink_1)))
        .on_press(Message::ToggleProcessExpand(key));
    let header_el: Element<'a, Message> = container(header_tip(
        toggle,
        if open { "收起执行过程" } else { "展开执行过程" },
        p,
    ))
    .id(Id::from(format!("chat-process-{key}")))
    .into();

    // While actively running and collapsed, surface the most recent 4 actions as a
    // compact live trail so long multi-tool turns never leave a blank canvas; once
    // the turn completes (`live == false`), it collapses cleanly back to the header.
    if live && !open && step_count >= 1 {
        let recent: Vec<&TranscriptBlock> = items
            .iter()
            .filter(|b| matches!(b, TranscriptBlock::Tool { .. } | TranscriptBlock::Subagent { .. }))
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let mut trail = column![].spacing(4).width(Length::Fill);
        for blk in recent {
            match blk {
                TranscriptBlock::Tool { meta, status, .. } => {
                    let dot_c = status_color(status, p);
                    let line = if meta.summary.is_empty() {
                        meta.title.clone()
                    } else {
                        format!("{} · {}", meta.title, meta.summary)
                    };
                    let mut r = row![
                        container(leaf_dot(5.0, dot_c))
                            .padding(Padding { top: 5.5, ..Padding::ZERO }),
                        container(
                            text(truncate_single_line(&line, 86))
                                .size(11.5)
                                .shaping(text::Shaping::Advanced)
                                .wrapping(text::Wrapping::None)
                                .color(if status == "running" { ink } else { ink3 }),
                        )
                        .width(Length::Fill)
                        .clip(true),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Start);
                    if let Some(dur) = &meta.duration_label {
                        r = r.push(
                            text(dur.clone())
                                .size(10.0)
                                .font(mono_font())
                                .color(rgba(p.ink_4)),
                        );
                    }
                    trail = trail.push(r);
                }
                TranscriptBlock::Subagent { title, status, .. } => {
                    let dot_c = status_color(status, p);
                    trail = trail.push(
                        row![
                            container(leaf_dot(5.0, dot_c))
                                .padding(Padding { top: 5.5, ..Padding::ZERO }),
                            text(truncate_single_line(&format!("子代理 · {title}"), 86))
                                .size(11.5)
                                .shaping(text::Shaping::Advanced)
                                .wrapping(text::Wrapping::None)
                                .color(ink3),
                        ]
                        .spacing(7)
                        .align_y(Alignment::Start),
                    );
                }
                _ => {}
            }
        }
        let trail_box = container(trail)
            .width(Length::Fill)
            .padding(Padding {
                top: 5.0,
                right: 10.0,
                bottom: 6.0,
                left: 12.0,
            })
            .style(move |_| {
                flat_surface(p.bg_tint_solid.scale_alpha(0.45), 10.0.into()).border(Border {
                    color: rgba(p.ink_4).scale_alpha(0.18),
                    width: 1.0,
                    radius: 10.0.into(),
                })
            });
        return column![
            header_el,
            container(trail_box).padding(Padding {
                left: 14.0,
                ..Padding::ZERO
            }),
        ]
        .spacing(5)
        .width(Length::Fixed(content_w))
        .into();
    }

    header_el
}

pub(crate) fn view_copied_file_link<'a>(
    token: &str, remove: Option<Message>, p: Palette,
) -> Option<Element<'a, Message>> {
    let (uri, target) = crate::kernel::copied_file_link(token)?;
    let name = workspace_basename(&target.path);
    let link = button(row![
        material_file_icon(&target.path, 16.0),
        text(name.clone()).size(12.5).font(semibold_font())
            .shaping(text::Shaping::Advanced).wrapping(text::Wrapping::WordOrGlyph),
    ].spacing(5).align_y(Alignment::Center))
        .padding([2, 4])
        .style(ghost_button(rgba(p.brand_deep), rgba(p.ink_1)))
        .on_press(Message::PreviewFile(uri.to_owned()));
    let mut chip = row![composer_tip(link, target.path, p)].spacing(2).align_y(Alignment::Center);
    if let Some(remove) = remove {
        chip = chip.push(composer_tip(
            button(ui_icon(UiIcon::Close, 12.0, rgba(p.ink_3))).padding(3)
                .style(ghost_button(rgba(p.ink_3), rgba(p.ink_1))).on_press(remove),
            format!("移除 {name}"), p,
        ));
    }
    Some(chip.into())
}

pub(crate) fn view_user_attachments<'a>(
    app: &AppRuntime, task_id: Option<&str>, attachments: &[crate::kernel::UserAttachmentInfo],
    width: f32, p: Palette,
) -> Element<'a, Message> {
    let task_id = task_id.unwrap_or_default();
    let ink = rgba(p.ink_1);
    let muted = rgba(p.ink_3);
    let active = rgba(p.brand_deep);
    let mut cards = row![].spacing(8).align_y(Alignment::Center);
    for (index, attachment) in attachments.iter().enumerate() {
        let name = workspace_basename(&attachment.name);
        let label = truncate_single_line(&name, 22);
        let path = attachment.local_path.as_ref().or_else(|| {
            let key = attachment.download_url(task_id)?;
            app.user_attachment_paths.get(&key).and_then(Option::as_ref)
                .or_else(|| app.pending_thumbnail_paths.get(&key))
        });
        let caption = text(label).size(11.5).font(semibold_font())
            .wrapping(text::Wrapping::None).shaping(text::Shaping::Advanced).color(ink);
        let body: Element<'a, Message> = if attachment.is_image {
            let thumb: Element<'a, Message> = match path {
                Some(path) if matches!(classify_file_open_kind(&name), FileOpenKind::Image { is_svg: true }) => {
                    svg(svg::Handle::from_path(path)).width(Length::Fill).height(Length::Fill)
                        .content_fit(ContentFit::Contain).into()
                }
                Some(path) => image(image::Handle::from_path(path)).width(Length::Fill).height(Length::Fill)
                    .content_fit(ContentFit::Contain).into(),
                None => material_file_icon(&name, 26.0),
            };
            column![
                container(thumb).id(Id::from(format!("user-attachment-image-{index}")))
                    .width(Length::Fill).height(Length::Fixed(92.0))
                    .align_x(Alignment::Center).align_y(Alignment::Center),
                container(caption).clip(true),
            ].spacing(5).align_x(Alignment::Center).width(Length::Fixed(140.0)).into()
        } else {
            row![
                material_file_icon(&name, 24.0),
                column![caption, text(attachment_type_label(&name)).size(10.0)
                    .shaping(text::Shaping::Advanced).color(muted)].spacing(2),
            ].spacing(7).align_y(Alignment::Center).into()
        };
        let action = Message::OpenUserAttachment { task_id: task_id.to_owned(), attachment: attachment.clone() };
        let card = button(body).padding([6, 8]).style(flat_button(p.bg_paper, p.bg_tint_hover, active, 8.0.into()))
            .on_press(action);
        cards = cards.push(composer_tip(card, name, p));
    }
    paper_scroll_x(cards, p).width(Length::Fixed(width)).into()
}

fn view_conversation_user<'a>(
    app: &AppRuntime, body: &str, studio_badge: Option<&str>,
    attachments: &[crate::kernel::UserAttachmentInfo], turn: Option<usize>,
    content_w: f32, p: Palette, cache: &MacTextCache, id: Id,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let _brand = rgba(p.brand);
    let bubble_max_w = (content_w * 0.78).max(260.0);
    let bubble_text_w = (bubble_max_w - 36.0).max(220.0);
    let (parsed_ctx, parsed_body) = if studio_badge.is_none() {
        crate::kernel::split_studio_view_context(body)
    } else {
        (None, body.to_owned())
    };
    let effective_badge: Option<String> = studio_badge
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| parsed_ctx.map(|c| c.label));
    let clean_body = parsed_body;

    let mut stack_col = column![].spacing(5).align_x(Alignment::End);
    if let Some(badge) = effective_badge {
        stack_col = stack_col.push(view_studio_context_chip(&badge, p));
    }

    let mut ucol = column![].spacing(8);
    if !attachments.is_empty() {
        ucol = ucol.push(view_user_attachments(
            app, app.active_task_id.as_deref(), attachments, bubble_text_w, p,
        ));
    }
    if !clean_body.trim().is_empty() || attachments.is_empty() {
        ucol = ucol.push(view_user_text(&clean_body, bubble_text_w, p, cache, &app.active_workspace()));
    }

    let has_body = !clean_body.trim().is_empty();
    let mut user_actions = row![].spacing(8).align_y(Alignment::Center);
    if has_body {
        user_actions = user_actions.push(
            button(
                row![
                    ui_icon(UiIcon::Copy, 12.5, ink3),
                    text("复制")
                        .size(10.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([2, 6])
            .style(flat_button(
                Color::TRANSPARENT,
                p.bg_tint_solid,
                ink1,
                6.0.into(),
            ))
            .on_press(Message::CopyToClipboard(
                clean_body,
                "已复制消息内容".into(),
            )),
        );
    }
    user_actions = user_actions.push(
        button(
            row![
                ui_icon(UiIcon::Rewind, 12.5, ink3),
                text("回退")
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding([2, 6])
        .style(flat_button(
            Color::TRANSPARENT,
            p.bg_tint_solid,
            ink1,
            6.0.into(),
        ))
        .on_press_maybe(turn.map(Message::RewindToTurn)),
    );

    stack_col = stack_col
        .push(
            container(ucol)
                .padding(Padding::from([12, 18]))
                .max_width(bubble_max_w)
                .style(move |_| flat_surface(p.bg_user, arch_radius())),
        )
        .push(user_actions);

    container(stack_col).id(id).width(Length::Fill).align_x(Alignment::End).into()
}

pub(crate) fn view_user_question<'a>(
    app: &'a AppRuntime, target: PermissionTarget, seq: i64, question: &'a UserQuestion, p: Palette,
) -> Element<'a, Message> {
    let ink = rgba(p.ink_1);
    let muted = rgba(p.ink_2);
    let accent = rgba(p.brand_deep);
    let session = app.permission_task(target);
    let enabled = session.is_some()
        && app.composer_task(target).is_some_and(|task| task.status == "completed" && task.parent_task_id.is_none())
        && app.latest_question(target).is_some_and(|(latest, _)| latest == seq)
        && app.visible_pending(target).next().is_none()
        && !app.permission_saving(target) && !app.model_saving(target);
    let line = |label: &'a str, size, color| text(label).size(size).color(color)
        .shaping(text::Shaping::Advanced).wrapping(text::Wrapping::WordOrGlyph);
    let mut body = column![
        line("请你决定", 11.5, accent).font(semibold_font()),
        line(&question.question, 15.0, ink).font(semibold_font()),
    ].spacing(8);
    for (index, option) in question.options.iter().enumerate() {
        let mut title = row![line(&option.label, 13.0, ink).font(semibold_font())]
            .spacing(8).align_y(Alignment::Center);
        if option.recommended {
            title = title.push(container(line("推荐", 10.5, accent))
                .padding([2, 6]).style(move |_| flat_surface(p.brand_soft, 5.0.into())));
        }
        let mut copy = column![title].spacing(4).width(Length::Fill);
        if !option.description.is_empty() {
            copy = copy.push(line(&option.description, 12.0, muted));
        }
        let choice = row![copy, ui_icon(UiIcon::ArrowRight, 13.0, if enabled { accent } else { muted })]
            .spacing(8).align_y(Alignment::Center);
        let mut control = button(choice).padding([9, 11]).width(Length::Fill)
            .style(flat_button(p.bg_paper, p.bg_tint_hover, ink, 7.0.into()));
        if enabled && let Some(session) = session {
            control = control.on_press(Message::AnswerQuestion(target, session.to_owned(), seq, index));
        }
        body = body.push(control);
    }
    container(body).padding(14).width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())).into()
}

pub(super) fn view_conversation<'a>(
    app: &'a AppRuntime,
    p: Palette,
    cache: &MacTextCache,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let coral = rgba(p.coral);
    let content_w = app.center_content_width();
    let active_task = app.active_task();
    let markdown_workspace = app.active_workspace();

    let top_header = view_conversation_header(app, p);

    // FlowView shares the exact same 48px `CodexHeader` (matching React `AgentPage.tsx`)
    if app.chat_sub_view == ChatSubView::Flow {
        return column![
            top_header,
            crate::views::right_panel::view_flow_canvas(app, p),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into();
    }

    // Read-only selection mode (kept accessible via shortcut if needed, no noisy header button)
    if app.select_mode {
        let editor = text_editor(&app.select_editor)
            .on_action(Message::SelectEditorAction)
            .height(Length::Fill)
            .font(ui_font())
            .size(14.5)
            .padding(18)
            .style(move |_theme, _status| text_editor::Style {
                background: Background::Color(p.bg_tint_solid),
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: 20.0.into(),
                },
                placeholder: ink3,
                value: ink1,
                selection: p.brand_soft,
            });

        let centered_select_body = container(
            column![editor]
                .width(Length::Fixed(content_w))
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center);
        let centered_composer = container(
            container(view_composer(app, p, "输入指令，@ 引用源码 / 唤醒技能…", cache))
                .width(Length::Fixed(content_w)),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center)
        .padding(Padding {
            bottom: 14.0,
            ..Padding::ZERO
        });

        return column![top_header, centered_select_body, centered_composer]
            .spacing(10)
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
    }

    let mut stream = column![]
        .spacing(18)
        .width(Length::Fixed(content_w))
        .padding(Padding {
            top: 6.0,
            right: 4.0,
            bottom: 14.0,
            left: 0.0,
        });

    if app.loading_task {
        stream = stream.push(
            text("正在加载会话事件…")
                .size(13.5)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
    }

    let start_idx = app.chat_history_start();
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
        &app.transcript_blocks[start_idx..], &app.expanded_process,
        app.is_active_running() && app.visible_pending(PermissionTarget::Main).next().is_none(),
    );
    let open_calls: std::collections::HashSet<_> = rows.iter().filter_map(|entry| match entry {
        TranscriptRow::Detail { block: TranscriptBlock::Tool { seq, call_id, .. }, .. }
            if app.expanded_tools.contains(seq) => Some(call_id.as_str()),
        _ => None,
    }).collect();
    // When a picture is visible inside an open detail card, omit it from the outside strips.
    let mut outside_visuals: std::collections::HashSet<_> = app.cached_visuals.iter()
        .filter(|v| v.call_id.as_deref().is_some_and(|id| open_calls.contains(id)))
        .map(|v| (&v.task_id, &v.artifact_id)).collect();
    for entry in rows {
        let mut rendered: Option<Element<'a, Message>> = None;
        let (blk, detail, show_body, evidence_only) = match entry {
            TranscriptRow::Process { key, items, live } => {
                history = history.push(view_process_header(key, items, live, content_w, app, p));
                continue;
            }
            TranscriptRow::Detail { block, show_body } => (block, true, show_body, false),
            TranscriptRow::Body(block) => (block, false, true, false),
            TranscriptRow::Evidence(block) => (block, false, false, true),
        };
        let seq = blk.seq();
        match blk {
            TranscriptBlock::User {
                turn,
                text: body,
                studio_badge,
                attachments,
                ..
            } => {
                rendered = Some(view_conversation_user(
                    app, body, studio_badge.as_deref(), attachments, Some(*turn), content_w, p, cache,
                    Id::from(format!("chat-user-{seq}")),
                ));
            }
            TranscriptBlock::Assistant {
                text: body,
                reasoning,
                streaming,
                tool_progress,
                question,
                ..
            } => {
                let mut acol = column![].spacing(10);
                if detail && !reasoning.trim().is_empty() {
                    acol = acol.push(
                        container(render_reasoning(
                            reasoning, (content_w - 28.0).max(160.0), p, cache,
                            MarkdownMedia { workspace: &markdown_workspace, document: None, visual_cache: Some(&app.visual_cache_paths), task_id: app.active_task_id.as_deref() },
                        ))
                        .padding(Padding { left: 20.0, ..Padding::ZERO }),
                    );
                }
                if detail && *streaming && let Some(progress) = tool_progress {
                    acol = acol.push(
                        container(
                            row![
                                leaf_dot(6.0, brand),
                                text(progress.clone())
                                    .size(12.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(rgba(p.brand_deep)),
                            ]
                            .spacing(7)
                            .align_y(Alignment::Center),
                        )
                        .padding(Padding { left: 20.0, ..Padding::ZERO }),
                    );
                }

                if show_body && let Some(question) = question {
                    acol = acol.push(view_user_question(app, PermissionTarget::Main, seq, question, p));
                } else if show_body && !body.trim().is_empty() {
                    acol = acol.push(render_markdown(
                        body,
                        (content_w - 8.0).max(240.0),
                        p,
                        cache,
                        MarkdownMedia { workspace: &markdown_workspace, document: None, visual_cache: Some(&app.visual_cache_paths), task_id: app.active_task_id.as_deref() },
                        |code| Message::CopyToClipboard(code, "已复制代码块".into()),
                        Message::OpenLink,
                    ));
                    acol = acol.push(
                        row![
                            button(
                                row![
                                    ui_icon(UiIcon::Copy, 12.5, ink3),
                                    text("复制")
                                        .size(10.5)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink3),
                                ]
                                .spacing(4)
                                .align_y(Alignment::Center),
                            )
                            .padding([3, 7])
                            .style(flat_button(
                                Color::TRANSPARENT,
                                p.bg_tint_solid,
                                ink1,
                                6.0.into(),
                            ))
                            .on_press(Message::CopyToClipboard(
                                body.clone(),
                                "已复制助手回复".into(),
                            )),
                            text(if *streaming {
                                if let Some(progress) = tool_progress {
                                    format!("● {progress}")
                                } else {
                                    "● 输出中…".into()
                                }
                            } else {
                                String::new()
                            })
                                .size(11.0)
                                .shaping(text::Shaping::Advanced)
                                .color(brand),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    );
                }
                if (detail && (!reasoning.trim().is_empty() || (*streaming && tool_progress.is_some())))
                    || (show_body && !body.trim().is_empty())
                {
                    rendered = Some(acol.into());
                }
            }
            TranscriptBlock::Tool {
                seq,
                call_id,
                name,
                meta,
                status,
                full_args,
                full_result,
                detail_seq,
                ..
            } => {
                let open = !evidence_only && app.expanded_tools.contains(seq);
                let mut evidence = (!call_id.is_empty() && (open || evidence_only)).then(|| {
                    app.cached_visuals.iter().filter(|v| v.call_id.as_deref() == Some(call_id.as_str()))
                        .filter(|v| !evidence_only || outside_visuals.insert((&v.task_id, &v.artifact_id)))
                        .collect::<Vec<_>>()
                }).filter(|items| !items.is_empty()).map(|items| {
                    view_visual_evidence_strip(app, &items, if open { content_w - 28.0 } else { content_w }, p)
                });
                if evidence_only {
                    rendered = evidence;
                } else {
                    let loaded = app.tool_details.get(seq);
                    let preview_only = detail_seq.is_some() && loaded.is_none();
                    rendered = Some(crate::tool_format::view_tool_block(
                        *seq, name, meta, status, full_args, loaded.unwrap_or(full_result),
                        preview_only, app.pending_tool_details.contains(seq),
                        open, evidence.take(), &app.toggled_json_paths, content_w, p, app.tone.is_dark(),
                        app.cached_visuals.iter().any(|v| v.call_id.as_deref() == Some(call_id.as_str())),
                    ));
                }
            }
            TranscriptBlock::Subagent {
                task_id,
                title,
                status,
                summary,
                ..
            } => {
                let mut r = row![
                    leaf_dot(8.0, status_color(status, p)),
                    column![
                        text(format!("子代理 · {title}"))
                            .size(13.0)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        text(summary.clone())
                            .size(12.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                    ]
                    .spacing(3),
                    space::horizontal(),
                ]
                .spacing(10)
                .align_y(Alignment::Center);
                if !task_id.is_empty() {
                    r = r.push(
                        button(
                            text("查看子会话 →")
                                .size(11.5)
                                .font(bold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(rgba(p.brand_deep)),
                        )
                        .padding([5, 12])
                        .style(flat_button(
                            p.brand_soft,
                            p.bg_tint_hover,
                            rgba(p.brand_deep),
                            leaf_dual_radius(),
                        ))
                        .on_press(Message::SelectTask(task_id.clone())),
                    );
                }
                rendered = Some(
                    container(r)
                        .padding(Padding::from([12, 16]))
                        .width(Length::Fixed(content_w))
                        .style(move |_| flat_surface(p.bg_tint_solid, 18.0.into())).into(),
                );
            }
            TranscriptBlock::ObserverCard {
                title,
                reason,
                severity,
                ..
            } => {
                let bg = if severity == "warn" || severity == "high" {
                    p.coral_soft
                } else {
                    p.ochre_soft
                };
                rendered = Some(
                    container(
                        column![
                            text(format!("◈ 蓝图观察者 · {title}"))
                                .size(12.5)
                                .font(bold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            text(reason.clone())
                                .size(12.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                        ]
                        .spacing(4),
                    )
                    .padding(Padding::from([12, 16]))
                    .width(Length::Fixed(content_w))
                    .style(move |_| flat_surface(bg, 16.0.into())).into(),
                );
            }
            TranscriptBlock::TurnError {
                message,
                interrupted,
                ..
            } => {
                let bg = if *interrupted {
                    p.ochre_soft
                } else {
                    p.coral_soft
                };
                rendered = Some(
                    container(
                        text(message.clone())
                            .size(12.5)
                            .shaping(text::Shaping::Advanced)
                            .color(if *interrupted { ink1 } else { coral }),
                    )
                    .padding(Padding::from([10, 14]))
                    .width(Length::Fixed(content_w))
                    .style(move |_| flat_surface(bg, 14.0.into())).into(),
                );
            }
        }
        if let Some(rendered) = rendered {
            let _ = (seq, detail, evidence_only);
            history = history.push(rendered);
        }
    }
    let mut has_pending = false;
    for pending in app.visible_pending(PermissionTarget::Main) {
        has_pending = true;
        history = history.push(view_conversation_user(
            app, &pending.body, pending.badge.as_deref(), &pending.attachments, None, content_w, p, cache,
            Id::from(format!("chat-user-pending-{}", pending.request_id)),
        ));
    }
    if start_idx < app.transcript_blocks.len() || has_pending {
        stream = stream.push(history);
    }

    // T11 · Inline Pure-Paper ChangesCard (hide once all files in the turn are reverted)
    if active_task.is_some_and(|task| crate::kernel::show_finished_task_changes(&task.status))
        && let Some(latest_turn) = app.cached_changes.last()
        && !latest_turn.files.is_empty()
        && !latest_turn.files.iter().all(|f| f.reverted)
    {
        let added: usize = latest_turn.files.iter().filter(|f| !f.reverted).map(|f| f.added).sum();
        let deleted: usize = latest_turn.files.iter().filter(|f| !f.reverted).map(|f| f.deleted).sum();
        let all_reverted = !latest_turn.files.is_empty() && latest_turn.files.iter().all(|f| f.reverted);
        let action = if all_reverted { "已撤销" } else { "已编辑" };
        let first_path = latest_turn
            .files
            .first()
            .map(|f| f.path.clone())
            .unwrap_or_default();
        let turn_num = latest_turn.turn;
        let tid = app.active_task_id.clone().unwrap_or_default();
        let header = row![
            container(ui_icon(UiIcon::Doc, 14.5, rgba(p.brand_deep)))
                .width(Length::Fixed(28.0))
                .height(Length::Fixed(28.0))
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| flat_surface(p.brand_soft, leaf_stamp_radius())),
            column![
                text(format!("{action} {} 个文件", latest_turn.files.len()))
                    .size(12.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                row![
                    text(format!("+{added}"))
                        .size(11.0)
                        .font(mono_font())
                        .color(brand),
                    text(format!("-{deleted}"))
                        .size(11.0)
                        .font(mono_font())
                        .color(coral),
                ]
                .spacing(6),
            ]
            .spacing(1),
            space::horizontal(),
            button(
                row![
                    text(if all_reverted { "已撤销" } else { "撤销" })
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(if latest_turn.undo_available && !all_reverted { coral } else { ink3 }),
                    ui_icon(
                        UiIcon::Rewind,
                        11.5,
                        if latest_turn.undo_available && !all_reverted { coral } else { ink3 },
                    ),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([5, 10])
            .style(flat_button(
                Color::TRANSPARENT,
                p.bg_tint_hover,
                if latest_turn.undo_available && !all_reverted { coral } else { ink3 },
                capsule_cut_radius(),
            ))
            .on_press_maybe((latest_turn.undo_available && !all_reverted).then(|| Message::RequestConfirm(ConfirmDialogState {
                title: format!("撤销第 {turn_num} 轮文件改动？"),
                body: "将恢复该轮记录的文件改动。".into(),
                confirm_label: "确认撤销".into(),
                action: ConfirmAction::UndoTurnChanges(tid, turn_num),
            }))),
            button(
                text("查看变更")
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            )
            .padding([5, 12])
            .style(flat_button(
                p.bg_paper,
                p.bg_tint_hover,
                ink1,
                capsule_cut_radius(),
            ))
            .on_press(Message::SelectDiffFile(turn_num, first_path)),
        ]
        .spacing(10)
        .align_y(Alignment::Center);

        let mut flist = column![].spacing(4);
        for f in latest_turn.files.iter().take(5) {
            let stat_width = (f.added.to_string().len() + f.deleted.to_string().len()) as f32 * 7.0;
            let max_units = ((content_w - 172.0 - stat_width) / 7.5).max(6.0) as usize;
            let tail = edited_path_label(&f.path, max_units);
            let clipped = tail.len() != f.path.len();
            let label = if clipped { format!("…{tail}") } else { tail.to_owned() };
            let dark = app.tone.is_dark();
            let path_text = text(label)
                .size(11.5)
                .font(mono_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink1)
                .width(Length::Fill);
            let path_row: Element<'_, Message> = tooltip(
                path_text,
                container(
                    text(f.path.clone())
                        .size(11.5)
                        .font(mono_font())
                        .wrapping(text::Wrapping::WordOrGlyph)
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                )
                .padding([8, 12])
                .max_width(content_w.min(520.0))
                .style(move |_| floating_picker_style(p, dark)),
                tooltip::Position::Top,
            )
            .gap(6)
            .into();
            let open_lbl = match classify_file_open_kind(&f.path) {
                FileOpenKind::Plugin { .. } => "插件打开",
                FileOpenKind::Image { .. } => "看图",
                FileOpenKind::Code { .. } => "编辑",
            };
            let mut file_row_content = row![
                material_file_icon(&f.path, 16.0),
                path_row,
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .width(Length::Fill);
            if f.reverted {
                file_row_content = file_row_content.push(
                    container(
                        text("已撤销")
                            .size(10.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    )
                    .padding([1, 6])
                    .style(move |_| flat_surface(p.bg_paper, 999.0.into())),
                );
            }
            file_row_content = file_row_content
                .push(
                    text(format!("+{}", f.added))
                        .size(11.0)
                        .font(mono_font())
                        .color(if f.reverted { ink3 } else { brand }),
                )
                .push(
                    text(format!("-{}", f.deleted))
                        .size(11.0)
                        .font(mono_font())
                        .color(if f.reverted { ink3 } else { coral }),
                );
            flist = flist.push(
                row![
                    button(file_row_content)
                    .width(Length::Fill)
                    .padding([5, 8])
                    .style(flat_button(
                        Color::TRANSPARENT,
                        p.bg_tint_hover,
                        ink1,
                        8.0.into(),
                    ))
                    .on_press(Message::SelectDiffFile(turn_num, f.path.clone())),
                    button(
                        text(open_lbl)
                            .size(11.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                    )
                    .padding([4, 8])
                    .style(flat_button(
                        p.bg_paper,
                        p.bg_tint_hover,
                        ink1,
                        6.0.into(),
                    ))
                    .on_press(Message::PreviewFile(f.path.clone())),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }

        stream = stream.push(
            container(column![header, flist].spacing(10))
                .padding(Padding::from([12, 14]))
                .width(Length::Fixed(content_w))
                .style(move |_| flat_surface(p.bg_tint_solid, 18.0.into())),
        );
    }

    // T11 · Inline NoteProposals (AGENTS.md suggestions)
    for note in &app.cached_notes {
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
    for ap in &app.cached_approvals {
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

        actions = actions.push(space::horizontal());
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
                    actions,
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

    // Bottom seat: PlanProgress (variant="dock") sits directly above Composer (or Subagent read-only bar)
    let mut composer_seat = column![].spacing(8).width(Length::Fill);

    if !app.cached_plan.is_empty() {
        let docked_plan = container(view_plan_progress(
            &app.cached_plan,
            app.plan_expanded,
            app.is_active_running(),
            p,
            app.tone.is_dark(),
            content_w,
        ))
        .width(Length::Fill)
        .align_x(Alignment::Center);
        composer_seat = composer_seat.push(docked_plan);
    }

    let is_subagent = active_task
        .and_then(|t| t.parent_task_id.as_deref())
        .is_some();

    if is_subagent {
        let parent_id = active_task
            .and_then(|t| t.parent_task_id.clone())
            .unwrap_or_default();
        let sub_bar = container(
            row![
                leaf_dot(7.0, brand),
                text("正在查看子代理任务的只读记录")
                    .size(12.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
                space::horizontal(),
                button(
                    text("返回主会话")
                        .size(12.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced),
                )
                .padding([6, 14])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, rgba(p.brand_deep), capsule_cut_radius()))
                .on_press(Message::SelectTask(parent_id)),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .padding(Padding::from([10, 16]))
        .width(Length::Fixed(content_w))
        .style(move |_| flat_surface(p.bg_tint_solid, arch_radius()));

        composer_seat = composer_seat.push(
            container(sub_bar)
                .width(Length::Fill)
                .align_x(Alignment::Center),
        );
    } else {
        let centered_composer = container(
            container(view_composer(
                app,
                p,
                "输入指令、@ 引用源码或 / 唤醒技能，回车发送…",
                cache,
            ))
            .width(Length::Fixed(content_w)),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center);
        composer_seat = composer_seat.push(centered_composer);
    }

    let bottom_seat = container(composer_seat)
        .width(Length::Fill)
        .padding(Padding {
            top: 4.0,
            right: 0.0,
            bottom: 14.0,
            left: 0.0,
        });

    let scroll_pane = chat_viewport::preserve_chat_viewport(
        paper_scroll(centered_stream, p)
            .id(chat_scroll_id())
            .anchor_bottom()
            .on_scroll(|vp| Message::ChatScrolled { distance_from_bottom: vp.absolute_offset().y })
            .width(Length::Fill)
            .height(Length::Fill),
        app.chat_disclosure_revision,
    );

    // T08 · Floating `ScrollToBottom` button when scrolled up away from the newest line.
    // Keep `stack![scroll_pane, jump_slot]` unconditional so `scroll_pane` always stays at
    // `Stack -> Child[0]` and Iced never destroys/resets `scrollable::State` back to y=0!
    let jump_slot: Element<'a, Message> = if app.chat_scrolled_away {
        let jump_btn = tooltip(
            button(
                container(ui_icon(UiIcon::ArrowDown, 15.0, ink1))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .width(Length::Fixed(34.0))
            .height(Length::Fixed(34.0))
            .padding(0)
            .style(flat_button(
                p.bg_tint_solid,
                p.bg_tint_hover,
                ink1,
                999.0.into(),
            ))
            .on_press(Message::ScrollChatToBottom),
            container(
                text("回到底部")
                    .size(11.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            )
            .padding([5, 10])
            .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
            tooltip::Position::Top,
        )
        .gap(6);

        container(jump_btn)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::End)
            .padding(Padding {
                bottom: 10.0,
                ..Padding::ZERO
            })
            .into()
    } else {
        container(space())
            .width(Length::Fixed(0.0))
            .height(Length::Fixed(0.0))
            .into()
    };

    // Right-edge persistent Blueprint Observer small Tab:
    // Visible ONLY when Observer is switched ON for this session (and not currently showing the Observer tab in right panel).
    // Disappears completely when the top-right Observer toggle switch is turned OFF.
    // Kept as a constant 3rd child inside `stack!` so `scroll_pane` stays at `Child[0]` and never resets scroll.
    let observer_slot: Element<'a, Message> = if app.observer_enabled_for_active()
        && !(app.right_open && app.inspector_tab == InspectorTab::Observer)
    {
        let has_suggestion = app
            .observer
            .state
            .as_ref()
            .and_then(|s| {
                s.link.latest_suggestion.as_ref().map(|sug| {
                    !s.link
                        .dismissed_suggestion_ids
                        .iter()
                        .any(|id| id == &sug.id)
                })
            })
            .unwrap_or(false);
        let obs_busy = app.observer.loading || app.observer_is_running();
        let dot_color = if obs_busy || has_suggestion {
            rgba(p.ochre)
        } else {
            brand
        };
        let (tab_bg, tab_hover, tab_fg) = if has_suggestion {
            (p.ochre_soft, p.bg_tint_hover, rgba(p.ochre))
        } else {
            (p.brand_soft, p.bg_tint_hover, rgba(p.brand_deep))
        };
        let tab_radius = iced::border::Radius {
            top_left: 12.0,
            top_right: 0.0,
            bottom_right: 0.0,
            bottom_left: 12.0,
        };
        let edge_tab = tooltip(
            button(
                column![
                    leaf_dot(6.5, dot_color),
                    text("观")
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(tab_fg),
                    text("察")
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(tab_fg),
                    text("者")
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(tab_fg),
                ]
                .spacing(2)
                .align_x(Alignment::Center),
            )
            .padding([10, 8])
            .style(flat_button(tab_bg, tab_hover, tab_fg, tab_radius))
            .on_press(Message::ObserverOpenTab),
            container(
                text(if has_suggestion {
                    "打开观察者侧边栏（有待确认建议）"
                } else if obs_busy {
                    "观察者正在巡检当前会话…"
                } else {
                    "展开当前会话的观察者侧边栏"
                })
                .size(11.5)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            )
            .padding([5, 10])
            .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
            tooltip::Position::Left,
        )
        .gap(6);

        container(edge_tab)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::End)
            .align_y(Alignment::Center)
            .into()
    } else {
        container(space())
            .width(Length::Fixed(0.0))
            .height(Length::Fixed(0.0))
            .into()
    };

    let transcript_area: Element<'a, Message> = stack![scroll_pane, jump_slot, observer_slot]
        .width(Length::Fill)
        .height(Length::Fill)
        .into();

    column![top_header, transcript_area, bottom_seat]
        .spacing(0)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

