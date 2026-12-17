//! Ant Design v5 inspired Typography System for QuickAgent Pure-Paper Desktop.
//!
//! Establishes strict visual hierarchy through:
//! 1. **Natural Type Scale**: H1 (24px) -> H2 (20px) -> H3 (16px) -> H4 (14px) -> H5 (13px),
//!    Body (14px / 1.57), UI (13px / 1.54), Label (12px / 1.5), Micro (11px / 1.45).
//! 2. **4-Level Neutral Ink Contrast**: `ink_1` (88% primary) -> `ink_2` (65% secondary) ->
//!    `ink_3` (45% tertiary/meta) -> `ink_4` (25% disabled/subtle).
//! 3. **Intentional Weight Ladder**: Semibold (600) for titles, strong emphasis, active items;
//!    Regular (400) for body, descriptions, and metadata.
//! 4. **Semantic Text Modifiers**: `Success`, `Warning`, `Danger`, `Code`, `Keyboard`, `Mark`.

#![allow(dead_code)]

use crate::theme::{Palette, flat_surface, rgba};
use crate::views::{mono_font, semibold_font, ui_font};
use iced::widget::{container, text};
use iced::{Color, Element, Padding};

/// Ant Design `Typography.Title` levels adapted for desktop workbench density.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleLevel {
    /// 24px / 1.33 · Semibold — Hero or major modal heading
    H1,
    /// 20px / 1.40 · Semibold — Page main heading / Markdown H1
    H2,
    /// 16px / 1.45 · Semibold — Workbench section heading / Markdown H2
    H3,
    /// 14px / 1.50 · Semibold — Card title / Drawer header / Markdown H3
    H4,
    /// 13px / 1.50 · Semibold — Sub-card or compact panel header
    H5,
}

impl TitleLevel {
    pub fn size(self) -> f32 {
        match self {
            TitleLevel::H1 => 24.0,
            TitleLevel::H2 => 20.0,
            TitleLevel::H3 => 16.0,
            TitleLevel::H4 => 14.0,
            TitleLevel::H5 => 13.0,
        }
    }

    pub fn line_height(self) -> f32 {
        match self {
            TitleLevel::H1 => 1.33,
            TitleLevel::H2 => 1.40,
            TitleLevel::H3 => 1.45,
            TitleLevel::H4 => 1.50,
            TitleLevel::H5 => 1.50,
        }
    }
}

/// Ant Design `Typography.Text` semantic color tones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextTone {
    /// `colorText` (~88%) — primary content
    Primary,
    /// `colorTextSecondary` (~65%) — descriptions, secondary labels
    Secondary,
    /// `colorTextTertiary` (~45%) — timestamps, metadata, hints
    Tertiary,
    /// `colorTextQuaternary` (~25%) — disabled / placeholder
    Disabled,
    /// Semantic success (emerald deep)
    Success,
    /// Semantic warning (high-contrast deep amber)
    Warning,
    /// Semantic danger (high-contrast crimson/coral)
    Danger,
}

impl TextTone {
    pub fn fg(self, p: Palette) -> Color {
        match self {
            TextTone::Primary => rgba(p.ink_1),
            TextTone::Secondary => rgba(p.ink_2),
            TextTone::Tertiary => rgba(p.ink_3),
            TextTone::Disabled => rgba(p.ink_4),
            TextTone::Success => rgba(p.brand_deep),
            TextTone::Warning => rgba(p.ochre),
            TextTone::Danger => rgba(p.coral),
        }
    }

    pub fn soft_bg(self, p: Palette) -> Color {
        match self {
            TextTone::Success => p.brand_soft,
            TextTone::Warning => p.ochre_soft,
            TextTone::Danger => p.coral_soft,
            TextTone::Secondary => p.bg_tint_solid,
            _ => p.bg_paper,
        }
    }
}

/// Ant Design `<Title level={1..5}>` — Semibold (600), `colorText`, compact heading line-height.
pub fn title<'a>(content: impl text::IntoFragment<'a>, level: TitleLevel, p: Palette) -> text::Text<'a> {
    text(content)
        .size(level.size())
        .line_height(level.line_height())
        .font(semibold_font())
        .shaping(text::Shaping::Advanced)
        .color(rgba(p.ink_1))
}

/// Primary reading paragraph text (`14px / 1.57`, Regular, `colorText`).
pub fn body<'a>(content: impl text::IntoFragment<'a>, p: Palette) -> text::Text<'a> {
    text(content)
        .size(14.0)
        .line_height(1.57)
        .font(ui_font())
        .shaping(text::Shaping::Advanced)
        .color(rgba(p.ink_1))
}

/// Emphasized body text (`14px / 1.57`, Semibold 600, `colorText`).
pub fn body_strong<'a>(content: impl text::IntoFragment<'a>, p: Palette) -> text::Text<'a> {
    text(content)
        .size(14.0)
        .line_height(1.57)
        .font(semibold_font())
        .shaping(text::Shaping::Advanced)
        .color(rgba(p.ink_1))
}

