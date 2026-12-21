use crate::icons::{UiIcon, material_file_icon, ui_icon};
use crate::kernel::{FileOpenKind, TurnChangeSummary, classify_file_open_kind};
use crate::state::{ConfirmAction, ConfirmDialogState, Message, TranscriptBlock};
use crate::theme::*;
use crate::views::{mono_font, semibold_font};
use iced::widget::{Id, button, column, container, row, space, text, tooltip};
use iced::{Alignment, Color, Element, Length, Padding};

use super::{edited_path_label, floating_picker_style};

fn user_turn(block: &TranscriptBlock) -> Option<usize> {
    match block {
        TranscriptBlock::User { turn, interjection: false, .. } if *turn > 0 => Some(*turn),
        _ => None,
    }
}

fn has_edits(summary: &TurnChangeSummary) -> bool {
    summary.files.iter().any(|file| !file.reverted)
}

/// Only close a visible turn when a new user turn starts. Interjections and
/// repeated prompts in the same turn must not split its process or duplicate its card.
pub(super) fn changes_before_user<'a>(
    visible_turn: &mut Option<usize>,
    block: &TranscriptBlock,
    changes: &'a [TurnChangeSummary],
) -> Option<&'a TurnChangeSummary> {
    let next = user_turn(block)?;
    let previous = visible_turn.replace(next)?;
    if previous >= next {
        return None;
    }
    // Both transcript caches keep summaries ordered by turn, omitting read-only turns.
    let index = changes.binary_search_by_key(&previous, |summary| summary.turn).ok()?;
    let summary = &changes[index];
    has_edits(summary).then_some(summary)
}

/// The tail has no following user boundary. Never append an older edit to a
/// read-only answer or to an optimistic prompt.
pub(super) fn inline_changes_for_latest_turn<'a>(
    blocks: &[TranscriptBlock],
    changes: &'a [TurnChangeSummary],
    has_pending: bool,
) -> Option<&'a TurnChangeSummary> {
    if has_pending {
        return None;
    }
    let latest = changes.last()?;
    if blocks.iter().rev().find_map(user_turn).is_some_and(|turn| turn != latest.turn) {
        return None;
    }
    has_edits(latest).then_some(latest)
}

/// The filename can still open a historical text diff when the working copy is gone.
/// The trailing action always targets the live file, never the historical version.
pub(super) fn file_row_action(
    turn: usize,
    path: &str,
    missing: bool,
) -> (&'static str, Option<Message>, Option<Message>) {
    let kind = classify_file_open_kind(path);
    let open = (!missing).then(|| Message::PreviewFile(path.to_owned()));
    let (label, row) = match kind {
        FileOpenKind::Plugin { .. } => ("插件打开", open.clone()),
        FileOpenKind::Image { .. } => ("看图", open.clone()),
        FileOpenKind::Code { .. } => ("编辑", Some(Message::SelectDiffFile(turn, path.to_owned()))),
    };
    (if missing { "已删除" } else { label }, row, open)
}

pub(super) fn view_changes_card<'a>(
    summary: &TurnChangeSummary,
    task_id: Option<&str>,
    missing_paths: Option<&std::collections::HashSet<String>>,
    content_w: f32,
    dark: bool,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let added: usize = summary.files.iter().filter(|f| !f.reverted).map(|f| f.added).sum();
    let deleted: usize = summary.files.iter().filter(|f| !f.reverted).map(|f| f.deleted).sum();
    let all_reverted = !summary.files.is_empty() && summary.files.iter().all(|f| f.reverted);
    let action = if all_reverted { "已撤销" } else { "已编辑" };
    let turn_num = summary.turn;
    let tid = task_id.unwrap_or_default().to_owned();
    let list_id = Id::from(format!("edited-files-{tid}-{turn_num}"));

    // Plan B: frameless, flush-left header aligned with assistant prose (no grey box, no divider line)
    let diff_pill = container(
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
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([2, 7])
    .style(move |_| flat_surface(p.bg_tint_solid, 6.0.into()));

    let header = row![
        text(format!("{action} {} 个文件", summary.files.len()))
            .size(13.0)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        diff_pill,
        space::horizontal(),
        button(
            row![
                text(if all_reverted { "已撤销" } else { "撤销" })
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(if summary.undo_available && !all_reverted { coral } else { ink3 }),
                ui_icon(
                    UiIcon::Rewind,
                    11.5,
                    if summary.undo_available && !all_reverted { coral } else { ink3 },
                ),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding([3, 8])
        .style(flat_button(
            Color::TRANSPARENT,
            p.bg_tint_hover,
            if summary.undo_available && !all_reverted { coral } else { ink3 },
            6.0.into(),
        ))
        .on_press_maybe((summary.undo_available && !all_reverted).then(|| Message::RequestConfirm(ConfirmDialogState {
            title: format!("撤销第 {turn_num} 轮文件改动？"),
            body: "将恢复该轮记录的文件改动。".into(),
            confirm_label: "确认撤销".into(),
            action: ConfirmAction::UndoTurnChanges(tid, turn_num),
        }))),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let mut flist = column![].spacing(2);
    for f in &summary.files {
        let missing = missing_paths.is_some_and(|paths| paths.contains(&f.path));
        let stat_width = (f.added.to_string().len() + f.deleted.to_string().len()) as f32 * 7.0;
        let max_units = ((content_w - 156.0 - stat_width) / 7.5).max(6.0) as usize;
        let tail = edited_path_label(&f.path, max_units);
        let clipped = tail.len() != f.path.len();
        let label = if clipped { format!("…{tail}") } else { tail.to_owned() };
        let path_text = text(label)
            .size(12.0)
            .font(mono_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(if missing { ink3 } else { ink1 })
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
        let (open_lbl, row_action, open_action) = file_row_action(turn_num, &f.path, missing);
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
                .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into())),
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
                    .padding(Padding {
                        top: 5.0,
                        right: 8.0,
                        bottom: 5.0,
                        left: 0.0,
                    })
                    .style(flat_button(
                        Color::TRANSPARENT,
                        p.brand_soft,
                        ink1,
                        6.0.into(),
                    ))
                    .on_press_maybe(row_action),
                button(
                    text(open_lbl)
                        .size(11.0)
                        .shaping(text::Shaping::Advanced),
                )
                .padding([3, 7])
                .style(move |_theme, status| {
                    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
                    button::Style {
                        background: Some(iced::Background::Color(if missing {
                            p.bg_tint_solid
                        } else if hovered {
                            p.brand_soft
                        } else {
                            Color::TRANSPARENT
                        })),
                        text_color: if hovered { brand_deep } else { ink3 },
                        border: iced::Border {
                            color: Color::TRANSPARENT,
                            width: 0.0,
                            radius: 6.0.into(),
                        },
                        shadow: iced::Shadow::default(),
                        snap: true,
                    }
                })
                .on_press_maybe(open_action),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        );
    }

    // Roughly six 26 px rows plus their gaps. Leave room for the hover scrollbar.
    let files = container(
        paper_scroll(flist.padding(Padding { right: 8.0, ..Padding::ZERO }), p)
            .id(list_id)
            .width(Length::Fill)
            .height(Length::Shrink),
    )
    .max_height(176.0);

    container(column![header, files].spacing(6))
        .padding(Padding {
            top: 2.0,
            right: 0.0,
            bottom: 2.0,
            left: 0.0,
        })
        .width(Length::Fixed(content_w))
        .into()
}
