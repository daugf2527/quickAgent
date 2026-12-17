//! Shared WPS-style dual-tone colorful vector icons & clean one-action-per-row context menu primitives
//! shared across Word, Excel, and PPT Studios (`views/office/`).

use crate::state::Message;
use crate::theme::{Palette, flat_button, flat_surface, rgba};
use crate::views::{mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, space, svg, text};
use iced::{Alignment, Border, Color, Element, Length, Shadow, Vector};

/// Dual-tone / colorful icons crafted in the crisp WPS Office context-menu aesthetic
/// (dark slate `#334155` crisp 1.7px stroke + vivid blue/emerald/orange/coral/violet accents).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OfficeMenuIcon {
    Copy,
    Cut,
    Paste,
    PastePlain,
    Delete,
    BringFront,
    BringForward,
    SendBack,
    SendBackward,
    EditText,
    Duplicate,
    AlignCenterH,
    AlignCenterV,
    FormatPainter,
    Link,
    Comment,
    Search,
    ClearFormat,
    StyleBrush,
    FillBucket,
    BorderFrame,
    Heading,
    BulletList,
    NumberList,
    TableInsertRow,
    TableInsertCol,
    TableMerge,
    TableSplit,
    SortAsc,
    SortDesc,
    Freeze,
    FillDown,
    Currency,
    Percent,
    BoldStyle,
    SlideAdd,
    Notes,
    Grid,
    Properties,
    Image,
    AiPrism,
}

macro_rules! svg_icon {
    ($body:literal) => {
        concat!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke-linecap="round" stroke-linejoin="round">"##,
            $body,
            r##"</svg>"##
        )
        .as_bytes()
    };
}

