//! Exact SVG icon bundle extracted 1:1 from QuickAgent's React components
//! (`CodexDock.tsx`, `BrandMark.tsx`, `FolderGlyph.tsx`, `ParchmentQuillIcon.tsx`,
//! `Sidebar.tsx`, `AgentPage.tsx`, `CodexRightPanel.tsx`, `Composer.tsx`).

use gpui::{AssetSource, Hsla, Result, SharedString, Styled as _, Svg, px, svg};
use rust_embed::RustEmbed;
use std::borrow::Cow;

#[derive(RustEmbed)]
#[folder = "assets"]
#[include = "icons/*.svg"]
struct QuickIconEmbed;

/// Composite asset source: serves QuickAgent's custom 1:1 React SVGs under `quick/...`
/// and delegates all other paths (e.g. `icons/...` for `gpui-component`) to `gpui_component_assets::Assets`.
pub struct CombinedAssets;

impl AssetSource for CombinedAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path.is_empty() {
            return Ok(None);
        }
        if let Some(rel) = path.strip_prefix("quick/") {
            if let Some(file) = QuickIconEmbed::get(rel) {
                return Ok(Some(file.data));
            }
        }
        gpui_component_assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut out = gpui_component_assets::Assets.list(path).unwrap_or_default();
        for item in QuickIconEmbed::iter() {
            let full = format!("quick/{item}");
            if full.starts_with(path) {
                out.push(full.into());
            }
        }
        Ok(out)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub enum QuickIcon {
    BrandMark,
    DockHome,
    DockBlueprint,
    DockGit,
    DockSsh,
    DockOffice,
    DockPlugins,
    DockSettings,
    DockSun,
    DockMoon,
    SidebarSearch,
    SidebarCollapse,
    SidebarPlus,
    SidebarCode,
    SidebarChat,
    SidebarFolder,
    SidebarChevronRight,
    SidebarChevronDown,
    SidebarArchive,
    HeaderDoc,
    HeaderPanelRight,
    PanelClose,
    PanelFolder,
    ComposerShieldAsk,
    ComposerShieldAuto,
    ComposerFullAccess,
    ComposerSend,
    ComposerStop,
}

impl QuickIcon {
    pub fn asset_path(self) -> &'static str {
        match self {
            Self::BrandMark => "quick/icons/brand-mark.svg",
            Self::DockHome => "quick/icons/dock-home.svg",
            Self::DockBlueprint => "quick/icons/dock-blueprint.svg",
            Self::DockGit => "quick/icons/dock-git.svg",
            Self::DockSsh => "quick/icons/dock-ssh.svg",
            Self::DockOffice => "quick/icons/dock-office.svg",
            Self::DockPlugins => "quick/icons/dock-plugins.svg",
            Self::DockSettings => "quick/icons/dock-settings.svg",
            Self::DockSun => "quick/icons/dock-sun.svg",
            Self::DockMoon => "quick/icons/dock-moon.svg",
            Self::SidebarSearch => "quick/icons/sidebar-search.svg",
            Self::SidebarCollapse => "quick/icons/sidebar-collapse.svg",
            Self::SidebarPlus => "quick/icons/sidebar-plus.svg",
            Self::SidebarCode => "quick/icons/sidebar-code.svg",
            Self::SidebarChat => "quick/icons/sidebar-chat.svg",
            Self::SidebarFolder => "quick/icons/sidebar-folder.svg",
            Self::SidebarChevronRight => "quick/icons/sidebar-chevron-right.svg",
            Self::SidebarChevronDown => "quick/icons/sidebar-chevron-down.svg",
            Self::SidebarArchive => "quick/icons/sidebar-archive.svg",
            Self::HeaderDoc => "quick/icons/header-doc.svg",
            Self::HeaderPanelRight => "quick/icons/header-panel-right.svg",
            Self::PanelClose => "quick/icons/panel-close.svg",
            Self::PanelFolder => "quick/icons/panel-folder.svg",
            Self::ComposerShieldAsk => "quick/icons/composer-shield-ask.svg",
            Self::ComposerShieldAuto => "quick/icons/composer-shield-auto.svg",
            Self::ComposerFullAccess => "quick/icons/composer-full-access.svg",
            Self::ComposerSend => "quick/icons/composer-send.svg",
            Self::ComposerStop => "quick/icons/composer-stop.svg",
        }
    }

    pub fn svg(self, size_px: f32, color: Hsla) -> Svg {
        svg()
            .path(self.asset_path())
            .size(px(size_px))
            .flex_none()
            .text_color(color)
    }
}
