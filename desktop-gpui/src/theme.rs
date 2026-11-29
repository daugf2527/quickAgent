//! Exact 1:1 visual tokens & layout dimensions mirrored from `frontend/src/codex-theme.css`.

use gpui::{Hsla, rgb, rgba};

pub const DOCK_WIDTH: f32 = 48.0;
pub const HEADER_HEIGHT: f32 = 48.0;
pub const WORKBENCH_TOPBAR_HEIGHT: f32 = 40.0;
pub const DEFAULT_SIDEBAR_WIDTH: f32 = 276.0;
pub const DEFAULT_RIGHT_PANEL_WIDTH: f32 = 380.0;
pub const CONVERSATION_MAX_WIDTH: f32 = 760.0;

#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub struct QuickPalette {
    pub dark: bool,

    // 3-tier surface hierarchy: Dock -> Sidebar -> Canvas
    pub bg_main: Hsla,
    pub dock_bg: Hsla,
    pub sidebar_bg: Hsla,
    pub panel_bg: Hsla,
    pub card_bg: Hsla,

    // Text
    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,

    // Borders & fills
    pub border_subtle: Hsla,
    pub card_border: Hsla,
    pub accent_border: Hsla,
    pub hover_bg: Hsla,
    pub active_pill: Hsla,
    pub active_hover: Hsla,

    // Brand Emerald
    pub brand: Hsla,
    pub brand_hover: Hsla,
    pub brand_mark: Hsla,
    pub sprout_strong: Hsla,
    pub sprout_soft: Hsla,

    // Chat bubbles & links
    pub user_bubble: Hsla,
    pub file_link: Hsla,
    pub pill_track_bg: Hsla,
    pub pill_active_bg: Hsla,
    pub count_badge_bg: Hsla,

    // Semantic badges
    pub amber: Hsla,
    pub amber_bg: Hsla,
    pub amber_border: Hsla,
    pub danger: Hsla,
    pub danger_bg: Hsla,
    pub diff_add: Hsla,
    pub diff_add_bg: Hsla,
    pub diff_del: Hsla,
    pub diff_del_bg: Hsla,

    // Floating observer pill & card
    pub obs_pill_bg: Hsla,
    pub obs_pill_on_bg: Hsla,
    pub obs_pill_on_border: Hsla,
    pub obs_pill_on_text: Hsla,
}

impl QuickPalette {
    /// Exact `:root` Light theme tokens from `frontend/src/codex-theme.css`.
    pub fn light() -> Self {
        Self {
            dark: false,
            bg_main: rgb(0xffffff).into(),
            dock_bg: rgb(0xf3f4f6).into(),
            sidebar_bg: rgb(0xf7f8fa).into(),
            panel_bg: rgb(0xf8f9fb).into(),
            card_bg: rgb(0xffffff).into(),
            text_primary: rgb(0x111827).into(),
            text_secondary: rgb(0x374151).into(),
            text_muted: rgb(0x6b7280).into(),
            border_subtle: rgb(0xe2e5ea).into(),
            card_border: rgb(0xd0d5dd).into(),
            accent_border: rgba(0x1d9e7557).into(), // rgba(29, 158, 117, 0.34)
            hover_bg: rgb(0xeceff3).into(),
            active_pill: rgb(0xe3f4ec).into(),
            active_hover: rgb(0xd5ede2).into(),
            brand: rgb(0x1d9e75).into(),
            brand_hover: rgb(0x0f6e56).into(),
            brand_mark: rgb(0x1d9e75).into(),
            sprout_strong: rgb(0x0f6e56).into(),
            sprout_soft: rgb(0xe3f4ec).into(),
            user_bubble: rgb(0xf5f6f7).into(),
            file_link: rgb(0x1f6feb).into(),
            pill_track_bg: rgb(0xf3f4f6).into(),
            pill_active_bg: rgb(0xffffff).into(),
            count_badge_bg: rgb(0xeceff3).into(),
            amber: rgb(0xd97706).into(),
            amber_bg: rgb(0xfef3c7).into(),
            amber_border: rgb(0xfde68a).into(),
            danger: rgb(0xdc2626).into(),
            danger_bg: rgb(0xfee2e2).into(),
            diff_add: rgb(0x16a34a).into(),
            diff_add_bg: rgb(0xdcfce7).into(),
            diff_del: rgb(0xdc2626).into(),
            diff_del_bg: rgb(0xfee2e2).into(),
            obs_pill_bg: rgba(0xfffffff0).into(),
            obs_pill_on_bg: rgba(0xecfdf5f5).into(),
            obs_pill_on_border: rgba(0x10b98173).into(),
            obs_pill_on_text: rgb(0x065f46).into(),
        }
    }

    /// Exact `body[data-ds-dark-theme]` Dark theme tokens from `frontend/src/codex-theme.css`.
    pub fn dark() -> Self {
        Self {
            dark: true,
            bg_main: rgb(0x18191d).into(),
            dock_bg: rgb(0x111214).into(),
            sidebar_bg: rgb(0x15171a).into(),
            panel_bg: rgb(0x141619).into(),
            card_bg: rgb(0x1e2025).into(),
            text_primary: rgb(0xf4f4f5).into(),
            text_secondary: rgb(0xe4e4e7).into(),
            text_muted: rgb(0x9ca3af).into(),
            border_subtle: rgb(0x2b2e35).into(),
            card_border: rgb(0x363a44).into(),
            accent_border: rgba(0x34d3996b).into(), // rgba(52, 211, 153, 0.42)
            hover_bg: rgb(0x22252b).into(),
            active_pill: rgb(0x163329).into(),
            active_hover: rgb(0x1d4034).into(),
            brand: rgb(0x1d9e75).into(),
            brand_hover: rgb(0x25b585).into(),
            brand_mark: rgb(0x34d399).into(),
            sprout_strong: rgb(0x5dcaa5).into(),
            sprout_soft: rgb(0x163329).into(),
            user_bubble: rgb(0x1c2b25).into(),
            file_link: rgb(0x6ea8fe).into(),
            pill_track_bg: rgb(0x111214).into(),
            pill_active_bg: rgb(0x24272f).into(),
            count_badge_bg: rgb(0x22252b).into(),
            amber: rgb(0xf59e0b).into(),
            amber_bg: rgba(0x78350f33).into(),
            amber_border: rgb(0xb45309).into(),
            danger: rgb(0xf87171).into(),
            danger_bg: rgba(0x7f1d1d44).into(),
            diff_add: rgb(0x4ade80).into(),
            diff_add_bg: rgba(0x14532d55).into(),
            diff_del: rgb(0xf87171).into(),
            diff_del_bg: rgba(0x7f1d1d44).into(),
            obs_pill_bg: rgba(0x1e2128f0).into(),
            obs_pill_on_bg: rgba(0x143027f5).into(),
            obs_pill_on_border: rgba(0x34d39973).into(),
            obs_pill_on_text: rgb(0x6ee7b7).into(),
        }
    }

    pub fn for_mode(dark: bool) -> Self {
        if dark { Self::dark() } else { Self::light() }
    }
}