fn icon_svg_bytes(kind: OfficeMenuIcon) -> &'static [u8] {
    use OfficeMenuIcon::*;
    match kind {
        Copy => svg_icon!(
            r##"<rect x="4" y="4" width="11" height="13" rx="2" stroke="#334155" stroke-width="1.7" fill="#FFFFFF"/>
            <rect x="9" y="7" width="11" height="13" rx="2" fill="#DBEAFE" stroke="#2563EB" stroke-width="1.7"/>
            <path d="M12.5 11.5h4M12.5 15h4" stroke="#2563EB" stroke-width="1.6"/>"##
        ),
        Cut => svg_icon!(
            r##"<circle cx="7" cy="17.5" r="2.7" stroke="#2563EB" stroke-width="1.7" fill="#DBEAFE"/>
            <circle cx="17" cy="17.5" r="2.7" stroke="#2563EB" stroke-width="1.7" fill="#DBEAFE"/>
            <path d="M8.8 15.3L16.5 5M15.2 15.3L7.5 5" stroke="#334155" stroke-width="1.7"/>"##
        ),
        Paste => svg_icon!(
            r##"<rect x="5" y="5" width="14" height="15" rx="2" stroke="#334155" stroke-width="1.7" fill="#FFFFFF"/>
            <rect x="9" y="3" width="6" height="4" rx="1.2" fill="#DBEAFE" stroke="#2563EB" stroke-width="1.6"/>
            <rect x="11" y="10" width="8" height="9" rx="1.5" fill="#DBEAFE" stroke="#2563EB" stroke-width="1.6"/>"##
        ),
        PastePlain => svg_icon!(
            r##"<rect x="5" y="5" width="14" height="15" rx="2" stroke="#334155" stroke-width="1.7" fill="#FFFFFF"/>
            <rect x="9" y="3" width="6" height="4" rx="1.2" fill="#CCFBF1" stroke="#0D9488" stroke-width="1.6"/>
            <path d="M9 11h6M12 11v6" stroke="#0D9488" stroke-width="1.8"/>"##
        ),
        Delete => svg_icon!(
            r##"<path d="M4.5 7h15M9.5 4h5" stroke="#334155" stroke-width="1.7"/>
            <path d="M6.5 7l1 12.2a1.8 1.8 0 0 0 1.8 1.6h5.4a1.8 1.8 0 0 0 1.8-1.6L17.5 7" fill="#FEE2E2" stroke="#DC2626" stroke-width="1.7"/>
            <path d="M10 11v6M14 11v6" stroke="#DC2626" stroke-width="1.6"/>"##
        ),
        BringFront => svg_icon!(
            r##"<rect x="4" y="4" width="9" height="9" rx="1.8" stroke="#334155" stroke-width="1.7" fill="#FFFFFF"/>
            <rect x="11" y="11" width="9" height="9" rx="1.8" stroke="#64748B" stroke-width="1.5" fill="#F1F5F9"/>
            <rect x="7" y="7" width="10" height="10" rx="2" fill="#DBEAFE" stroke="#2563EB" stroke-width="1.8"/>"##
        ),
        BringForward => svg_icon!(
            r##"<path d="M4 15l8 4 8-4M4 11l8 4 8-4" stroke="#334155" stroke-width="1.6"/>
            <path d="M12 9V3.5M9.5 6L12 3.5 14.5 6" stroke="#2563EB" stroke-width="1.9"/>"##
        ),
        SendBack => svg_icon!(
            r##"<rect x="11" y="11" width="9" height="9" rx="1.8" fill="#FEF3C7" stroke="#D97706" stroke-width="1.7"/>
            <rect x="4" y="4" width="10" height="10" rx="2" stroke="#334155" stroke-width="1.7" fill="#FFFFFF"/>"##
        ),
        SendBackward => svg_icon!(
            r##"<path d="M4 9l8 4 8-4M4 13l8 4 8-4" stroke="#334155" stroke-width="1.6"/>
            <path d="M12 15v5.5M9.5 18L12 20.5 14.5 18" stroke="#2563EB" stroke-width="1.9"/>"##
        ),
        EditText => svg_icon!(
            r##"<path d="M5 6h14M12 6v13M9 19h6" stroke="#334155" stroke-width="1.8"/>
            <path d="M16 14l3.5-3.5 2 2L18 16h-2v-2z" fill="#DBEAFE" stroke="#2563EB" stroke-width="1.5"/>"##
        ),
        Duplicate => svg_icon!(
            r##"<rect x="4" y="7" width="11" height="12" rx="2" stroke="#334155" stroke-width="1.7" fill="#FFFFFF"/>
            <rect x="9" y="4" width="11" height="12" rx="2" fill="#DCFCE7" stroke="#16A34A" stroke-width="1.7"/>
            <path d="M14.5 7.5v5M12 10h5" stroke="#16A34A" stroke-width="1.7"/>"##
        ),
        AlignCenterH => svg_icon!(
            r##"<path d="M12 3v18" stroke="#2563EB" stroke-width="1.7"/>
            <rect x="6" y="6" width="12" height="4.5" rx="1.2" fill="#DBEAFE" stroke="#334155" stroke-width="1.6"/>
            <rect x="8" y="13.5" width="8" height="4.5" rx="1.2" fill="#FFFFFF" stroke="#334155" stroke-width="1.6"/>"##
        ),
        AlignCenterV => svg_icon!(
            r##"<path d="M3 12h18" stroke="#2563EB" stroke-width="1.7"/>
            <rect x="6" y="6" width="4.5" height="12" rx="1.2" fill="#DBEAFE" stroke="#334155" stroke-width="1.6"/>
            <rect x="13.5" y="8" width="4.5" height="8" rx="1.2" fill="#FFFFFF" stroke="#334155" stroke-width="1.6"/>"##
        ),
        FormatPainter => svg_icon!(
            r##"<rect x="5" y="4" width="14" height="6" rx="1.5" fill="#FFEDD5" stroke="#EA580C" stroke-width="1.7"/>
            <path d="M12 10v3.5h-2.5v6.5h5v-6.5H12" stroke="#334155" stroke-width="1.7" fill="#FFFFFF"/>"##
        ),
        Link => svg_icon!(
            r##"<path d="M10 14a4 4 0 0 1 0-5.6l2.4-2.4a4 4 0 1 1 5.6 5.6l-1.4 1.4" stroke="#2563EB" stroke-width="1.8"/>
            <path d="M14 10a4 4 0 0 1 0 5.6l-2.4 2.4a4 4 0 1 1-5.6-5.6l1.4-1.4" stroke="#334155" stroke-width="1.8"/>"##
        ),
        Comment => svg_icon!(
            r##"<path d="M4 6.5A2.5 2.5 0 0 1 6.5 4h11A2.5 2.5 0 0 1 20 6.5v7A2.5 2.5 0 0 1 17.5 16H10l-4.5 4v-4H6.5A2.5 2.5 0 0 1 4 13.5v-7z" fill="#FEF3C7" stroke="#D97706" stroke-width="1.7"/>
            <path d="M8 9h8M8 12.2h5.5" stroke="#334155" stroke-width="1.6"/>"##
        ),
        Search => svg_icon!(
            r##"<circle cx="10.5" cy="10.5" r="6" fill="#EFF6FF" stroke="#2563EB" stroke-width="1.8"/>
            <path d="M15.2 15.2L20 20" stroke="#334155" stroke-width="2.0"/>"##
        ),
        ClearFormat => svg_icon!(
            r##"<path d="M6 19h13" stroke="#334155" stroke-width="1.7"/>
            <path d="M4.5 14.5l7.2-7.2a2 2 0 0 1 2.8 0l4.2 4.2a2 2 0 0 1 0 2.8L14 19H7.5l-3-3a1 1 0 0 1 0-1.5z" fill="#FFE4E6" stroke="#E11D48" stroke-width="1.7"/>"##
        ),
        StyleBrush => svg_icon!(
            r##"<path d="M19.5 4.5l-7.8 7.8" stroke="#EA580C" stroke-width="2.0"/>
            <path d="M11.7 12.3c-1.8-.3-3.7.7-4.5 2.4-.5 1.1-1.3 2-2.7 2.3 1.4 1.8 4.4 2.4 6.7 1 1.6-1 2.2-3 1.3-4.8z" fill="#FFEDD5" stroke="#EA580C" stroke-width="1.7"/>"##
        ),
        FillBucket => svg_icon!(
            r##"<path d="M5 13l7-7 6 6-7 7-6-6z" fill="#FFFFFF" stroke="#334155" stroke-width="1.7"/>
            <rect x="4" y="19" width="16" height="2.6" rx="1" fill="#DC2626"/>
            <path d="M19 14c0 1.4-1 2.5-1.8 2.5s-1.8-1.1-1.8-2.5c0-1.1 1.8-3 1.8-3s1.8 1.9 1.8 3z" fill="#DC2626"/>"##
        ),
        BorderFrame => svg_icon!(
            r##"<rect x="5" y="4" width="14" height="12" rx="1.8" fill="#FFFFFF" stroke="#334155" stroke-width="1.7"/>
            <rect x="8" y="7" width="8" height="6" rx="1" fill="#EFF6FF" stroke="#2563EB" stroke-width="1.4"/>
            <rect x="4" y="19" width="16" height="2.6" rx="1" fill="#2563EB"/>"##
        ),
        Heading => svg_icon!(
            r##"<path d="M5 5v14M13 5v14M5 12h8" stroke="#334155" stroke-width="2.0"/>
            <path d="M17.5 11l2-1.5V19" stroke="#0D9488" stroke-width="2.0"/>"##
        ),
        BulletList => svg_icon!(
            r##"<circle cx="5.5" cy="7" r="1.6" fill="#2563EB"/>
            <circle cx="5.5" cy="12" r="1.6" fill="#2563EB"/>
            <circle cx="5.5" cy="17" r="1.6" fill="#2563EB"/>
            <path d="M10 7h10M10 12h10M10 17h10" stroke="#334155" stroke-width="1.8"/>"##
        ),
        NumberList => svg_icon!(
            r##"<path d="M4.5 6.5L6 5.5v4M4.5 14h2.5l-2.5 3h2.8" stroke="#0D9488" stroke-width="1.7"/>
            <path d="M10.5 7h9.5M10.5 12h9.5M10.5 17h9.5" stroke="#334155" stroke-width="1.8"/>"##
        ),
        TableInsertRow => svg_icon!(
            r##"<rect x="4" y="5" width="16" height="14" rx="2" fill="#FFFFFF" stroke="#334155" stroke-width="1.6"/>
            <rect x="4.8" y="10" width="14.4" height="4" fill="#CCFBF1"/>
            <path d="M4 10h16M4 14h16M12 5v14" stroke="#0D9488" stroke-width="1.5"/>"##
        ),
        TableInsertCol => svg_icon!(
            r##"<rect x="4" y="5" width="16" height="14" rx="2" fill="#FFFFFF" stroke="#334155" stroke-width="1.6"/>
            <rect x="10" y="5.8" width="4" height="12.4" fill="#DBEAFE"/>
            <path d="M10 5v14M14 5v14M4 12h16" stroke="#2563EB" stroke-width="1.5"/>"##
        ),
        TableMerge => svg_icon!(
            r##"<rect x="4" y="5" width="16" height="14" rx="2" fill="#EFF6FF" stroke="#334155" stroke-width="1.6"/>
            <path d="M7.5 12h9M10 9.5L7.5 12 10 14.5M14 9.5L16.5 12 14 14.5" stroke="#2563EB" stroke-width="1.8"/>"##
        ),
        TableSplit => svg_icon!(
            r##"<rect x="4" y="5" width="16" height="14" rx="2" fill="#FFFFFF" stroke="#334155" stroke-width="1.6"/>
            <path d="M12 5v14" stroke="#EA580C" stroke-width="1.9"/>
            <path d="M9.5 12H6.5M14.5 12h3" stroke="#EA580C" stroke-width="1.6"/>"##
        ),
        SortAsc => svg_icon!(
            r##"<path d="M8 18V6M5.2 8.8L8 6l2.8 2.8" stroke="#0D9488" stroke-width="1.9"/>
            <path d="M14 8h5M14 12h4M14 16h3" stroke="#334155" stroke-width="1.8"/>"##
        ),
        SortDesc => svg_icon!(
            r##"<path d="M8 6v12M5.2 15.2L8 18l2.8-2.8" stroke="#2563EB" stroke-width="1.9"/>
            <path d="M14 8h5M14 12h4M14 16h3" stroke="#334155" stroke-width="1.8"/>"##
        ),
        Freeze => svg_icon!(
            r##"<rect x="4" y="5" width="16" height="14" rx="2" fill="#FFFFFF" stroke="#334155" stroke-width="1.6"/>
            <rect x="4.8" y="5.8" width="14.4" height="4.5" rx="1" fill="#BAE6FD"/>
            <path d="M4 10.5h16" stroke="#0284C7" stroke-width="1.8"/>"##
        ),
        FillDown => svg_icon!(
            r##"<rect x="5" y="4" width="14" height="5" rx="1.2" fill="#CCFBF1" stroke="#0D9488" stroke-width="1.6"/>
            <path d="M12 10v9M8.5 15.5L12 19l3.5-3.5" stroke="#0D9488" stroke-width="1.9"/>"##
        ),
        Currency => svg_icon!(
            r##"<circle cx="12" cy="12" r="8.5" fill="#FEF3C7" stroke="#D97706" stroke-width="1.7"/>
            <path d="M9 8l3 4 3-4M8.5 12.5h7M8.5 15h7M12 12v5.2" stroke="#B45309" stroke-width="1.7"/>"##
        ),
        Percent => svg_icon!(
            r##"<circle cx="7.5" cy="7.5" r="2.5" fill="#DBEAFE" stroke="#2563EB" stroke-width="1.7"/>
            <circle cx="16.5" cy="16.5" r="2.5" fill="#DBEAFE" stroke="#2563EB" stroke-width="1.7"/>
            <path d="M18 6L6 18" stroke="#334155" stroke-width="1.9"/>"##
        ),
        BoldStyle => svg_icon!(
            r##"<path d="M7 5h6a3.5 3.5 0 0 1 0 7H7V5zm0 7h7a3.5 3.5 0 0 1 0 7H7v-7z" fill="#EFF6FF" stroke="#1E293B" stroke-width="2.1"/>"##
        ),
        SlideAdd => svg_icon!(
            r##"<rect x="3.5" y="5" width="17" height="12" rx="2" fill="#FFFFFF" stroke="#334155" stroke-width="1.7"/>
            <path d="M12 8.2v5.6M9.2 11h5.6" stroke="#0D9488" stroke-width="2.0"/>
            <path d="M8 20h8" stroke="#334155" stroke-width="1.7"/>"##
        ),
        Notes => svg_icon!(
            r##"<rect x="4.5" y="4" width="15" height="16" rx="2" fill="#FEF9C3" stroke="#CA8A04" stroke-width="1.7"/>
            <path d="M8 9h8M8 12.5h8M8 16h5" stroke="#334155" stroke-width="1.6"/>"##
        ),
        Grid => svg_icon!(
            r##"<rect x="4" y="4" width="6.5" height="6.5" rx="1.4" fill="#DBEAFE" stroke="#2563EB" stroke-width="1.6"/>
            <rect x="13.5" y="4" width="6.5" height="6.5" rx="1.4" fill="#FFFFFF" stroke="#334155" stroke-width="1.6"/>
            <rect x="4" y="13.5" width="6.5" height="6.5" rx="1.4" fill="#FFFFFF" stroke="#334155" stroke-width="1.6"/>
            <rect x="13.5" y="13.5" width="6.5" height="6.5" rx="1.4" fill="#CCFBF1" stroke="#0D9488" stroke-width="1.6"/>"##
        ),
        Properties => svg_icon!(
            r##"<rect x="4.5" y="4.5" width="15" height="15" rx="2" stroke="#334155" stroke-width="1.6" stroke-dasharray="2.5 2"/>
            <path d="M8.5 12h7M12 8.5v7" stroke="#2563EB" stroke-width="1.9"/>"##
        ),
        Image => svg_icon!(
            r##"<rect x="4" y="5" width="16" height="14" rx="2" fill="#EFF6FF" stroke="#334155" stroke-width="1.7"/>
            <circle cx="9" cy="9.5" r="1.6" fill="#F59E0B"/>
            <path d="M5 17l4.5-4.5 3 3 2.5-2.5L19 17" stroke="#2563EB" stroke-width="1.7"/>"##
        ),
        AiPrism => svg_icon!(
            r##"<path d="M12 3l2.6 6.4L21 12l-6.4 2.6L12 21l-2.6-6.4L3 12l6.4-2.6L12 3z" fill="#A855F7" stroke="#6366F1" stroke-width="1.2"/>
            <path d="M12 5.2l1.8 4.4 4.4 1.8-4.4 1.8-1.8 4.4-1.8-4.4-4.4-1.8 4.4-1.8L12 5.2z" fill="#38BDF8"/>
            <circle cx="12" cy="11.4" r="1.8" fill="#FFFFFF"/>"##
        ),
    }
}

