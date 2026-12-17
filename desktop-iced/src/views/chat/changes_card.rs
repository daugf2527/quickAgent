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

pub(super) fn file_row_action(turn: usize, path: &str) -> (&'static str, Message) {
    match classify_file_open_kind(path) {
        FileOpenKind::Plugin { .. } => ("插件打开", Message::PreviewFile(path.to_owned())),
        FileOpenKind::Image { .. } => ("看图", Message::PreviewFile(path.to_owned())),
        FileOpenKind::Code { .. } => ("编辑", Message::SelectDiffFile(turn, path.to_owned())),
    }
}

pub(super) fn view_changes_card<'a>(
    summary: &TurnChangeSummary,
    task_id: Option<&str>,
    content_w: f32,
    dark: bool,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let coral = rgba(p.coral);
    let added: usize = summary.files.iter().filter(|f| !f.reverted).map(|f| f.added).sum();
    let deleted: usize = summary.files.iter().filter(|f| !f.reverted).map(|f| f.deleted).sum();
    let all_reverted = !summary.files.is_empty() && summary.files.iter().all(|f| f.reverted);
    let action = if all_reverted { "已撤销" } else { "已编辑" };
    let turn_num = summary.turn;
    let tid = task_id.unwrap_or_default().to_owned();
    let list_id = Id::from(format!("edited-files-{tid}-{turn_num}"));
    let header = row![
        container(ui_icon(UiIcon::Doc, 14.5, rgba(p.brand_deep)))
            .width(Length::Fixed(28.0))
            .height(Length::Fixed(28.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(move |_| flat_surface(p.brand_soft, leaf_stamp_radius())),
        column![
            text(format!("{action} {} 个文件", summary.files.len()))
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
        .padding([5, 10])
        .style(flat_button(
            Color::TRANSPARENT,
            p.bg_tint_hover,
            if summary.undo_available && !all_reverted { coral } else { ink3 },
            capsule_cut_radius(),
        ))
        .on_press_maybe((summary.undo_available && !all_reverted).then(|| Message::RequestConfirm(ConfirmDialogState {
            title: format!("撤销第 {turn_num} 轮文件改动？"),
            body: "将恢复该轮记录的文件改动。".into(),
            confirm_label: "确认撤销".into(),
            action: ConfirmAction::UndoTurnChanges(tid, turn_num),
        }))),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    let mut flist = column![].spacing(4);
    for f in &summary.files {
        let stat_width = (f.added.to_string().len() + f.deleted.to_string().len()) as f32 * 7.0;
        let max_units = ((content_w - 182.0 - stat_width) / 7.5).max(6.0) as usize;
        let tail = edited_path_label(&f.path, max_units);
        let clipped = tail.len() != f.path.len();
        let label = if clipped { format!("…{tail}") } else { tail.to_owned() };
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
        let (open_lbl, row_action) = file_row_action(turn_num, &f.path);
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
                    .on_press(row_action),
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

    // Roughly six 26 px rows plus their gaps. Leave room for the hover scrollbar.
    let files = container(
        paper_scroll(flist.padding(Padding { right: 10.0, ..Padding::ZERO }), p)
            .id(list_id)
            .width(Length::Fill)
            .height(Length::Shrink),
    )
    .max_height(176.0);

    container(column![header, files].spacing(10))
        .padding(Padding::from([12, 14]))
        .width(Length::Fixed(content_w))
        .style(move |_| flat_surface(p.bg_tint_solid, 18.0.into()))
        .into()
}
