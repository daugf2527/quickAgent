//! 1:1 GPUI translation of `AgentPage.tsx`'s `CodexHeader` + `CodexHeader.module.css`.
//!
//! `48px` height, `#ffffff` (dark `#18191d`), `1px` bottom border `#e2e5ea`:
//! - Left: document icon + recent 2 turns (`上一轮` / `当前轮`) or session title
//! - Center: segmented pill tabs `对话 | 流程图` (`#f3f4f6` track + white active pill)
//! - Right: search icon, real duration badge (`进行中 / 耗时 Xs`), right-panel split toggle

use crate::{
    app::{ConversationTab, QuickAgentApp},
    assets::QuickIcon,
    kernel::{format_duration_ms, latest_turn_duration_ms},
    theme::{HEADER_HEIGHT, QuickPalette},
};
use gpui::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};

pub fn render_codex_header(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let title = app
        .active_task()
        .map(|t| t.display_title())
        .unwrap_or_else(|| "新会话".into());
    let running = app.active_task().is_some_and(|t| t.is_running());
    let duration_ms = latest_turn_duration_ms(&app.events, running);
    let tab = app.conversation_tab;
    let right_open = app.right_panel_open;

    // Last 2 user turns (mirrors AgentPage.tsx:233-236)
    let user_turns: Vec<String> = app
        .events
        .iter()
        .filter(|e| e.event_type == "user/message")
        .map(|e| {
            e.message_text()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|s| !s.is_empty())
        .collect();
    let recent_turns: Vec<(&'static str, String)> = match user_turns.len() {
        0 => Vec::new(),
        1 => vec![("当前轮", user_turns[0].clone())],
        n => vec![
            ("上一轮", user_turns[n - 2].clone()),
            ("当前轮", user_turns[n - 1].clone()),
        ],
    };

    let tab_pill = move |id: &'static str, active: bool, label: &'static str| {
        div()
            .id(id)
            .h(px(26.))
            .px(px(12.))
            .rounded(px(7.))
            .border_1()
            .border_color(if active {
                p.card_border
            } else {
                p.pill_track_bg
            })
            .bg(if active {
                p.pill_active_bg
            } else {
                p.pill_track_bg
            })
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if active { p.text_primary } else { p.text_muted })
            .child(label)
    };

    div()
        .h(px(HEADER_HEIGHT))
        .flex_none()
        .px(px(16.))
        .bg(p.bg_main)
        .border_b_1()
        .border_color(p.border_subtle)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .child(
            // Left: optional sidebar expand icon + doc icon + recent turns or title
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(8.))
                .when(app.sidebar_collapsed, |el| {
                    el.child(
                        div()
                            .id("hdr-expand-sidebar")
                            .w(px(28.))
                            .h(px(28.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.hover_bg))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar_collapsed = false;
                                cx.notify();
                            }))
                            .child(QuickIcon::SidebarCollapse.svg(15., p.text_muted)),
                    )
                })
                .child(QuickIcon::HeaderDoc.svg(15., p.text_muted))
                .child(if recent_turns.is_empty() {
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_primary)
                        .child(title)
                        .into_any_element()
                } else {
                    let count = recent_turns.len();
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .children(recent_turns.into_iter().enumerate().map(|(i, (lbl, txt))| {
                            let is_last = i + 1 == count;
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(7.))
                                .child(
                                    div()
                                        .flex_none()
                                        .text_size(px(11.))
                                        .text_color(p.text_muted)
                                        .child(lbl),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(12.5))
                                        .line_height(px(16.))
                                        .font_weight(if is_last {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(p.text_primary)
                                        .child(txt),
                                )
                        }))
                        .into_any_element()
                }),
        )
        .child(
            // Center: exact segmented pill tabs (`对话 | 流程图`)
            div()
                .flex_none()
                .p(px(2.))
                .rounded(px(9.))
                .border_1()
                .border_color(p.border_subtle)
                .bg(p.pill_track_bg)
                .flex()
                .items_center()
                .gap(px(2.))
                .child(
                    tab_pill("hdr-tab-chat", tab == ConversationTab::Chat, "对话").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.conversation_tab = ConversationTab::Chat;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    tab_pill("hdr-tab-flow", tab == ConversationTab::Flow, "流程图").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.conversation_tab = ConversationTab::Flow;
                            cx.notify();
                        }),
                    ),
                ),
        )
        .child(
            // Right utilities: search, real turn duration badge, right inspector split toggle
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.))
                .child(
                    div()
                        .id("hdr-history-search")
                        .w(px(28.))
                        .h(px(28.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.hover_bg))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_history_modal(cx);
                        }))
                        .child(QuickIcon::SidebarSearch.svg(15., p.text_muted)),
                )
                .when_some(duration_ms, |el, ms| {
                    el.child(
                        div()
                            .px(px(8.))
                            .py(px(3.))
                            .rounded_full()
                            .bg(if running { p.active_pill } else { p.pill_track_bg })
                            .border_1()
                            .border_color(if running {
                                p.accent_border
                            } else {
                                p.border_subtle
                            })
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if running {
                                p.sprout_strong
                            } else {
                                p.text_muted
                            })
                            .when(running, |b| {
                                b.child(
                                    div()
                                        .w(px(6.))
                                        .h(px(6.))
                                        .rounded_full()
                                        .bg(p.brand_mark),
                                )
                            })
                            .child(format!(
                                "{} {}",
                                if running { "进行中" } else { "耗时" },
                                format_duration_ms(ms)
                            )),
                    )
                })
                .child(
                    div()
                        .id("hdr-toggle-right-panel")
                        .w(px(28.))
                        .h(px(28.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .bg(if right_open { p.active_pill } else { p.bg_main })
                        .hover(move |s| s.bg(if right_open { p.active_pill } else { p.hover_bg }))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.right_panel_open = !this.right_panel_open;
                            cx.notify();
                        }))
                        .child(QuickIcon::HeaderPanelRight.svg(
                            15.,
                            if right_open { p.brand } else { p.text_muted },
                        )),
                ),
        )
}
