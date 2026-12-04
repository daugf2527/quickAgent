use crate::icons::chevron_icon;
use crate::state::{Message, TranscriptBlock};
use crate::theme::{Palette, ghost_button, rgba};
use crate::views::{mono_font, semibold_font, status_color};
use crate::widgets::leaf_dot;
use iced::widget::{Id, button, column, container, row, text};
use iced::{Alignment, Element, Length, Padding};

use super::{header_tip, truncate_single_line};

pub(super) enum TranscriptRow<'a> {
    Process { key: i64, items: &'a [TranscriptBlock], live: bool },
    Detail { block: &'a TranscriptBlock, show_body: bool },
    Body(&'a TranscriptBlock),
    Evidence(&'a TranscriptBlock),
}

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

pub(super) fn view_process_header<'a>(key: i64, items: &[TranscriptBlock], live: bool, content_w: f32,
    open: bool, dark: bool, id: Id, p: Palette) -> Element<'a, Message> {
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
            text(format!("· 共 {step_count} 步"))
                .size(11.0)
                .font(mono_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
    }

    header_row = header_row.push(
        container(chevron_icon(open, dark))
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
    .id(id)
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
                top: 2.0,
                right: 0.0,
                bottom: 2.0,
                left: 16.0,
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
