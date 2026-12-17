pub mod chat;
pub mod db;
pub mod editor;
pub mod office;
mod chat_viewport;
mod composer_shader;
pub mod extra_views;
pub(crate) mod horizontal_viewport;
pub mod right_panel;
pub(crate) mod preview_editor;
pub mod sidebar;
pub mod snow_effect;
pub mod weather;
pub mod ssh;
pub mod typography;
pub mod ui;
pub mod workbenches;

use crate::state::{AppRuntime, Message, ResizeSide};
use crate::theme::{Palette, flat_surface, rgba};
use iced::mouse;
use iced::widget::{container, mouse_area, space, text};
use iced::{Alignment, Color, Element, Font, Length};
use std::sync::OnceLock;

fn resolved_ui_families() -> &'static (&'static str, &'static str) {
    static FAMILIES: OnceLock<(&'static str, &'static str)> = OnceLock::new();
    FAMILIES.get_or_init(crate::font_engine::resolve_ui_family_names_static)
}

pub fn ui_font() -> Font {
    Font::with_name(resolved_ui_families().0)
}

pub fn bold_font() -> Font {
    Font {
        weight: iced::font::Weight::Bold,
        ..ui_font()
    }
}

pub fn semibold_font() -> Font {
    Font {
        weight: iced::font::Weight::Semibold,
        ..ui_font()
    }
}

pub fn mono_font() -> Font {
    Font::with_name(resolved_ui_families().1)
}

/// Primary slanted rounded-parallelogram leaf CTA button (0px border, flat fill).
pub fn leaf_primary_btn<'a, M: Clone + 'a>(
    label: impl Into<String>,
    p: Palette,
    msg: M,
) -> Element<'a, M> {
    crate::widgets::leaf_parallelogram_button(
        text(label.into())
            .size(12.5)
            .font(bold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(p.brand_ink),
        rgba(p.brand),
        rgba(p.brand_deep),
    )
    .padding([8, 20])
    .on_press(msg)
    .into()
}

/// Clean subtle status dot for tasks and services.
pub fn status_color(status: &str, p: Palette) -> Color {
    match status {
        "running" | "in_progress" | "queued" => rgba(p.brand),
        "error" | "failed" => rgba(p.coral),
        "interrupted" | "awaiting_approval" | "warning" => rgba(p.ochre),
        _ => rgba(p.ink_4),
    }
}

/// Convert a normalized `[0.20, 0.80]` split ratio into a balanced `(left, right)` `FillPortion` pair.
pub fn split_portions(ratio: f32) -> (u16, u16) {
    let left = (ratio.clamp(0.20, 0.80) * 1000.0).round() as u16;
    let right = 1000u16.saturating_sub(left).max(1);
    (left.max(1), right)
}

/// Pure-Paper horizontal drag splitter shared across all multi-column views.
/// Drag to resize width; double-click to reset to default width/ratio.
pub fn panel_resizer<'a>(
    app: &'a AppRuntime,
    side: ResizeSide,
    p: Palette,
) -> Element<'a, Message> {
    let active = app.resizing_side == Some(side);
    let hovered = app.hovered_resizer == Some(side);
    let pill_color = if active {
        Color::from_rgba8(p.brand[0], p.brand[1], p.brand[2], 0.85)
    } else if hovered {
        Color::from_rgba8(p.brand[0], p.brand[1], p.brand[2], 0.48)
    } else if matches!(side, ResizeSide::Left | ResizeSide::Right)
        && app.active_dock == crate::state::ActiveDock::Home
    {
        Color::TRANSPARENT
    } else {
        Color::from_rgba8(p.ink_4[0], p.ink_4[1], p.ink_4[2], 0.30)
    };
    let handle_pill = container(space())
        .width(Length::Fixed(if active {
            3.5
        } else if hovered {
            3.0
        } else {
            2.0
        }))
        .height(Length::Fixed(if active {
            96.0
        } else if hovered {
            64.0
        } else {
            36.0
        }))
        .style(move |_| flat_surface(pill_color, 999.0.into()));
    mouse_area(
        container(handle_pill)
            .width(Length::Fixed(crate::workspace_columns::SPLITTER_WIDTH))
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .interaction(mouse::Interaction::ResizingHorizontally)
    .on_press(Message::StartResize(side))
    .on_double_click(Message::ResetPanelWidth(side))
    .on_enter(Message::HoverResizer(Some(side)))
    .on_exit(Message::HoverResizer(None))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_portions_clamps_extremes_and_sums_to_1000() {
        assert_eq!(split_portions(0.5), (500, 500));
        assert_eq!(split_portions(0.4), (400, 600));
        assert_eq!(split_portions(0.01), (200, 800));
        assert_eq!(split_portions(0.99), (800, 200));
        let (a, b) = split_portions(0.37);
        assert_eq!(a + b, 1000);
    }
}