pub(crate) fn menu_icon<'a>(kind: OfficeMenuIcon, size: f32) -> Element<'a, Message> {
    svg(svg::Handle::from_memory(icon_svg_bytes(kind)))
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

/// Top pure-icon action button (WPS style: clean colorful icon, hover pill, no clutter text).
pub(crate) fn top_icon_btn<'a>(
    kind: OfficeMenuIcon,
    enabled: bool,
    p: Palette,
    msg: Message,
) -> Element<'a, Message> {
    button(
        container(menu_icon(kind, 18.0))
            .width(Length::Fixed(30.0))
            .height(Length::Fixed(28.0))
            .center_x(Length::Fixed(30.0))
            .center_y(Length::Fixed(28.0)),
    )
    .padding(2)
    .style(flat_button(
        Color::TRANSPARENT,
        p.bg_tint_hover,
        rgba(p.ink_1),
        7.0.into(),
    ))
    .on_press_maybe(enabled.then_some(msg))
    .into()
}

/// Clean one-feature-per-row menu item with colorful leading icon + label + optional shortcut/chevron.
pub(crate) fn menu_row<'a>(
    kind: OfficeMenuIcon,
    label: &'static str,
    shortcut: &'static str,
    danger: bool,
    p: Palette,
    msg: Message,
) -> Element<'a, Message> {
    let fg = if danger { rgba(p.coral) } else { rgba(p.ink_1) };
    let hover_bg = if danger { p.coral_soft } else { p.bg_tint_hover };

    let mut r = row![
        container(menu_icon(kind, 16.0))
            .width(Length::Fixed(22.0))
            .center_x(Length::Fixed(22.0)),
        text(label)
            .size(12.0)
            .font(ui_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
        space::horizontal(),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    if !shortcut.is_empty() {
        r = r.push(
            text(shortcut)
                .size(10.0)
                .font(mono_font())
                .color(rgba(p.ink_3))
                .wrapping(text::Wrapping::None),
        );
    }

    button(r)
        .width(Length::Fill)
        .padding([6, 10])
        .style(flat_button(Color::TRANSPARENT, hover_bg, fg, 7.0.into()))
        .on_press(msg)
        .into()
}

/// WPS signature split-row: main full-width action on left + hairline divider + secondary icon button on right
/// (e.g. `置于顶层 | [上移一层]`, `插入行 | [删除行]`).
pub(crate) fn menu_split_row<'a>(
    main_icon: OfficeMenuIcon,
    label: &'static str,
    main_msg: Message,
    sub_icon: OfficeMenuIcon,
    sub_msg: Message,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let left_btn = button(
        row![
            container(menu_icon(main_icon, 16.0))
                .width(Length::Fixed(22.0))
                .center_x(Length::Fixed(22.0)),
            text(label)
                .size(12.0)
                .font(ui_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding([6, 10])
    .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 7.0.into()))
    .on_press(main_msg);

    let right_btn = button(
        container(menu_icon(sub_icon, 15.0))
            .width(Length::Fixed(24.0))
            .height(Length::Fixed(22.0))
            .center_x(Length::Fixed(24.0))
            .center_y(Length::Fixed(22.0)),
    )
    .padding([3, 4])
    .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
    .on_press(sub_msg);

    row![
        left_btn,
        container(space().width(Length::Fixed(1.0)).height(Length::Fixed(16.0)))
            .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.22), 1.0.into())),
        right_btn,
    ]
    .spacing(2)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .into()
}

