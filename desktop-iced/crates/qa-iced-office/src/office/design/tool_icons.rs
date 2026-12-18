//! Crisp vector icons for the Krita × Illustrator Design Studio toolbar,
//! layer docker, and alignment controls.

use crate::icons::tinted_svg_icon;
use crate::state::DesignTool;
use iced::{Color, Element};

pub fn design_tool_icon<'a, M: 'a>(tool: DesignTool, size: f32, color: Color) -> Element<'a, M> {
    match tool {
        // Solid Illustrator Selection Arrow (V)
        DesignTool::Select => tinted_svg_icon(
            "dt_select",
            r#"<path d="M5 3.5L18.5 12.2L12.1 13.7L9.3 19.8Z" fill="currentColor" stroke="currentColor" stroke-width="1.5"/>"#,
            size,
            color,
        ),
        // Hollow Direct-Selection Anchor Arrow (A)
        DesignTool::DirectSelect => tinted_svg_icon(
            "dt_direct",
            r#"<path d="M5 3.5L18.5 12.2L12.1 13.7L9.3 19.8Z" fill="none"/><circle cx="17.5" cy="18" r="2.2" fill="currentColor" stroke="none"/>"#,
            size,
            color,
        ),
        // Classic Photoshop Crop Frame (C)
        DesignTool::Crop => tinted_svg_icon(
            "dt_crop",
            r#"<path d="M7 3V17H21"/><path d="M3 7H17V21"/>"#,
            size,
            color,
        ),
        // Magic Wand Selection (K)
        DesignTool::MagicWand => tinted_svg_icon(
            "dt_wand",
            r#"<path d="M4.5 19.5L15.2 8.8"/><path d="M13.2 6.8L17.2 10.8"/><path d="M15.5 3.5V6.2M15.5 11.2V13.2M10.8 8.5H8.5M18.2 8.5H20.8M18.6 5.4L19.8 4.2"/>"#,
            size,
            color,
        ),
        // Classic Fountain Pen Nib (P)
        DesignTool::Pen => tinted_svg_icon(
            "dt_pen",
            r#"<path d="M12 3L19 10L16 18.5L12 21L8 18.5L5 10Z"/><path d="M12 3V12.5"/><circle cx="12" cy="13.5" r="1.6" fill="currentColor" stroke="none"/><path d="M8 20.5H16"/>"#,
            size,
            color,
        ),
        // Smooth Freehand Pencil (N)
        DesignTool::Pencil => tinted_svg_icon(
            "dt_pencil",
            r#"<path d="M15.8 4.2L19.8 8.2L8.6 19.4L4 20L4.6 15.4Z"/><path d="M13.5 6.5L17.5 10.5"/>"#,
            size,
            color,
        ),
        // Rounded Rectangle (R)
        DesignTool::Rect => tinted_svg_icon(
            "dt_rect",
            r#"<rect x="4" y="5" width="16" height="14" rx="3.2"/>"#,
            size,
            color,
        ),
        // Ellipse / Circle (O)
        DesignTool::Ellipse => tinted_svg_icon(
            "dt_ellipse",
            r#"<ellipse cx="12" cy="12" rx="8.2" ry="6.8"/>"#,
            size,
            color,
        ),
        // Vector Line with endpoints (L)
        DesignTool::Line => tinted_svg_icon(
            "dt_line",
            r#"<line x1="5" y1="19" x2="19" y2="5"/><circle cx="5" cy="19" r="1.8" fill="currentColor" stroke="none"/><circle cx="19" cy="5" r="1.8" fill="currentColor" stroke="none"/>"#,
            size,
            color,
        ),
        // Typography Serif T (T)
        DesignTool::Text => tinted_svg_icon(
            "dt_text",
            r#"<path d="M5 6.5V5H19V6.5"/><path d="M12 5V19"/><path d="M9 19H15"/>"#,
            size,
            color,
        ),
        // Krita Artist Paint Brush (B)
        DesignTool::Brush => tinted_svg_icon(
            "dt_brush",
            r#"<path d="M18.6 3.6C19.6 4.6 19.6 6.2 18.6 7.2L11.4 14.4L9.6 12.6L16.8 5.4C17.4 4.8 18 4.2 18.6 3.6Z"/><path d="M9.6 12.6C7.1 13.1 6.2 15.1 5.6 17.2C5.2 18.6 4.4 19.6 3.5 20.1C6.2 20.6 9.5 19.9 11.1 17.9C11.9 16.9 12 15.5 11.4 14.4Z" fill="currentColor" stroke="currentColor" stroke-width="1.3"/>"#,
            size,
            color,
        ),
        // Freehand Lasso Region Fill (W)
        DesignTool::LassoFill => tinted_svg_icon(
            "dt_lasso",
            r#"<path d="M5.5 11.5C4.5 7.5 8 4.5 13 4.8C17.8 5.1 20 8.2 18.8 11.8C17.6 15.2 13.4 16.4 9.5 15.4C7.2 14.8 6 13.4 5.5 11.5Z" stroke-dasharray="3.2 2.2"/><circle cx="11.2" cy="15.8" r="1.9"/><path d="M11.2 17.7C11.2 19.6 13.2 20.6 15.2 19.8"/>"#,
            size,
            color,
        ),
        // Angled Eraser (E)
        DesignTool::Eraser => tinted_svg_icon(
            "dt_eraser",
            r#"<path d="M14.2 4.5L20 10.3L11.4 18.9H6.8L3.8 15.9L14.2 4.5Z"/><path d="M9.5 9.6L15.3 15.4"/><path d="M11.4 18.9H20"/>"#,
            size,
            color,
        ),
        // Hand Pan Tool (H)
        DesignTool::Hand => tinted_svg_icon(
            "dt_hand",
            r#"<path d="M9 11.5V6.2A1.2 1.2 0 0 1 11.4 6.2V10.5M11.4 10.5V5.2A1.2 1.2 0 0 1 13.8 5.2V10.5M13.8 10.5V6.6A1.2 1.2 0 0 1 16.2 6.6V11.8M16.2 11.8V9A1.2 1.2 0 0 1 18.6 9V14.5C18.6 18 16.2 20 12.8 20H11.5C8.8 20 7.1 18.6 5.9 16.2L4.5 13.4A1.2 1.2 0 0 1 6.6 12.1L9 14.2"/>"#,
            size,
            color,
        ),
    }
}

