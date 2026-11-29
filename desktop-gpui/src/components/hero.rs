//! 1:1 GPUI translation of `HeroPage` from `frontend/src/components/AgentPage.tsx`
//! + `Welcome.module.css`.
//!
//! Centered `BrandMark(44px)` + heading (`在 <workspace> 开始` / `今天想聊点什么`) +
//! centered `760px` Composer card — no invented starter chips!

use crate::{
    app::{QuickAgentApp, SettingsTab, SidebarMode},
    assets::QuickIcon,
    components::composer::render_codex_composer,
    kernel::workspace_basename,
    theme::{CONVERSATION_MAX_WIDTH, QuickPalette},
};
use gpui::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};

pub fn render_hero_page(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let current_ws = app
        .active_workspace
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(workspace_basename);

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .bg(p.bg_main)
        .px(px(24.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .child(
            div()
                .w_full()
                .max_w(px(CONVERSATION_MAX_WIDTH))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(24.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(14.))
                        .child(QuickIcon::BrandMark.svg(44., p.brand_mark))
                        .child(match (app.sidebar_mode, current_ws) {
                            (SidebarMode::Chat, _) => div()
                                .text_size(px(26.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("今天想聊点什么")
                                .into_any_element(),
                            (SidebarMode::Code, None) => div()
                                .text_size(px(26.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("准备好开始新的代码任务了吗")
                                .into_any_element(),
                            (SidebarMode::Code, Some(ws_name)) => div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .text_size(px(26.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("在")
                                .child(
                                    div()
                                        .text_color(p.brand)
                                        .child(ws_name),
                                )
                                .child("开始")
                                .into_any_element(),
                        }),
                )
                .when(app.kernel.is_some() && app.settings.models.is_empty(), |el| {
                    // OnboardingSurface (`OnboardingSurface.tsx` parity) when no model is configured yet
                    el.child(
                        div()
                            .w_full()
                            .p(px(14.))
                            .rounded(px(12.))
                            .bg(p.active_pill)
                            .border_1()
                            .border_color(p.accent_border)
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .text_size(px(13.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.sprout_strong)
                                            .child("欢迎使用 QuickAgent · 先配置一个模型提供商"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(p.text_secondary)
                                            .child("尚未检测到可用模型，填写 API Key 与 Base URL 后即可开始对话。"),
                                    ),
                            )
                            .child(
                                div()
                                    .id("hero-onboarding-cfg")
                                    .flex_none()
                                    .px(px(12.))
                                    .py(px(6.))
                                    .rounded(px(8.))
                                    .bg(p.brand)
                                    .hover(move |s| s.bg(p.brand_hover))
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(gpui::white())
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.settings_open = true;
                                        this.settings_tab = SettingsTab::Models;
                                        this.refresh_full_settings(window, cx);
                                        cx.notify();
                                    }))
                                    .child("立即配置 →"),
                            ),
                    )
                })
                .child(div().w_full().child(render_codex_composer(app, p, true, cx))),
        )
}