pub(crate) fn menu_divider<'a>(p: Palette) -> Element<'a, Message> {
    container(
        container(space().width(Length::Fill).height(Length::Fixed(1.0)))
            .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.16), 0.0.into())),
    )
    .padding([3, 8])
    .width(Length::Fill)
    .into()
}

/// Bottom detached WPS quick-action tile: colorful 18px icon stacked over crisp 10px label.
pub(crate) fn bottom_dock_tile<'a>(
    kind: OfficeMenuIcon,
    label: &'static str,
    accent: bool,
    p: Palette,
    msg: Message,
) -> Element<'a, Message> {
    let fg = if accent { rgba(p.brand_deep) } else { rgba(p.ink_2) };
    button(
        column![
            menu_icon(kind, 18.0),
            text(label)
                .size(10.0)
                .font(if accent { semibold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(fg),
        ]
        .spacing(3)
        .align_x(Alignment::Center),
    )
    .padding([5, 8])
    .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, rgba(p.ink_1), 8.0.into()))
    .on_press(msg)
    .into()
}

/// Thin vertical divider inside the bottom detached quick dock (e.g. before the AI tile).
pub(crate) fn dock_vsep<'a>(p: Palette) -> Element<'a, Message> {
    container(space().width(Length::Fixed(1.0)).height(Length::Fixed(28.0)))
        .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.20), 1.0.into()))
        .into()
}

