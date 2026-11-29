//! 1:1 GPUI translation of `frontend/src/components/PlanProgress.tsx` (`variant="dock"`).
//!
//! Sits directly above the bottom floating Composer when the current task has `plan/updated` steps.

use crate::{
    app::QuickAgentApp,
    assets::QuickIcon,
    kernel::extract_latest_plan,
    theme::{CONVERSATION_MAX_WIDTH, QuickPalette},
};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};

pub fn render_plan_progress_dock(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> Option<AnyElement> {
    let steps = extract_latest_plan(&app.events);
    if steps.is_empty() {
        return None;
    }

    let total = steps.len();
    let done = steps.iter().filter(|s| s.status == "done").count();
    let pct = (done * 100) / total;
    let headline = steps
        .iter()
        .find(|s| s.status == "blocked")
        .or_else(|| steps.iter().find(|s| s.status == "in_progress"))
        .map(|s| s.title.clone())
        .unwrap_or_else(|| {
            if done == total {
                "所有计划步骤已完成".into()
            } else {
                format!("任务计划（{done}/{total}）")
            }
        });
    let expanded = app.plan_dock_expanded;

    Some(
        div()
            .w_full()
            .flex()
            .justify_center()
            .px(px(16.))
            .pb(px(4.))
            .child(
                div()
                    .w_full()
                    .max_w(px(CONVERSATION_MAX_WIDTH))
                    .rounded(px(12.))
                    .bg(p.sidebar_bg)
                    .border_1()
                    .border_color(p.border_subtle)
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("plan-dock-header")
                            .px(px(12.))
                            .py(px(7.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.hover_bg))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.plan_dock_expanded = !this.plan_dock_expanded;
                                cx.notify();
                            }))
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
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .px(px(6.))
                                            .py(px(1.))
                                            .rounded_full()
                                            .bg(p.active_pill)
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.sprout_strong)
                                            .child(format!("{pct}%")),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.text_primary)
                                            .child(headline),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(p.text_muted)
                                            .child(format!("{done}/{total}")),
                                    )
                                    .child(
                                        if expanded {
                                            QuickIcon::SidebarChevronDown
                                        } else {
                                            QuickIcon::SidebarChevronRight
                                        }
                                        .svg(12., p.text_muted),
                                    ),
                            ),
                    )
                    .when(expanded, |el| {
                        el.child(
                            div()
                                .px(px(12.))
                                .pb(px(8.))
                                .pt(px(2.))
                                .border_t_1()
                                .border_color(p.border_subtle)
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .children(steps.into_iter().map(|st| {
                                    let (glyph, col) = match st.status.as_str() {
                                        "done" => ("✓", p.diff_add),
                                        "in_progress" => ("●", p.brand),
                                        "blocked" => ("!", p.danger),
                                        _ => ("○", p.text_muted),
                                    };
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(7.))
                                        .text_size(px(12.))
                                        .child(
                                            div()
                                                .w(px(14.))
                                                .flex_none()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(col)
                                                .child(glyph),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_color(if st.status == "done" {
                                                    p.text_muted
                                                } else {
                                                    p.text_primary
                                                })
                                                .child(st.title),
                                        )
                                })),
                        )
                    }),
            )
            .into_any_element(),
    )
}
