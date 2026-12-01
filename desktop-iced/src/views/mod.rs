pub mod chat;
pub mod extra_views;
pub mod right_panel;
pub mod sidebar;
pub mod typography;
pub mod workbenches;

use crate::theme::{Palette, flat_button, leaf_dual_radius, rgba};
use iced::widget::{button, text};
use iced::{Color, Element, Font};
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

/// Primary non-rectangular double-pointed leaf button (0px border, flat fill).
pub fn leaf_primary_btn<'a, M: Clone + 'a>(
    label: impl Into<String>,
    p: Palette,
    msg: M,
) -> Element<'a, M> {
    button(
        text(label.into())
            .size(12.5)
            .font(bold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(p.brand_ink),
    )
    .padding([8, 18])
    .style(flat_button(
        rgba(p.brand),
        rgba(p.brand_deep),
        p.brand_ink,
        leaf_dual_radius(),
    ))
    .on_press(msg)
    .into()
}

/// Clean subtle status dot for tasks and services.
pub fn status_color(status: &str, p: Palette) -> Color {
    match status {
        "running" | "in_progress" | "queued" => rgba(p.brand),
        "error" | "failed" | "interrupted" => rgba(p.coral),
        "awaiting_approval" | "warning" => rgba(p.ochre),
        _ => rgba(p.ink_4),
    }
}
