//! A read-only view of the selected turn's snapshot, in the existing file tab.
use crate::kernel::{DiffLineKind, DiffRenderLine};
use crate::state::{Message, PreviewDiff};
use crate::theme::*;
use crate::views::{mono_font, preview_editor};
use iced::widget::{column, container, row, space, text};
use iced::{Alignment, Color, Element, Length, Padding};

use super::inspector::inspector_command;

pub(super) fn view_diff(diff: &PreviewDiff, p: Palette) -> Element<'_, Message> {
    let mut controls = row![
        text(format!("第 {} 轮", diff.turn)).size(11).color(rgba(p.ink_2)),
        space::horizontal(),
    ].spacing(6).align_y(Alignment::Center);
    if let Some(Ok(lines)) = &diff.result && !lines.is_empty() {
        let added = lines.iter().filter(|l| l.kind == DiffLineKind::Added).count();
        let deleted = lines.iter().filter(|l| l.kind == DiffLineKind::Deleted).count();
        controls = controls
            .push(text(format!("+{added}")).font(mono_font()).size(11).color(rgba(p.brand_deep)))
            .push(text(format!("-{deleted}")).font(mono_font()).size(11).color(rgba(p.coral)))
            .push(inspector_command(if diff.split { "合并视图" } else { "拆分视图" }, Message::ToggleDiffLayout, p));
    }
    controls = controls.push(inspector_command("隐藏更改", Message::ToggleEditorChanges, p));
    let message = |s: &str| -> Element<'_, Message> {
        container(text(s.to_owned()).size(12).color(rgba(p.ink_2)))
            .padding(12).width(Length::Fill).into()
    };
    let body = match &diff.result {
        None => message("正在读取更改…"),
        Some(Err(error)) => message(error),
        Some(Ok(lines)) if lines.is_empty() => message("本轮没有文本差异"),
        Some(Ok(lines)) => render_lines(lines, diff.split, p),
    };
    column![controls, body].spacing(8).height(Length::Fill).into()
}

// Pair adjacent runs of deletions and additions. Unpaired lines leave the
// opposite side blank; context and hunk boundaries always realign both sides.
fn split_rows(lines: &[DiffRenderLine]) -> Vec<(Option<&DiffRenderLine>, Option<&DiffRenderLine>)> {
    use DiffLineKind::*;
    let mut rows = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if matches!(lines[i].kind, Context | HunkHeader) {
            rows.push((Some(&lines[i]), Some(&lines[i])));
            i += 1;
            continue;
        }
        let start = i;
        while i < lines.len() && lines[i].kind == Deleted { i += 1; }
        let mid = i;
        while i < lines.len() && lines[i].kind == Added { i += 1; }
        let old = &lines[start..mid];
        let new = &lines[mid..i];
        for j in 0..old.len().max(new.len()) {
            rows.push((old.get(j), new.get(j)));
        }
    }
    rows
}

fn render_lines(lines: &[DiffRenderLine], split: bool, p: Palette) -> Element<'_, Message> {
    let mut body = column![].width(Length::Fill);
    let digits = lines.iter().flat_map(|line| [line.old_no, line.new_no]).flatten().max().unwrap_or(1);
    let gutter = preview_editor::gutter_width(digits);
    let cell = |line: Option<&DiffRenderLine>, old: bool| -> Element<'_, Message> {
        let Some(line) = line else {
            return space::horizontal().width(Length::Fill).into();
        };
        let (sign, color, bg) = match line.kind {
            DiffLineKind::Deleted => ("−", rgba(p.coral), p.coral_soft),
            DiffLineKind::Added => ("+", rgba(p.brand_deep), p.brand_mist),
            DiffLineKind::Context => (" ", rgba(p.ink_2), Color::TRANSPARENT),
            DiffLineKind::HunkHeader => ("", rgba(p.ink_2), p.bg_tint_solid),
        };
        let number = if !split { line.new_no.or(line.old_no) } else if old { line.old_no } else { line.new_no };
        let label = number.map(|n| n.to_string()).unwrap_or_default();
        let code = line.text.replace('\t', "    ");
        let ink = if line.kind == DiffLineKind::HunkHeader { color } else { rgba(p.ink_1) };
        container(row![
            text(label).font(mono_font()).size(11).width(gutter).align_x(Alignment::End).color(color),
            text(sign).font(mono_font()).size(12).width(10).color(color),
            text(code).font(mono_font()).size(12).color(ink).width(Length::Fill).wrapping(text::Wrapping::WordOrGlyph)
                .shaping(text::Shaping::Advanced),
        ].spacing(5).align_y(Alignment::Start))
        .width(Length::Fill).padding([2, 0])
        .style(move |_| flat_surface(bg, 0.0.into())).into()
    };
    if split {
        for (old, new) in split_rows(lines) {
            body = body.push(row![cell(old, true), cell(new, false)].width(Length::Fill));
        }
    } else {
        for line in lines {
            body = body.push(cell(Some(line), false));
        }
    }
    let content = body.padding(Padding { right: 10.0, bottom: 12.0, ..Padding::ZERO });
    paper_scroll(content, p).width(Length::Fill).height(Length::Fill).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::compute_diff_render_lines;

    #[test]
    fn split_realigns_after_uneven_replacements_and_keeps_large_additions() {
        let lines = compute_diff_render_lines("a\nb\nc\nd", "a\nx\nd");
        let rows = split_rows(&lines);
        assert_eq!(rows[1].0.unwrap().text, "b");
        assert_eq!(rows[1].1.unwrap().text, "x");
        assert!(rows[2].1.is_none());
        assert_eq!(rows[3].1.unwrap().new_no, Some(3));
        let lines = compute_diff_render_lines("", &vec!["line"; 501].join("\n"));
        assert_eq!(split_rows(&lines).last().unwrap().1.unwrap().new_no, Some(501));
    }
}