/// Bottom detached WPS quick-action dock shell (pure white, subtle border & elevation).
pub(crate) fn bottom_dock_card<'a>(
    body: Element<'a, Message>,
    p: Palette,
) -> Element<'a, Message> {
    container(body)
        .padding([5, 8])
        .style(move |_| {
            flat_surface(p.bg_paper, 11.0.into())
                .border(Border {
                    color: rgba(p.ink_4).scale_alpha(0.24),
                    width: 1.0,
                    radius: 11.0.into(),
                })
                .shadow(Shadow {
                    color: Color::BLACK.scale_alpha(0.13),
                    offset: Vector::new(0.0, 6.0),
                    blur_radius: 18.0,
                })
        })
        .into()
}

/// Elevated pure-white WPS-style menu card container.
pub(crate) fn menu_card<'a>(
    body: Element<'a, Message>,
    width: f32,
    p: Palette,
) -> Element<'a, Message> {
    container(body)
        .padding([6, 6])
        .width(Length::Fixed(width))
        .style(move |_| {
            flat_surface(p.bg_paper, 12.0.into())
                .border(Border {
                    color: rgba(p.ink_4).scale_alpha(0.24),
                    width: 1.0,
                    radius: 12.0.into(),
                })
                .shadow(Shadow {
                    color: Color::BLACK.scale_alpha(0.14),
                    offset: Vector::new(0.0, 8.0),
                    blur_radius: 24.0,
                })
        })
        .into()
}
