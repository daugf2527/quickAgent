//! 1:1 GPUI translation of `frontend/src/experimental/blueprintObserver/BlueprintObserverHost.tsx`
//! + `BlueprintObserverHost.module.css`.
//!
//! Sits INSIDE the center conversation column (NOT inside `CodexRightPanel`!):
//! - Top-right `30px` rounded launcher pill (`top: 56px, right: 16px`)
//! - Bottom-right floating suggestion popup card (`368px`, `right: 20px, bottom: 112px`) with
//!   `忽略` / `直接插嘴(或直接发送)` / `打开观察者` actions
//! - Clicking the pill opens the self-contained Observer slide-over drawer with SQLite config
//!   toggles, inspect/report triggers, reset button, native Markdown transcript, and live
//!   chat-with-observer composer (`/api/blueprint/observer/chat`).

use crate::{
    app::QuickAgentApp,
    assets::QuickIcon,
    components::markdown::render_markdown_document,
    theme::QuickPalette,
};
use gpui::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::Input;

pub fn has_unhandled_suggestion(app: &QuickAgentApp) -> bool {
    let link = &app.observer_state.link;
    let Some(sug) = link.latest_suggestion.as_ref() else {
        return false;
    };
    sug.should_interject
        && !link.dismissed_suggestion_ids.iter().any(|d| d == &sug.id)
}

pub fn render_observer_pill(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let obs_on = app.observer_state.config.enabled;
    let has_alert = obs_on && has_unhandled_suggestion(app);

    div()
        .id("obs-floating-pill")
        .absolute()
        .top(px(56.))
        .right(px(16.))
        .h(px(30.))
        .px(px(11.))
        .rounded_full()
        .cursor_pointer()
        .border_1()
        .border_color(if has_alert {
            p.amber_border
        } else if obs_on {
            p.obs_pill_on_border
        } else {
            p.card_border
        })
        .bg(if has_alert {
            p.amber_bg
        } else if obs_on {
            p.obs_pill_on_bg
        } else {
            p.obs_pill_bg
        })
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if has_alert {
            p.amber
        } else if obs_on {
            p.obs_pill_on_text
        } else {
            p.text_secondary
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.observer_drawer_open = !this.observer_drawer_open;
            cx.notify();
        }))
        .child(
            div()
                .w(px(7.))
                .h(px(7.))
                .rounded_full()
                .bg(if has_alert {
                    p.amber
                } else if obs_on {
                    p.brand_mark
                } else {
                    p.text_muted
                }),
        )
        .child(if has_alert {
            "观察者 · 有建议"
        } else if obs_on {
            "观察者 · 开"
        } else {
            "观察者 · 关"
        })
}

