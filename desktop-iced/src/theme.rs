use iced::border::Radius;
use iced::widget::{button, container, scrollable, text_input};
use iced::{Background, Border, Color, Element, Shadow, Theme};

pub const DEFAULT_SIDEBAR_WIDTH: f32 = 248.0;
pub const DEFAULT_RIGHT_PANEL_WIDTH: f32 = 304.0;

/// Three pure-flat paper tones rooted in QuickAgent's emerald four-leaf mark (#1D9E75).
/// Zero gradients, zero drop shadows, zero inner borders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaperTone {
    /// Crisp pure white paper (#FFFFFF) — default flagship look.
    PureWhite,
    /// Warm cotton paper (#FAF8F3) — gentle editorial reading tone.
    WarmCotton,
    /// Flat deep pine-ink paper (#121716) — pure flat dark mode.
    FlatInk,
}

#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub struct Palette {
    pub bg_paper: Color,
    /// Semi-translucent tonal surface for Right Inspector so top-right foliage gently shows through.
    pub bg_tint_panel: Color,
    /// Solid flat tonal fill for Composer & icon stamps.
    pub bg_tint_solid: Color,
    pub bg_tint_hover: Color,
    pub bg_code: Color,
    pub bg_user: Color,
    pub ink_1: [u8; 4],
    pub ink_2: [u8; 4],
    pub ink_3: [u8; 4],
    pub ink_4: [u8; 4],
    pub brand: [u8; 4],
    pub brand_deep: [u8; 4],
    pub brand_soft: Color,
    pub brand_mist: Color,
    pub brand_ink: Color,
    pub coral: [u8; 4],
    pub coral_soft: Color,
    pub ochre: [u8; 4],
    pub ochre_soft: Color,
    pub default_gamma: f32,
}

impl PaperTone {
    pub fn palette(self) -> Palette {
        match self {
            PaperTone::PureWhite => Palette {
                bg_paper: Color::from_rgb8(0xFF, 0xFF, 0xFF),
                bg_tint_panel: Color::from_rgba8(0xF3, 0xF7, 0xF5, 0.78),
                bg_tint_solid: Color::from_rgb8(0xF3, 0xF7, 0xF5),
                bg_tint_hover: Color::from_rgb8(0xE8, 0xF0, 0xEC),
                bg_code: Color::from_rgb8(0xF5, 0xF7, 0xF6),
                bg_user: Color::from_rgb8(0xE7, 0xF5, 0xEE),
                ink_1: [0x14, 0x1B, 0x19, 0xFF], // AntD colorText (~88% neutral ink)
                ink_2: [0x4B, 0x57, 0x54, 0xFF], // AntD colorTextSecondary (~65%)
                ink_3: [0x7D, 0x89, 0x85, 0xFF], // AntD colorTextTertiary (~45%)
                ink_4: [0xB3, 0xBD, 0xBA, 0xFF], // AntD colorTextQuaternary (~25%)
                brand: [0x1D, 0x9E, 0x75, 0xFF],
                brand_deep: [0x0E, 0x6B, 0x4E, 0xFF],
                brand_soft: Color::from_rgb8(0xDF, 0xF3, 0xEB),
                brand_mist: Color::from_rgb8(0xED, 0xF8, 0xF3),
                brand_ink: Color::WHITE,
                coral: [0xCF, 0x3D, 0x2E, 0xFF], // AntD danger text contrast on white
                coral_soft: Color::from_rgb8(0xFD, 0xEC, 0xE8),
                ochre: [0xB8, 0x74, 0x00, 0xFF], // AntD deep amber warning text (high contrast on light paper)
                ochre_soft: Color::from_rgb8(0xFE, 0xF6, 0xE2),
                default_gamma: 0.86,
            },
            PaperTone::WarmCotton => Palette {
                bg_paper: Color::from_rgb8(0xFA, 0xF8, 0xF3),
                bg_tint_panel: Color::from_rgba8(0xF1, 0xEE, 0xE5, 0.78),
                bg_tint_solid: Color::from_rgb8(0xF1, 0xEE, 0xE5),
                bg_tint_hover: Color::from_rgb8(0xE7, 0xE2, 0xD7),
                bg_code: Color::from_rgb8(0xF1, 0xEE, 0xE6),
                bg_user: Color::from_rgb8(0xE4, 0xF1, 0xEA),
                ink_1: [0x1B, 0x1D, 0x1A, 0xFF], // AntD colorText (~88% warm ink)
                ink_2: [0x52, 0x56, 0x4E, 0xFF], // AntD colorTextSecondary (~65%)
                ink_3: [0x83, 0x87, 0x7E, 0xFF], // AntD colorTextTertiary (~45%)
                ink_4: [0xB8, 0xB9, 0xB0, 0xFF], // AntD colorTextQuaternary (~25%)
                brand: [0x1B, 0x93, 0x6D, 0xFF],
                brand_deep: [0x0E, 0x63, 0x48, 0xFF],
                brand_soft: Color::from_rgb8(0xDC, 0xEE, 0xE5),
                brand_mist: Color::from_rgb8(0xEA, 0xF4, 0xEE),
                brand_ink: Color::from_rgb8(0xFA, 0xF8, 0xF3),
                coral: [0xC9, 0x3D, 0x2E, 0xFF],
                coral_soft: Color::from_rgb8(0xF8, 0xE7, 0xE2),
                ochre: [0xB2, 0x6F, 0x00, 0xFF],
                ochre_soft: Color::from_rgb8(0xF6, 0xEE, 0xD6),
                default_gamma: 0.86,
            },
            PaperTone::FlatInk => Palette {
                bg_paper: Color::from_rgb8(0x12, 0x17, 0x16),
                bg_tint_panel: Color::from_rgba8(0x18, 0x20, 0x1E, 0.82),
                bg_tint_solid: Color::from_rgb8(0x19, 0x22, 0x20),
                bg_tint_hover: Color::from_rgb8(0x22, 0x2E, 0x2B),
                bg_code: Color::from_rgb8(0x17, 0x1E, 0x1C),
                bg_user: Color::from_rgb8(0x1B, 0x2F, 0x29),
                ink_1: [0xEE, 0xF3, 0xF1, 0xFF],
                ink_2: [0xA5, 0xB4, 0xAF, 0xFF],
                ink_3: [0x78, 0x8A, 0x84, 0xFF],
                ink_4: [0x5A, 0x6B, 0x66, 0xFF],
                brand: [0x29, 0xBE, 0x8F, 0xFF],
                brand_deep: [0x5A, 0xE0, 0xB5, 0xFF],
                brand_soft: Color::from_rgb8(0x1A, 0x37, 0x2E),
                brand_mist: Color::from_rgb8(0x16, 0x29, 0x23),
                brand_ink: Color::from_rgb8(0x0C, 0x14, 0x12),
                coral: [0xF0, 0x82, 0x65, 0xFF],
                coral_soft: Color::from_rgb8(0x31, 0x1F, 0x1B),
                ochre: [0xE8, 0xC2, 0x5E, 0xFF],
                ochre_soft: Color::from_rgb8(0x2E, 0x27, 0x16),
                default_gamma: 1.02,
            },
        }
    }

