pub mod chat;
pub mod extra_views;
pub mod right_panel;
pub mod sidebar;
pub mod workbenches;

use crate::theme::{Palette, flat_button, leaf_dual_radius, rgba};
use iced::widget::{button, text};
use iced::{Color, Element, Font};

pub fn ui_font() -> Font {
    #[cfg(target_os = "macos")]
    {
        Font::with_name("PingFang SC")
    }
    #[cfg(target_os = "windows")]
    {
        Font::with_name("Microsoft YaHei UI")
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        Font::with_name("Noto Sans CJK SC")
    }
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
    #[cfg(target_os = "macos")]
    {
        Font::with_name("SF Mono")
    }
    #[cfg(target_os = "windows")]
    {
        Font::with_name("Consolas")
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        Font::with_name("IBM Plex Mono")
    }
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