/// Bottom-right floating suggestion card (`popupCard`: `368px`, `right: 20px, bottom: 112px`).
pub fn render_observer_popup(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let sug = app
        .observer_state
        .link
        .latest_suggestion
        .clone()
        .unwrap_or_default();
    let is_blocker = sug.severity.eq_ignore_ascii_case("blocker");
    let watched_running = app.active_task().is_some_and(|t| t.is_running());
    let sug_id_dismiss = sug.id.clone();
    let interject_text = sug.interject.clone();
    let has_interject = !interject_text.trim().is_empty();

    div()
        .id("obs-floating-popup")
        .absolute()
        .right(px(20.))
        .bottom(px(112.))
        .w(px(368.))
        .rounded(px(16.))
        .bg(p.card_bg)
        .border_1()
        .border_color(if is_blocker {
            p.danger
        } else {
            p.card_border
        })
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(5.))
                                .bg(if is_blocker { p.danger_bg } else { p.amber_bg })
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if is_blocker { p.danger } else { p.amber })
                                .child(if is_blocker { "阻塞提醒" } else { "观察者建议" }),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(sug.title),
                        ),
                )
                .child(
                    div()
                        .id("obs-popup-close")
                        .w(px(24.))
                        .h(px(24.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.hover_bg))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dismiss_observer_suggestion(sug_id_dismiss.clone(), cx);
                        }))
                        .child(QuickIcon::PanelClose.svg(13., p.text_muted)),
                ),
        )
        .when(!sug.reason.trim().is_empty(), |el| {
            el.child(
                div()
                    .text_size(px(12.5))
                    .line_height(px(18.))
                    .text_color(p.text_secondary)
                    .child(sug.reason),
            )
        })
        .when(has_interject, |el| {
            el.child(
                div()
                    .p(px(8.))
                    .rounded(px(8.))
                    .bg(p.sidebar_bg)
                    .border_1()
                    .border_color(p.border_subtle)
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_muted)
                            .child("拟插嘴"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(p.text_primary)
                            .child(interject_text.clone()),
                    ),
            )
        })
        .child(
            div()
                .pt(px(2.))
                .flex()
                .items_center()
                .justify_end()
                .gap(px(6.))
                .child(
                    div()
                        .id("obs-popup-open-drawer")
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(px(7.))
                        .bg(p.pill_track_bg)
                        .hover(move |s| s.bg(p.hover_bg))
                        .text_size(px(12.))
                        .text_color(p.text_secondary)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.observer_drawer_open = true;
                            cx.notify();
                        }))
                        .child("详情"),
                )
                .when(has_interject, |row| {
                    let send_txt = interject_text.clone();
                    row.child(
                        div()
                            .id("obs-popup-interject")
                            .px(px(12.))
                            .py(px(5.))
                            .rounded(px(7.))
                            .bg(p.brand)
                            .hover(move |s| s.bg(p.brand_hover))
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(gpui::white())
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.apply_observer_interject(send_txt.clone(), window, cx);
                            }))
                            .child(if watched_running {
                                "直接插嘴"
                            } else {
                                "直接发送"
                            }),
                    )
                }),
        )
}

