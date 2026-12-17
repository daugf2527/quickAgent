//! Core UI foundation crate for `quickagent-iced`:
//! theme tokens, SVG/PNG/ICO icon assets, macOS-2x cosmic-text font engine,
//! LaTeX math layout, ANSI terminal parser, workspace column math, and UI font helpers.

pub mod ansi;
pub mod font_engine;
pub mod icons;
pub mod math_format;
pub mod theme;
pub mod workspace_columns;

use iced::Font;
use std::sync::OnceLock;

fn resolved_ui_families() -> &'static (&'static str, &'static str) {
    static FAMILIES: OnceLock<(&'static str, &'static str)> = OnceLock::new();
    FAMILIES.get_or_init(font_engine::resolve_ui_family_names_static)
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
