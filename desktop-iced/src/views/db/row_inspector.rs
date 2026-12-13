//! Vertical Row Inspector drawer for Database Studio.
//!
//! Displays every column of the selected row vertically with live field filtering,
//! pretty-printed JSON, and automatic human-readable Unix timestamp decoding so
//! backend engineers don't have to scroll horizontally across 50-column tables.

use super::grid;
use crate::kernel::format_unix_timestamp_hint;
use crate::state::{
    DbMessage, DbSelection, DbStudioState, DbTab, Message, db_display_value, value_text,
};
use crate::theme::{Palette, flat_surface, paper_scroll, rgba};
use crate::views::ui::paper_input_style;
use crate::views::{mono_font, semibold_font};
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Border, Element, Length};
use serde_json::Value;

pub(super) fn view<'a>(
    db: &'a DbStudioState,
    tab: &'a DbTab,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let g = &tab.grid;
    if !g.show_inspector || g.editing.is_some() {
        return None;
    }
    let row_idx = g.selection.and_then(DbSelection::row)?;
    let selected_col = g.selection.and_then(DbSelection::column);
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let query = db.inspector_filter.trim().to_ascii_lowercase();
    let header = row![
        text(format!("整行详情 · R{}", g.offset + row_idx + 1))
            .size(13.0)
            .font(semibold_font())
            .color(ink1)
            .shaping(text::Shaping::Advanced),
        space::horizontal(),
        text(format!("{} 列", g.columns.len()))
            .size(11.0)
            .font(mono_font())
            .color(ink3),
    ]
    .align_y(Alignment::Center);

    let filter_box = text_input("搜索字段名或值…", &db.inspector_filter)
        .size(11.5)
        .padding([5, 9])
        .style(paper_input_style(p))
        .on_input(|s| Message::Db(DbMessage::InspectorFilter(s)));

    let mut fields = column![].spacing(6).width(Length::Fill);
    let mut shown = 0usize;
    for (col_idx, col) in g.columns.iter().enumerate() {
        let Some(raw_val) = g.value(row_idx, col_idx) else {
            continue;
        };
        let display_val = db_display_value(raw_val);
        let text_val = value_text(display_val);
        if !query.is_empty()
            && !col.name.to_ascii_lowercase().contains(&query)
            && !text_val.to_ascii_lowercase().contains(&query)
        {
            continue;
        }
        shown += 1;
        let is_selected = selected_col == Some(col_idx);
        let pretty = display_val
            .as_str()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .or_else(|| {
                matches!(display_val, Value::Object(_) | Value::Array(_))
                    .then(|| display_val.clone())
            })
            .and_then(|v| serde_json::to_string_pretty(&v).ok());
        let ts_hint = format_unix_timestamp_hint(display_val);
        let value_body = pretty.unwrap_or_else(|| {
            if display_val.is_null() {
                "NULL".to_owned()
            } else {
                text_val
            }
        });

        let mut card_col = column![
            row![
                text(&col.name)
                    .size(11.5)
                    .font(mono_font())
                    .color(if is_selected { brand_deep } else { ink1 }),
                space::horizontal(),
                text(format!(
                    "{}{}",
                    col.data_type,
                    if col.primary_key { " · PK" } else { "" }
                ))
                .size(10.0)
                .font(mono_font())
                .color(ink3),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(4);

        if let Some(ts) = ts_hint {
            card_col = card_col.push(
                container(
                    text(format!("⏱ {ts}"))
                        .size(10.5)
                        .font(mono_font())
                        .color(brand_deep),
                )
                .padding([2, 6])
                .style(move |_| flat_surface(p.brand_soft, 6.0.into())),
            );
        }

        if value_body.len() > 240 || value_body.contains('\n') {
            card_col = card_col.push(grid::rich(value_body, 290.0, p, true));
        } else {
            card_col = card_col.push(
                text(value_body)
                    .size(11.5)
                    .font(mono_font())
                    .color(if display_val.is_null() { ink3 } else { ink2 })
                    .shaping(text::Shaping::Advanced),
            );
        }

        let card_bg = if is_selected {
            p.brand_mist
        } else {
            p.bg_tint_solid
        };
        let card_border = if is_selected {
            brand.scale_alpha(0.45)
        } else {
            rgba(p.ink_4).scale_alpha(0.18)
        };
        fields = fields.push(
            button(
                container(card_col)
                    .padding([7, 9])
                    .width(Length::Fill)
                    .style(move |_| {
                        flat_surface(card_bg, 8.0.into()).border(Border {
                            color: card_border,
                            width: 1.0,
                            radius: 8.0.into(),
                        })
                    }),
            )
            .padding(0)
            .width(Length::Fill)
            .style(|_, _| button::Style::default())
            .on_press(Message::Db(DbMessage::Select(DbSelection::Cell(
                row_idx, col_idx,
            )))),
        );
    }

    if shown == 0 {
        fields = fields.push(
            text("无匹配字段")
                .size(11.5)
                .color(ink3)
                .shaping(text::Shaping::Advanced),
        );
    }

    Some(
        container(
            column![
                header,
                filter_box,
                paper_scroll(fields, p)
                    .width(Length::Fill)
                    .height(Length::Fill),
            ]
            .spacing(8)
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .width(Length::Fixed(336.0))
        .height(Length::Fill)
        .padding([10, 10])
        .style(move |_| {
            flat_surface(p.bg_paper, 10.0.into()).border(Border {
                color: rgba(p.ink_4).scale_alpha(0.22),
                width: 1.0,
                radius: 10.0.into(),
            })
        })
        .into(),
    )
}
