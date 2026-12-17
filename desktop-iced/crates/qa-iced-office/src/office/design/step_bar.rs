//! Compact「动态美术书」Step-Book Scrubber Bar & Structure-Layer Quick Toggle.
//!
//! Displays recorded semantic art stages (`01 结构起形`, `02 黑白灰二分`, ...) with
//! their art-principle notes so the user can flip through pages of the live textbook
//! and flash the structural skeleton layer on/off with one click.

use crate::state::{DesignMessage, DesignStudioState, Message};
use crate::theme::{Palette, flat_button, flat_surface, rgba};
use crate::views::{semibold_font, ui_font};
use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Alignment, Border, Element, Length, Padding};

pub(super) fn view_step_book_bar<'a>(
    st: &'a DesignStudioState,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let has_steps = !st.doc.steps.is_empty();
    let structure_state = st.structure_layer_state();
    let live_note = st
        .last_block_note
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if !has_steps && structure_state.is_none() && live_note.is_none() {
        return None;
    }

    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let mut pills = row![
        text("动态美术书")
            .size(10.8)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(brand_deep),
    ]
    .spacing(5)
    .align_y(Alignment::Center);

    for (i, step) in st.doc.steps.iter().enumerate() {
        let active = st.active_step_index == Some(i);
        let bg = if active { p.brand_soft } else { p.bg_tint_solid };
        let fg = if active { brand_deep } else { ink2 };
        pills = pills.push(
            button(
                text(step.title.as_str())
                    .size(10.5)
                    .font(if active { semibold_font() } else { ui_font() })
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(fg),
            )
            .padding([3, 8])
            .style(flat_button(bg, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press(Message::Design(DesignMessage::SelectTextbookStep(Some(i)))),
        );
    }

    if has_steps {
        let live_active = st.active_step_index.is_none();
        let bg = if live_active { p.brand_soft } else { p.bg_tint_solid };
        let fg = if live_active { brand_deep } else { ink2 };
        pills = pills.push(
            button(
                text("当前画布")
                    .size(10.5)
                    .font(if live_active { semibold_font() } else { ui_font() })
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(fg),
            )
            .padding([3, 8])
            .style(flat_button(bg, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press(Message::Design(DesignMessage::SelectTextbookStep(None))),
        );
    }

    let pills_scroll = scrollable(pills)
        .direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::new().width(0).scroller_width(0),
        ))
        .width(Length::Fill);

    let mut top_row = row![pills_scroll].spacing(8).align_y(Alignment::Center);

    if let Some((_, visible)) = structure_state {
        let label = if visible { "结构线：开" } else { "结构线：关" };
        let bg = if visible { p.brand_soft } else { p.bg_tint_solid };
        let fg = if visible { brand_deep } else { ink2 };
        top_row = top_row.push(
            button(
                text(label)
                    .size(10.5)
                    .font(if visible { semibold_font() } else { ui_font() })
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(fg),
            )
            .padding([3, 8])
            .style(flat_button(bg, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press(Message::Design(DesignMessage::ToggleStructureLayer)),
        );
    }

    let mut col = column![top_row].spacing(3).width(Length::Fill);

    // Show the art-theory principle caption for the selected step, or live block narration.
    if let Some(step_idx) = st.active_step_index
        && let Some(step) = st.doc.steps.get(step_idx)
        && !step.principle.trim().is_empty()
    {
        col = col.push(
            row![
                text(format!("【{}】", step.title))
                    .size(10.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
                text(step.principle.as_str())
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3)
                    .width(Length::Fill),
                space::horizontal().width(Length::Fixed(4.0)),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        );
    } else if let Some(note) = live_note {
        col = col.push(
            row![
                text("当前块面 ·")
                    .size(10.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
                text(note)
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2)
                    .width(Length::Fill),
                space::horizontal().width(Length::Fixed(4.0)),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        );
    } else if let Some(step) = st.doc.steps.last()
        && !step.principle.trim().is_empty()
    {
        col = col.push(
            row![
                text(format!("最新阶段 · 【{}】", step.title))
                    .size(10.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
                text(step.principle.as_str())
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3)
                    .width(Length::Fill),
                space::horizontal().width(Length::Fixed(4.0)),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        );
    }

    Some(
        container(col)
            .width(Length::Fill)
            .padding(Padding::from([5, 12]))
            .style(move |_| {
                flat_surface(p.bg_tint_panel, 0.0.into()).border(Border {
                    color: rgba(p.ink_4).scale_alpha(0.22),
                    width: 1.0,
                    radius: 0.0.into(),
                })
            })
            .into(),
    )
}