    pub fn is_dark(self) -> bool {
        matches!(self, PaperTone::FlatInk)
    }

    /// High-contrast subtle track color for circular progress gauges (`context_ring`, `plan_progress_ring`)
    /// so the full 360° ring track stays clearly legible on both paper and composer surfaces.
    pub fn ring_track(self) -> Color {
        match self {
            PaperTone::PureWhite => Color::from_rgb8(0xCE, 0xDF, 0xD7),
            PaperTone::WarmCotton => Color::from_rgb8(0xD4, 0xCE, 0xC0),
            PaperTone::FlatInk => Color::from_rgb8(0x2F, 0x41, 0x3C),
        }
    }

    pub fn iced_theme(self) -> Theme {
        if self.is_dark() {
            Theme::Dark
        } else {
            Theme::Light
        }
    }
}

pub fn rgba(c: [u8; 4]) -> Color {
    Color::from_rgba8(c[0], c[1], c[2], c[3] as f32 / 255.0)
}

// =========================================================================
// NON-RECTANGULAR BRAND-DERIVED FLAT RADII (ZERO BORDER / ZERO SHADOW)
// =========================================================================

/// Double-pointed leaf (`[22, 4, 22, 4]`): primary CTAs echoing BrandMark leaves.
pub fn leaf_dual_radius() -> Radius {
    Radius {
        top_left: 22.0,
        top_right: 4.0,
        bottom_right: 22.0,
        bottom_left: 4.0,
    }
}

/// Single-tip leaf stamp (`[18, 4, 18, 18]`): active Dock icons & inspector toggle.
pub fn leaf_stamp_radius() -> Radius {
    Radius {
        top_left: 18.0,
        top_right: 4.0,
        bottom_right: 18.0,
        bottom_left: 18.0,
    }
}

/// Asymmetric arch (`[26, 26, 4, 26]`): user message bubble & flat callouts.
pub fn arch_radius() -> Radius {
    Radius {
        top_left: 26.0,
        top_right: 26.0,
        bottom_right: 4.0,
        bottom_left: 26.0,
    }
}

/// Composer floating leaf-cut base (`[28, 6, 28, 28]`).
pub fn composer_radius() -> Radius {
    Radius {
        top_left: 28.0,
        top_right: 6.0,
        bottom_right: 28.0,
        bottom_left: 28.0,
    }
}

/// Cut capsule (`[99, 99, 99, 4]`): starter chips & secondary organic badges.
pub fn capsule_cut_radius() -> Radius {
    Radius {
        top_left: 22.0,
        top_right: 22.0,
        bottom_right: 22.0,
        bottom_left: 4.0,
    }
}

