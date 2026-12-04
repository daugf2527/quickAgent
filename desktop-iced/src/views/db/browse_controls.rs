use super::{control, grid::cell_preview_text};
use crate::kernel::db_large_cell_query;
use crate::state::{DbGrid, DbMessage, DbSelection, DbTab, Message};
use crate::theme::{Palette, paper_scroll, rgba};
use crate::views::mono_font;
use iced::widget::{column, container, text};
use iced::{Element, Length};
use serde_json::Value;

fn preview_text(value: &str, one_line: bool) -> String {
    value
        .chars()
        .map(|ch| match ch {
            '\n' | '\r' | '\t' if one_line => ' ',
            '\n' | '\r' | '\t' => ch,
            '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => '\u{fffd}',
            ch if ch.is_control() => '\u{fffd}',
            ch => ch,
        })
        .collect()
}

pub(super) fn preview_cell(
    grid: &DbGrid,
    row: usize,
    column: usize,
    width: f32,
    p: Palette,
) -> Option<Element<'static, Message>> {
    let excerpt = grid.lob_previews.get(&(row, column))?.as_str()?;
    let label = format!("[预览] {}", preview_text(excerpt, true));
    // Selectable rich text has its own clipboard path; use plain text here.
    Some(
        text(cell_preview_text(&label, width, 25.0))
            .size(12)
            .color(rgba(p.ink_2))
            .shaping(text::Shaping::Advanced)
            .wrapping(text::Wrapping::None)
            .into(),
    )
}

pub(super) fn large_cell_detail(tab: &DbTab, p: Palette) -> Option<Element<'_, Message>> {
    let g = &tab.grid;
    let DbSelection::Cell(r, c) = g.selection? else {
        return None;
    };
    let preview = g.lob_previews.get(&(r, c))?.as_str()?;
    let mut detail = column![control(
        "读取当前完整值",
        db_large_cell_query(tab, r, c)
            .is_some()
            .then_some(DbMessage::ReadLargeCell),
        p
    )]
    .spacing(4);
    let (label, value) = match g
        .lob_detail
        .as_ref()
        .filter(|(coordinates, _)| *coordinates == (r, c))
    {
        Some((_, Ok(value))) => {
            let is_json = g.columns.get(c).is_some_and(|column| {
                matches!(column.data_type.to_ascii_lowercase().as_str(), "json" | "jsonb")
            });
            if is_json {
                let json = if tab.grid.browse_metadata.as_ref().is_some_and(|m| m.dialect == crate::kernel::DbDialect::Postgres) {
                    value.as_str().unwrap_or_default().to_owned()
                } else {
                    value.to_string()
                };
                ("当前值 · JSON", json)
            } else if let Value::String(s) = value {
                ("当前值", s.clone())
            } else if let Some(base64) = value["data"].as_str()
                && value["encoding"].as_str() == Some("base64")
            {
                ("当前值 · Base64", base64.to_owned())
            } else {
                ("当前值", value.to_string())
            }
        }
        Some((_, Err(error))) => {
            detail = detail.push(
                text(error)
                    .size(11)
                    .color(rgba(p.ink_2))
                    .shaping(text::Shaping::Advanced),
            );
            ("预览", preview_text(preview, false))
        }
        None => ("预览", preview_text(preview, false)),
    };
    Some(
        detail
            .push(
                text(label)
                    .size(11)
                    .color(rgba(p.ink_2))
                    .shaping(text::Shaping::Advanced),
            )
            .push(
                paper_scroll(
                    container(
                        text(value)
                            .font(mono_font())
                            .size(12)
                            .shaping(text::Shaping::Advanced)
                            .wrapping(text::Wrapping::WordOrGlyph),
                    )
                    .padding([4, 8]),
                    p,
                )
                .height(Length::Fixed(72.0))
                .width(Length::Fill),
            )
            .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::preview_text;

    #[test]
    fn grid_excerpt_stays_on_one_line_without_format_controls() {
        assert_eq!(
            preview_text("start\r\n\t文本\u{202e}\0end", true),
            "start   文本\u{fffd}\u{fffd}end"
        );
        assert_eq!(preview_text("first\nsecond", false), "first\nsecond");
    }
}