#[derive(Debug, Clone, Copy)]
pub enum StudioChromeIcon {
    Eye,
    EyeOff,
    Lock,
    Unlock,
    Undo,
    Redo,
    ArrowUp,
    ArrowDown,
    Duplicate,
    Trash,
    Swap,
    Grid,
    Ruler,
    Magnet,
    AlignLeft,
    AlignCenterH,
    AlignRight,
    AlignTop,
    AlignCenterV,
    AlignBottom,
    BrushSmall,
    Check,
    ClippingMask,
    Plus,
    Minus,
    Play,
    PanelLeft,
    PanelRight,
    Mirror,
    RefImage,
    Coach,
    Save,
    Download,
}

pub fn chrome_icon<'a, M: 'a>(icon: StudioChromeIcon, size: f32, color: Color) -> Element<'a, M> {
    match icon {
        StudioChromeIcon::Eye => tinted_svg_icon(
            "sc_eye",
            r#"<path d="M2.5 12S6 6.5 12 6.5S21.5 12 21.5 12S18 17.5 12 17.5S2.5 12 2.5 12Z"/><circle cx="12" cy="12" r="2.6"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::EyeOff => tinted_svg_icon(
            "sc_eye_off",
            r#"<path d="M3 3L21 21"/><path d="M10.5 6.7A9.5 9.5 0 0 1 21.5 12A13 13 0 0 1 17.2 16.1"/><path d="M6.6 7.8A13 13 0 0 0 2.5 12S6 17.5 12 17.5A9 9 0 0 0 15.2 16.9"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::Lock => tinted_svg_icon(
            "sc_lock",
            r#"<rect x="5.5" y="10.5" width="13" height="9.5" rx="2"/><path d="M8.5 10.5V7.5A3.5 3.5 0 0 1 15.5 7.5V10.5"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::Unlock => tinted_svg_icon(
            "sc_unlock",
            r#"<rect x="5.5" y="10.5" width="13" height="9.5" rx="2"/><path d="M8.5 10.5V7.5A3.5 3.5 0 0 1 15 5.8"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::Undo => tinted_svg_icon(
            "sc_undo",
            r#"<path d="M9 7L4 12L9 17"/><path d="M4.5 12H15A5 5 0 0 1 15 21H12"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::Redo => tinted_svg_icon(
            "sc_redo",
            r#"<path d="M15 7L20 12L15 17"/><path d="M19.5 12H9A5 5 0 0 0 9 21H12"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::ArrowUp => tinted_svg_icon(
            "sc_up",
            r#"<path d="M12 19V5"/><path d="M6.5 10.5L12 5L17.5 10.5"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::ArrowDown => tinted_svg_icon(
            "sc_down",
            r#"<path d="M12 5V19"/><path d="M6.5 13.5L12 19L17.5 13.5"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::Duplicate => tinted_svg_icon(
            "sc_dup",
            r#"<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15H4A2 2 0 0 1 2 13V4A2 2 0 0 1 4 2H13A2 2 0 0 1 15 4V5"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::Trash => tinted_svg_icon(
            "sc_trash",
            r#"<path d="M4 6.5H20"/><path d="M9.5 6.5V4.5H14.5V6.5"/><path d="M6.5 6.5L7.5 19.5H16.5L17.5 6.5"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::Swap => tinted_svg_icon(
            "sc_swap",
            r#"<path d="M7 7H17L14 4"/><path d="M17 17H7L10 20"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::Grid => tinted_svg_icon(
            "sc_grid",
            r#"<rect x="4" y="4" width="16" height="16" rx="1.5"/><path d="M9.3 4V20M14.7 4V20M4 9.3H20M4 14.7H20"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::Ruler => tinted_svg_icon(
            "sc_ruler",
            r#"<path d="M4 4H20V9H9V20H4Z"/><path d="M9 4V7M13 4V6.5M17 4V7M4 13H6.5M4 17H7"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::Magnet => tinted_svg_icon(
            "sc_magnet",
            r#"<path d="M6 5V12A6 6 0 0 0 18 12V5"/><path d="M6 8.5H9.5M14.5 8.5H18"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::AlignLeft => tinted_svg_icon(
            "sc_al_l",
            r#"<line x1="4" y1="4" x2="4" y2="20"/><rect x="7.5" y="6.5" width="12" height="4" rx="1"/><rect x="7.5" y="13.5" width="8" height="4" rx="1"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::AlignCenterH => tinted_svg_icon(
            "sc_al_ch",
            r#"<line x1="12" y1="3.5" x2="12" y2="20.5"/><rect x="5" y="6.5" width="14" height="4" rx="1"/><rect x="7.5" y="13.5" width="9" height="4" rx="1"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::AlignRight => tinted_svg_icon(
            "sc_al_r",
            r#"<line x1="20" y1="4" x2="20" y2="20"/><rect x="4.5" y="6.5" width="12" height="4" rx="1"/><rect x="8.5" y="13.5" width="8" height="4" rx="1"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::AlignTop => tinted_svg_icon(
            "sc_al_t",
            r#"<line x1="4" y1="4" x2="20" y2="4"/><rect x="6.5" y="7.5" width="4" height="12" rx="1"/><rect x="13.5" y="7.5" width="4" height="8" rx="1"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::AlignCenterV => tinted_svg_icon(
            "sc_al_cv",
            r#"<line x1="3.5" y1="12" x2="20.5" y2="12"/><rect x="6.5" y="5" width="4" height="14" rx="1"/><rect x="13.5" y="7.5" width="4" height="9" rx="1"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::AlignBottom => tinted_svg_icon(
            "sc_al_b",
            r#"<line x1="4" y1="20" x2="20" y2="20"/><rect x="6.5" y="4.5" width="4" height="12" rx="1"/><rect x="13.5" y="8.5" width="4" height="8" rx="1"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::BrushSmall => tinted_svg_icon(
            "sc_brush_sm",
            r#"<path d="M18.6 3.6C19.6 4.6 19.6 6.2 18.6 7.2L11.4 14.4L9.6 12.6L16.8 5.4Z"/><path d="M9.6 12.6C7.1 13.1 6.2 15.1 5.6 17.2C5.2 18.6 4.4 19.6 3.5 20.1C6.2 20.6 9.5 19.9 11.1 17.9C11.9 16.9 12 15.5 11.4 14.4Z" fill="currentColor" stroke="currentColor" stroke-width="1.3"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::Check => tinted_svg_icon(
            "sc_check",
            r#"<path d="M5.5 12.5L10 17L18.5 7.5" stroke-width="2.4"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::ClippingMask => tinted_svg_icon(
            "sc_clip_mask",
            r#"<path d="M7 5V13.5A2.5 2.5 0 0 0 9.5 16H17.5"/><path d="M14 12.5L17.5 16L14 19.5"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::Plus => tinted_svg_icon(
            "sc_plus",
            r#"<path d="M12 5.5V18.5M5.5 12H18.5" stroke-width="2.0"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::Minus => tinted_svg_icon(
            "sc_minus",
            r#"<path d="M5.5 12H18.5" stroke-width="2.0"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::Play => tinted_svg_icon(
            "sc_play",
            r#"<path d="M8.5 6.2L18 12L8.5 17.8Z" fill="currentColor" stroke="currentColor" stroke-width="1.3"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::PanelLeft => tinted_svg_icon(
            "sc_panel_l",
            r#"<rect x="3.5" y="4.5" width="17" height="15" rx="2.5"/><path d="M9.5 4.5V19.5"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::PanelRight => tinted_svg_icon(
            "sc_panel_r",
            r#"<rect x="3.5" y="4.5" width="17" height="15" rx="2.5"/><path d="M14.5 4.5V19.5"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::Mirror => tinted_svg_icon(
            "sc_mirror",
            r#"<path d="M12 4V20" stroke-dasharray="2.4 2.2"/><path d="M9 7.5L4.5 16.5H9Z"/><path d="M15 7.5L19.5 16.5H15Z"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::RefImage => tinted_svg_icon(
            "sc_ref_img",
            r#"<rect x="3.5" y="4.5" width="17" height="15" rx="2.5"/><circle cx="9" cy="9.5" r="1.5" fill="currentColor" stroke="none"/><path d="M4.5 17.5L9.5 12.5L13 15.8L15.8 13.2L19.5 17.5"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::Coach => tinted_svg_icon(
            "sc_coach",
            r#"<path d="M3 9.5L12 5L21 9.5L12 14Z"/><path d="M6.5 11.5V16.2C6.5 17.6 9 19 12 19C15 19 17.5 17.6 17.5 16.2V11.5"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::Save => tinted_svg_icon(
            "sc_save",
            r#"<path d="M5 4.5H16.5L19.5 7.5V18.5A1.5 1.5 0 0 1 18 20H6A1.5 1.5 0 0 1 4.5 18.5V6A1.5 1.5 0 0 1 6 4.5Z"/><path d="M8.5 4.5V9.5H15V4.5"/><rect x="8.5" y="13.5" width="7" height="6.5" rx="0.8"/>"#,
            size,
            color,
        ),
        StudioChromeIcon::Download => tinted_svg_icon(
            "sc_download",
            r#"<path d="M12 4.5V14.5"/><path d="M8 10.8L12 14.8L16 10.8"/><path d="M4.5 16.5V18.2A1.8 1.8 0 0 0 6.3 20H17.7A1.8 1.8 0 0 0 19.5 18.2V16.5"/>"#,
            size,
            color,
        ),
    }
}