pub fn render_observer_drawer(
    app: &QuickAgentApp,
    p: QuickPalette,
    _window: &mut Window,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let cfg = &app.observer_state.config;
    let link = &app.observer_state.link;
    let obs_on = cfg.enabled;

    let mut obs_cards = Vec::new();
    for e in app
        .observer_events
        .iter()
        .filter(|e| e.event_type == "assistant/message" || e.event_type == "user/message")
    {
        let txt = e.message_text();
        if txt.trim().is_empty() {
            continue;
        }
        let is_user = e.event_type == "user/message";
        if is_user {
            obs_cards.push(
                div()
                    .w_full()
                    .flex()
                    .justify_end()
                    .child(
                        div()
                            .max_w_full()
                            .px(px(10.))
                            .py(px(7.))
                            .rounded(px(10.))
                            .bg(p.user_bubble)
                            .text_size(px(12.))
                            .text_color(p.text_primary)
                            .child(txt),
                    )
                    .into_any_element(),
            );
        } else {
            let md = render_markdown_document(&txt, 900_000 + e.seq as usize, p, cx);
            obs_cards.push(
                div()
                    .w_full()
                    .min_w_0()
                    .p(px(10.))
                    .rounded(px(10.))
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(p.border_subtle)
                    .child(md)
                    .into_any_element(),
            );
        }
    }

    let toggle_chip = move |id: &'static str, on: bool, label: &'static str| {
        div()
            .id(id)
            .px(px(9.))
            .py(px(4.))
            .rounded(px(7.))
            .cursor_pointer()
            .text_size(px(11.5))
            .bg(if on { p.active_pill } else { p.card_bg })
            .border_1()
            .border_color(if on { p.accent_border } else { p.border_subtle })
            .text_color(if on { p.sprout_strong } else { p.text_secondary })
            .child(format!("{label}: {}", if on { "开" } else { "关" }))
    };

    div()
        .absolute()
        .top(px(48.))
        .right(px(0.))
        .bottom(px(0.))
        .w(px(396.))
        .bg(p.panel_bg)
        .border_l_1()
        .border_color(p.border_subtle)
        .flex()
        .flex_col()
        .child(
            div()
                .h(px(44.))
                .flex_none()
                .px(px(14.))
                .border_b_1()
                .border_color(p.border_subtle)
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(
                            div()
                                .w(px(7.))
                                .h(px(7.))
                                .rounded_full()
                                .bg(if obs_on { p.brand_mark } else { p.text_muted }),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("蓝图观察者 · Rust 内核守护"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .id("obs-reset-btn")
                                .px(px(7.))
                                .py(px(3.))
                                .rounded(px(5.))
                                .text_size(px(11.))
                                .text_color(p.text_muted)
                                .cursor_pointer()
                                .hover(move |s| s.bg(p.hover_bg).text_color(p.text_primary))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.reset_observer_session(cx);
                                }))
                                .child("重置"),
                        )
                        .child(
                            div()
                                .id("obs-drawer-close")
                                .w(px(26.))
                                .h(px(26.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(p.hover_bg))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.observer_drawer_open = false;
                                    cx.notify();
                                }))
                                .child(QuickIcon::PanelClose.svg(14., p.text_muted)),
                        ),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(toggle_chip("obs-en", cfg.enabled, "观察者").on_click(
                            cx.listener(|this, _, _, cx| {
                                let next = !this.observer_state.config.enabled;
                                this.toggle_observer_flag("enabled", next, cx);
                            }),
                        ))
                        .child(
                            toggle_chip("obs-auto", cfg.auto_inspect, "自动巡检").on_click(
                                cx.listener(|this, _, _, cx| {
                                    let next = !this.observer_state.config.auto_inspect;
                                    this.toggle_observer_flag("auto_inspect", next, cx);
                                }),
                            ),
                        )
                        .child(
                            toggle_chip(
                                "obs-apply",
                                cfg.auto_apply_blueprint,
                                "自动应用纯 JS 蓝图",
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = !this.observer_state.config.auto_apply_blueprint;
                                this.toggle_observer_flag("auto_apply_blueprint", next, cx);
                            })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .id("obs-inspect-now")
                                .px(px(10.))
                                .py(px(5.))
                                .rounded(px(7.))
                                .bg(p.brand)
                                .hover(move |s| s.bg(p.brand_hover))
                                .text_color(gpui::white())
                                .text_size(px(12.))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.trigger_observer("manual", cx);
                                }))
                                .child("立即巡检"),
                        )
                        .child(
                            div()
                                .id("obs-report-bp")
                                .px(px(10.))
                                .py(px(5.))
                                .rounded(px(7.))
                                .bg(p.card_bg)
                                .border_1()
                                .border_color(p.border_subtle)
                                .text_size(px(12.))
                                .text_color(p.text_primary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.trigger_observer("blueprint_report", cx);
                                }))
                                .child("沉淀纯 JS 蓝图"),
                        ),
                )
                .when_some(link.last_apply_notice.clone(), |d, notice| {
                    d.child(
                        div()
                            .p(px(8.))
                            .rounded(px(8.))
                            .bg(p.diff_add_bg)
                            .text_size(px(11.5))
                            .text_color(p.diff_add)
                            .child(notice),
                    )
                })
                .child(
                    div()
                        .id("obs-drawer-transcript")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .children(obs_cards),
                )
                .child(
                    // Direct chat-with-observer composer (`/api/blueprint/observer/chat`)
                    div()
                        .flex_none()
                        .p(px(6.))
                        .rounded(px(10.))
                        .bg(p.card_bg)
                        .border_1()
                        .border_color(p.card_border)
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&app.observer_chat_state)
                                    .bordered(false)
                                    .appearance(false),
                            ),
                        )
                        .child(
                            div()
                                .id("obs-chat-send")
                                .px(px(10.))
                                .py(px(5.))
                                .rounded(px(7.))
                                .bg(p.brand)
                                .hover(move |s| s.bg(p.brand_hover))
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(gpui::white())
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.submit_observer_chat(window, cx);
                                }))
                                .child("询问"),
                        ),
                ),
        )
}
