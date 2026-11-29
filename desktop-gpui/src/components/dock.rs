//! 1:1 GPUI translation of `frontend/src/components/CodexDock.tsx` + `CodexDock.module.css`.
//!
//! - Exact `48px` width rail (`#f3f4f6` light / `#111214` dark) with `1px` right hairline border
//! - `32×32` buttons (`border-radius: 8px`, `gap: 8px`) using exact 2px-stroke SVGs from React
//! - Top group (6 tabs): Home, Blueprint/Skills Workbench, Git, SSH, Office Studio, Plugins
//! - Bottom group (2 actions): Settings, Light/Dark theme toggle

use crate::{
    app::{DockTab, QuickAgentApp},
    assets::QuickIcon,
    theme::{DOCK_WIDTH, QuickPalette},
};
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};

pub fn render_codex_dock(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let active_tab = app.dock_tab;
    let dark = app.dark;

    let dock_btn = move |id: &'static str, active: bool, icon: QuickIcon| {
        let icon_color = if active {
            if p.dark { p.brand_mark } else { p.brand }
        } else {
            p.text_muted
        };
        let bg = if active { p.active_pill } else { p.dock_bg };
        let border_col = if active { p.accent_border } else { bg };
        let hover_bg = if active { p.active_pill } else { p.hover_bg };

        div()
            .id(id)
            .w(px(32.))
            .h(px(32.))
            .rounded(px(8.))
            .border_1()
            .border_color(border_col)
            .bg(bg)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .child(icon.svg(20., icon_color))
    };

    div()
        .w(px(DOCK_WIDTH))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .justify_between()
        .items_center()
        .pt(px(12.))
        .pb(px(16.))
        .bg(p.dock_bg)
        .border_r_1()
        .border_color(p.border_subtle)
        .child(
            // Top group: exact 6 entries matching CodexDock.tsx
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .child(
                    dock_btn("dock-home", active_tab == DockTab::Home, QuickIcon::DockHome)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.dock_tab == DockTab::Home {
                                this.start_new_hero_session(cx);
                            } else {
                                this.select_dock_tab(DockTab::Home, cx);
                            }
                        })),
                )
                .child(
                    dock_btn(
                        "dock-skills",
                        active_tab == DockTab::Skills,
                        QuickIcon::DockBlueprint,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.select_dock_tab(DockTab::Skills, cx);
                    })),
                )
                .child(
                    dock_btn("dock-git", active_tab == DockTab::Git, QuickIcon::DockGit)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.select_dock_tab(DockTab::Git, cx);
                        })),
                )
                .child(
                    dock_btn("dock-ssh", active_tab == DockTab::Ssh, QuickIcon::DockSsh)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.select_dock_tab(DockTab::Ssh, cx);
                        })),
                )
                .child(
                    dock_btn(
                        "dock-office",
                        active_tab == DockTab::Office,
                        QuickIcon::DockOffice,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.select_dock_tab(DockTab::Office, cx);
                    })),
                )
                .child(
                    dock_btn(
                        "dock-plugins",
                        active_tab == DockTab::Plugins,
                        QuickIcon::DockPlugins,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.select_dock_tab(DockTab::Plugins, cx);
                    })),
                ),
        )
        .child(
            // Bottom group: Settings + Theme toggle (exact match to CodexDock.tsx)
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .when(active_tab != DockTab::Home, |el| {
                    el.child(
                        dock_btn("dock-code-chat", app.code_chat_dock_open, QuickIcon::BrandMark)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.code_chat_dock_open = !this.code_chat_dock_open;
                                cx.notify();
                            })),
                    )
                })
                .child(
                    dock_btn("dock-settings", app.settings_open, QuickIcon::DockSettings).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.settings_open = !this.settings_open;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    dock_btn(
                        "dock-theme",
                        false,
                        if dark {
                            QuickIcon::DockSun
                        } else {
                            QuickIcon::DockMoon
                        },
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_theme(window, cx);
                    })),
                ),
        )
}