/// Compact workbench body / description (`13px / 1.54`, Regular, `colorTextSecondary`).
pub fn secondary<'a>(content: impl text::IntoFragment<'a>, p: Palette) -> text::Text<'a> {
    text(content)
        .size(13.0)
        .line_height(1.54)
        .font(ui_font())
        .shaping(text::Shaping::Advanced)
        .color(rgba(p.ink_2))
}

/// Supplementary metadata / helper text (`12px / 1.50`, Regular, `colorTextTertiary`).
pub fn caption<'a>(content: impl text::IntoFragment<'a>, p: Palette) -> text::Text<'a> {
    text(content)
        .size(12.0)
        .line_height(1.50)
        .font(ui_font())
        .shaping(text::Shaping::Advanced)
        .color(rgba(p.ink_3))
}

/// Sidebar / panel group eyebrow (`12px / 1.45`, Semibold 600, `colorTextTertiary`).
pub fn eyebrow<'a>(content: impl text::IntoFragment<'a>, p: Palette) -> text::Text<'a> {
    text(content)
        .size(12.0)
        .line_height(1.45)
        .font(semibold_font())
        .shaping(text::Shaping::Advanced)
        .color(rgba(p.ink_3))
}

/// Form field label (`12px / 1.50`, Semibold 600, `colorTextSecondary`).
pub fn field_label<'a>(content: impl text::IntoFragment<'a>, p: Palette) -> text::Text<'a> {
    text(content)
        .size(12.0)
        .line_height(1.50)
        .font(semibold_font())
        .shaping(text::Shaping::Advanced)
        .color(rgba(p.ink_2))
}

/// Semantic `<Text type="..." strong?>` builder.
pub fn semantic_text<'a>(
    content: impl text::IntoFragment<'a>,
    size: f32,
    tone: TextTone,
    strong: bool,
    p: Palette,
) -> text::Text<'a> {
    text(content)
        .size(size)
        .line_height(1.54)
        .font(if strong { semibold_font() } else { ui_font() })
        .shaping(text::Shaping::Advanced)
        .color(tone.fg(p))
}

/// Ant Design `<Text code>` inline monospace chip with subtle neutral surface.
pub fn inline_code<'a, M: 'a>(content: impl text::IntoFragment<'a>, p: Palette) -> Element<'a, M> {
    container(
        text(content)
            .size(12.0)
            .line_height(1.4)
            .font(mono_font())
            .shaping(text::Shaping::Advanced)
            .color(rgba(p.ink_1)),
    )
    .padding(Padding::from([2, 6]))
    .style(move |_| flat_surface(p.bg_code, 5.0.into()))
    .into()
}

/// Ant Design `<Text keyboard>` shortcut keycap badge.
pub fn kbd_chip<'a, M: 'a>(content: impl text::IntoFragment<'a>, p: Palette) -> Element<'a, M> {
    container(
        text(content)
            .size(11.0)
            .line_height(1.35)
            .font(mono_font())
            .color(rgba(p.ink_2)),
    )
    .padding(Padding::from([2, 6]))
    .style(move |_| flat_surface(p.bg_tint_solid, 5.0.into()))
    .into()
}

/// Ant Design `<Text mark>` highlight callout chip.
pub fn mark_chip<'a, M: 'a>(content: impl text::IntoFragment<'a>, p: Palette) -> Element<'a, M> {
    container(
        text(content)
            .size(12.0)
            .line_height(1.45)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(rgba(p.ochre)),
    )
    .padding(Padding::from([2, 7]))
    .style(move |_| flat_surface(p.ochre_soft, 5.0.into()))
    .into()
}

/// Semantic pill badge with AntD weight + soft surface contrast.
pub fn status_pill<'a, M: 'a>(
    content: impl text::IntoFragment<'a>,
    tone: TextTone,
    p: Palette,
) -> Element<'a, M> {
    let fg = tone.fg(p);
    let bg = tone.soft_bg(p);
    container(
        text(content)
            .size(11.5)
            .line_height(1.35)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding(Padding::from([3, 9]))
    .style(move |_| flat_surface(bg, 999.0.into()))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::PaperTone;

    #[test]
    fn antd_title_levels_monotonically_decrease_and_keep_compact_line_height() {
        let levels = [
            TitleLevel::H1,
            TitleLevel::H2,
            TitleLevel::H3,
            TitleLevel::H4,
            TitleLevel::H5,
        ];
        for win in levels.windows(2) {
            assert!(win[0].size() > win[1].size());
            assert!(win[0].line_height() >= 1.30 && win[0].line_height() <= 1.55);
        }
    }

    #[test]
    fn antd_neutral_ink_ladder_has_strict_luminance_separation_in_light_mode() {
        let p = PaperTone::PureWhite.palette();
        let lum = |c: [u8; 4]| (c[0] as u32 + c[1] as u32 + c[2] as u32) / 3;
        assert!(lum(p.ink_1) < lum(p.ink_2));
        assert!(lum(p.ink_2) < lum(p.ink_3));
        assert!(lum(p.ink_3) < lum(p.ink_4));
        // Warning amber on light paper must be dark enough for crisp text legibility.
        assert!(lum(p.ochre) < 130);
    }
}
