//! 1:1 GPUI translation of `frontend/src/components/CodeChatDock.tsx` + `BlueprintAgentDock.tsx`.
//!
//! Collapsible right-side companion AI chat drawer usable alongside Git, SSH, Office Studio,
//! Blueprint Workbench, Daily Report, and Plugins — sharing the active session and allowing
//! instant side-by-side AI collaboration without leaving the current workbench.

use crate::{
    app::{DockTab, QuickAgentApp},
    assets::QuickIcon,
    components::markdown::render_markdown_document,
    theme::{HEADER_HEIGHT, QuickPalette},
};
use gpui::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::Input;

pub fn render_code_chat_dock(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let title = app
        .active_task()
        .map(|t| t.display_title())
        .unwrap_or_else(|| "伴随式 AI 助手".into());
    let running = app.active_task().is_some_and(|t| t.is_running());

    // Extract recent user/assistant messages for compact side-by-side viewing
    let recent_msgs: Vec<(bool, i64, String)> = app
        .events
        .iter()
        .filter_map(|ev| match ev.event_type.as_str() {
            "user/message" => {
                let t = ev.message_text();
                (!t.trim().is_empty()).then_some((true, ev.seq, t))
            }
            "assistant/message" => {
                let t = ev.message_text();
                (!t.trim().is_empty()).then_some((false, ev.seq, t))
            }
            _ => None,
        })
        .rev()
        .take(14)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();

    div()
        .w(px(360.))
        .h_full()
        .flex_none()
        .bg(p.bg_main)
        .border_l_1()
        .border_color(p.border_subtle)
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            // 48px Header
            div()
                .h(px(HEADER_HEIGHT))
                .flex_none()
                .px(px(12.))
                .border_b_1()
                .border_color(p.border_subtle)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(QuickIcon::BrandMark.svg(16., p.brand_mark))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(title),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .id("ccd-go-home")
                                .px(px(7.))
                                .py(px(2.))
                                .rounded(px(5.))
                                .bg(p.pill_track_bg)
                                .hover(move |s| s.bg(p.hover_bg))
                                .text_size(px(11.))
                                .text_color(p.text_secondary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.code_chat_dock_open = false;
                                    this.dock_tab = DockTab::Home;
                                    cx.notify();
                                }))
                                .child("全屏"),
                        )
                        .child(
                            div()
                                .id("ccd-close")
                                .w(px(24.))
                                .h(px(24.))
                                .rounded(px(6.))
                                .hover(move |s| s.bg(p.hover_bg))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.code_chat_dock_open = false;
                                    cx.notify();
                                }))
                                .child(QuickIcon::PanelClose.svg(13., p.text_muted)),
                        ),
                ),
        )
        .child(
            // Scrollable transcript
            div()
                .id("ccd-transcript-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .when(recent_msgs.is_empty(), |el| {
                    el.child(
                        div()
                            .py(px(28.))
                            .text_size(px(12.))
                            .text_color(p.text_muted)
                            .child("在当前工作台旁直接向 AI 提问，上下文自动关联当前工作区。"),
                    )
                })
                .children(recent_msgs.into_iter().map(|(is_user, seq, txt)| {
                    if is_user {
                        div()
                            .w_full()
                            .flex()
                            .justify_end()
                            .child(
                                div()
                                    .max_w(px(300.))
                                    .px(px(10.))
                                    .py(px(7.))
                                    .rounded(px(10.))
                                    .bg(p.user_bubble)
                                    .text_size(px(12.5))
                                    .line_height(px(18.))
                                    .text_color(p.text_primary)
                                    .child(txt),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .w_full()
                            .child(render_markdown_document(
                                &txt,
                                500_000 + seq as usize,
                                p,
                                cx,
                            ))
                            .into_any_element()
                    }
                }))
                .when(running, |el| {
                    el.child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.sprout_strong)
                            .child("● AI 正在实时执行中…"),
                    )
                }),
        )
        .child(
            // Compact bottom input
            div()
                .flex_none()
                .p(px(10.))
                .border_t_1()
                .border_color(p.border_subtle)
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .rounded(px(10.))
                        .border_1()
                        .border_color(p.card_border)
                        .bg(p.sidebar_bg)
                        .px(px(8.))
                        .py(px(4.))
                        .child(
                            Input::new(&app.dock_chat_input_state)
                                .bordered(false)
                                .appearance(false),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(p.text_muted)
                                .child("伴随式工作台对话"),
                        )
                        .child(
                            div()
                                .id("ccd-send-btn")
                                .px(px(12.))
                                .py(px(4.))
                                .rounded(px(7.))
                                .bg(p.brand)
                                .hover(move |s| s.bg(p.brand_hover))
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(gpui::white())
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.submit_dock_chat(window, cx);
                                }))
                                .child(if running { "插话" } else { "发送" }),
                        ),
                ),
        )
}