pub fn flat_surface(bg: Color, radius: Radius) -> container::Style {
    container::Style {
        background: Some(Background::Color(bg)),
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius,
        },
        shadow: Shadow::default(),
        ..container::Style::default()
    }
}

pub fn flat_button(
    bg: Color,
    hover_bg: Color,
    fg: Color,
    radius: Radius,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let fill = match status {
            button::Status::Hovered | button::Status::Pressed => hover_bg,
            _ => bg,
        };
        button::Style {
            background: Some(Background::Color(fill)),
            text_color: fg,
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius,
            },
            shadow: Shadow::default(),
            ..button::Style::default()
        }
    }
}

pub fn ghost_button(
    fg: Color,
    hover_fg: Color,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let text_color = match status {
            button::Status::Hovered | button::Status::Pressed => hover_fg,
            _ => fg,
        };
        button::Style {
            background: None,
            text_color,
            border: Border::default(),
            shadow: Shadow::default(),
            ..button::Style::default()
        }
    }
}

pub fn borderless_input(p: Palette) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_theme, _status| text_input::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: 0.0.into(),
        },
        icon: rgba(p.ink_3),
        placeholder: rgba(p.ink_3),
        value: rgba(p.ink_1),
        selection: p.brand_soft,
    }
}

/// Minimalist Pure-Paper scrollbar: invisible at rest, reveals a slim rounded pill
/// when the pointer enters/touches the scroll region, and deepens on thumb hover/drag.
pub fn paper_scrollbar_style(
    p: Palette,
) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style {
    move |_theme, status| {
        let make_rail = |hovered_area: bool, hovered_bar: bool, dragged: bool, disabled: bool| {
            let color = if disabled {
                Color::TRANSPARENT
            } else if dragged {
                Color::from_rgba8(p.brand[0], p.brand[1], p.brand[2], 0.72)
            } else if hovered_bar {
                Color::from_rgba8(p.brand[0], p.brand[1], p.brand[2], 0.50)
            } else if hovered_area {
                Color::from_rgba8(p.ink_3[0], p.ink_3[1], p.ink_3[2], 0.34)
            } else {
                Color::TRANSPARENT
            };
            scrollable::Rail {
                background: None,
                border: Border::default(),
                scroller: scrollable::Scroller {
                    background: Background::Color(color),
                    border: Border {
                        color: Color::TRANSPARENT,
                        width: 0.0,
                        radius: 999.0.into(),
                    },
                },
            }
        };

        let (v_rail, h_rail) = match status {
            scrollable::Status::Active {
                is_horizontal_scrollbar_disabled,
                is_vertical_scrollbar_disabled,
            } => (
                make_rail(false, false, false, is_vertical_scrollbar_disabled),
                make_rail(false, false, false, is_horizontal_scrollbar_disabled),
            ),
            scrollable::Status::Hovered {
                is_horizontal_scrollbar_hovered,
                is_vertical_scrollbar_hovered,
                is_horizontal_scrollbar_disabled,
                is_vertical_scrollbar_disabled,
            } => (
                make_rail(
                    true,
                    is_vertical_scrollbar_hovered,
                    false,
                    is_vertical_scrollbar_disabled,
                ),
                make_rail(
                    true,
                    is_horizontal_scrollbar_hovered,
                    false,
                    is_horizontal_scrollbar_disabled,
                ),
            ),
            scrollable::Status::Dragged {
                is_horizontal_scrollbar_dragged,
                is_vertical_scrollbar_dragged,
                is_horizontal_scrollbar_disabled,
                is_vertical_scrollbar_disabled,
            } => (
                make_rail(
                    true,
                    true,
                    is_vertical_scrollbar_dragged,
                    is_vertical_scrollbar_disabled,
                ),
                make_rail(
                    true,
                    true,
                    is_horizontal_scrollbar_dragged,
                    is_horizontal_scrollbar_disabled,
                ),
            ),
        };

        scrollable::Style {
            container: container::Style::default(),
            vertical_rail: v_rail,
            horizontal_rail: h_rail,
            gap: None,
            auto_scroll: scrollable::AutoScroll {
                background: Background::Color(p.bg_tint_solid),
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: 999.0.into(),
                },
                shadow: Shadow::default(),
                icon: rgba(p.ink_2),
            },
        }
    }
}

/// Vertical scrollable with hover-reveal slim rounded pill thumb.
pub fn paper_scroll<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    p: Palette,
) -> scrollable::Scrollable<'a, M> {
    scrollable(content)
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new()
                .width(6)
                .scroller_width(5)
                .margin(2),
        ))
        .style(paper_scrollbar_style(p))
}

/// Horizontal scrollable with hover-reveal slim rounded pill thumb.
pub fn paper_scroll_x<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    p: Palette,
) -> scrollable::Scrollable<'a, M> {
    scrollable(content)
        .direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::new()
                .width(5)
                .scroller_width(4)
                .margin(2),
        ))
        .style(paper_scrollbar_style(p))
}
