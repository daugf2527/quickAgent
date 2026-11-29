//! 1:1 GPUI translation of `frontend/src/builtin_plugins/daily-report/page.tsx`.
//!
//! Full Daily Report Workbench over `/api/daily-report/*`:
//! - Login status & inline credentials form (host never leaks tokens)
//! - Today's aggregated activity (sessions, modified files, git commits) + 1-click AI summarize via CodeChatDock
//! - Structured report draft editor (date, project, work content, problems, remark, overtime/leave presets)
//! - Save Draft (`PUT /draft`), Submit Report (`POST /reports`), and historical report rows.

use crate::{
    app::QuickAgentApp,
    assets::QuickIcon,
    theme::{HEADER_HEIGHT, QuickPalette},
};
use gpui::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::Input;

pub fn render_daily_report_workbench(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let dr = &app.daily_report;

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .bg(p.bg_main)
        .child(
            div()
                .h(px(HEADER_HEIGHT))
                .flex_none()
                .px(px(16.))
                .border_b_1()
                .border_color(p.border_subtle)
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(QuickIcon::HeaderDoc.svg(16., p.brand))
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("工作日报工作台"),
                        )
                        .child(
                            div()
                                .px(px(8.))
                                .py(px(2.))
                                .rounded(px(999.))
                                .bg(if dr.logged_in {
                                    p.active_pill
                                } else {
                                    p.pill_track_bg
                                })
                                .text_size(px(11.))
                                .text_color(if dr.logged_in {
                                    p.sprout_strong
                                } else {
                                    p.text_muted
                                })
                                .child(if dr.logged_in {
                                    format!("已登录 · {}", dr.nick_name)
                                } else {
                                    "未登录日报服务".into()
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .id("dr-ai-summarize")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(7.))
                                .bg(p.active_pill)
                                .border_1()
                                .border_color(p.accent_border)
                                .text_size(px(12.))
                                .text_color(p.sprout_strong)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.ask_ai_to_draft_daily_report(window, cx);
                                }))
                                .child("AI 生成今日日报"),
                        )
                        .child(
                            div()
                                .id("dr-refresh")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(7.))
                                .bg(p.pill_track_bg)
                                .hover(move |s| s.bg(p.hover_bg))
                                .text_size(px(12.))
                                .text_color(p.text_secondary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.refresh_daily_report(window, cx);
                                }))
                                .child("刷新"),
                        ),
                ),
        )
        .when(!dr.logged_in, |el| {
            el.child(
                div()
                    .flex_none()
                    .px(px(16.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(p.border_subtle)
                    .bg(p.sidebar_bg)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .w(px(240.))
                            .rounded(px(7.))
                            .border_1()
                            .border_color(p.card_border)
                            .bg(p.card_bg)
                            .px(px(6.))
                            .child(
                                Input::new(&app.dr_url_state)
                                    .bordered(false)
                                    .appearance(false),
                            ),
                    )
                    .child(
                        div()
                            .w(px(140.))
                            .rounded(px(7.))
                            .border_1()
                            .border_color(p.card_border)
                            .bg(p.card_bg)
                            .px(px(6.))
                            .child(
                                Input::new(&app.dr_user_state)
                                    .bordered(false)
                                    .appearance(false),
                            ),
                    )
                    .child(
                        div()
                            .w(px(140.))
                            .rounded(px(7.))
                            .border_1()
                            .border_color(p.card_border)
                            .bg(p.card_bg)
                            .px(px(6.))
                            .child(
                                Input::new(&app.dr_pass_state)
                                    .bordered(false)
                                    .appearance(false),
                            ),
                    )
                    .child(
                        div()
                            .id("dr-login-btn")
                            .px(px(12.))
                            .py(px(5.))
                            .rounded(px(7.))
                            .bg(p.brand)
                            .text_size(px(12.))
                            .text_color(gpui::white())
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.login_daily_report_action(window, cx);
                            }))
                            .child("登录日报系统"),
                    ),
            )
        })
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(
                    // Left column: Today's activity + history
                    div()
                        .id("dr-left-scroll")
                        .w(px(340.))
                        .h_full()
                        .flex_none()
                        .overflow_y_scroll()
                        .border_r_1()
                        .border_color(p.border_subtle)
                        .bg(p.sidebar_bg)
                        .p(px(14.))
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(
                            div()
                                .p(px(12.))
                                .rounded(px(10.))
                                .bg(p.card_bg)
                                .border_1()
                                .border_color(p.border_subtle)
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.text_primary)
                                        .child(format!(
                                            "今日活动汇总（{} 会话 · {} 文件 · {} 提交）",
                                            dr.sessions_count, dr.files_count, dr.commits_count
                                        )),
                                )
                                .when(dr.today_items.is_empty(), |box_el| {
                                    box_el.child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(p.text_muted)
                                            .child("今日暂无记录，点击「刷新」从内核拉取活动"),
                                    )
                                })
                                .children(dr.today_items.iter().map(|line| {
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(p.text_secondary)
                                        .child(format!("· {line}"))
                                })),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_muted)
                                .child(format!("历史日报记录（{}）", dr.history_rows.len())),
                        )
                        .children(dr.history_rows.iter().map(|(date, summary)| {
                            div()
                                .p(px(10.))
                                .rounded(px(9.))
                                .bg(p.card_bg)
                                .border_1()
                                .border_color(p.border_subtle)
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.sprout_strong)
                                        .child(date.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(p.text_secondary)
                                        .child(summary.chars().take(120).collect::<String>()),
                                )
                        })),
                )
                .child(
                    // Right column: Structured Daily Draft Editor
                    div()
                        .id("dr-editor-scroll")
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_y_scroll()
                        .p(px(20.))
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .w(px(160.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(p.card_border)
                                        .bg(p.sidebar_bg)
                                        .px(px(8.))
                                        .child(
                                            Input::new(&app.dr_date_state)
                                                .bordered(false)
                                                .appearance(false),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(p.card_border)
                                        .bg(p.sidebar_bg)
                                        .px(px(8.))
                                        .child(
                                            Input::new(&app.dr_proj_state)
                                                .bordered(false)
                                                .appearance(false),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("dr-add-proj-row")
                                        .px(px(10.))
                                        .py(px(5.))
                                        .rounded(px(8.))
                                        .bg(p.active_pill)
                                        .border_1()
                                        .border_color(p.accent_border)
                                        .flex()
                                        .items_center()
                                        .text_size(px(11.5))
                                        .text_color(p.sprout_strong)
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.add_daily_report_project_row(window, cx);
                                        }))
                                        .child("+ 追加项目条目"),
                                ),
                        )
                        .when(!app.dr_extra_projects.is_empty(), |col| {
                            col.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    .children(app.dr_extra_projects.iter().enumerate().map(
                                        |(pi, (pname, pwork))| {
                                            div()
                                                .p(px(9.))
                                                .rounded(px(8.))
                                                .bg(p.sidebar_bg)
                                                .border_1()
                                                .border_color(p.border_subtle)
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .text_size(px(12.))
                                                        .text_color(p.text_primary)
                                                        .truncate()
                                                        .child(format!(
                                                            "[{pname}] {}",
                                                            pwork.replace('\n', " ")
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .id(("dr-extra-rm", pi))
                                                        .text_size(px(11.))
                                                        .text_color(p.danger)
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if pi < this.dr_extra_projects.len()
                                                                {
                                                                    this.dr_extra_projects
                                                                        .remove(pi);
                                                                    cx.notify();
                                                                }
                                                            },
                                                        ))
                                                        .child("移除"),
                                                )
                                        },
                                    )),
                            )
                        })
                        .child(
                            div()
                                .h(px(200.))
                                .rounded(px(10.))
                                .border_1()
                                .border_color(p.card_border)
                                .bg(p.sidebar_bg)
                                .p(px(6.))
                                .child(
                                    Input::new(&app.dr_work_state)
                                        .h_full()
                                        .bordered(false)
                                        .appearance(false),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .flex_1()
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(p.card_border)
                                        .bg(p.sidebar_bg)
                                        .px(px(8.))
                                        .child(
                                            Input::new(&app.dr_problems_state)
                                                .bordered(false)
                                                .appearance(false),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(p.card_border)
                                        .bg(p.sidebar_bg)
                                        .px(px(8.))
                                        .child(
                                            Input::new(&app.dr_remark_state)
                                                .bordered(false)
                                                .appearance(false),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .w(px(180.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(p.card_border)
                                        .bg(p.sidebar_bg)
                                        .px(px(8.))
                                        .child(
                                            Input::new(&app.dr_reimb_state)
                                                .bordered(false)
                                                .appearance(false),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(p.card_border)
                                        .bg(p.sidebar_bg)
                                        .px(px(8.))
                                        .child(
                                            Input::new(&app.dr_reimb_reason_state)
                                                .bordered(false)
                                                .appearance(false),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .text_color(p.text_muted)
                                                .child("加班(h):"),
                                        )
                                        .children([0u32, 1, 2, 3, 4].into_iter().map(|h| {
                                            let active = app.daily_report.overtime_hours == h;
                                            div()
                                                .id(("dr-ot", h as usize))
                                                .px(px(8.))
                                                .py(px(3.))
                                                .rounded(px(6.))
                                                .bg(if active {
                                                    p.active_pill
                                                } else {
                                                    p.pill_track_bg
                                                })
                                                .text_size(px(11.5))
                                                .text_color(if active {
                                                    p.sprout_strong
                                                } else {
                                                    p.text_secondary
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.daily_report.overtime_hours = h;
                                                    cx.notify();
                                                }))
                                                .child(format!("{h}"))
                                        }))
                                        .child(
                                            div()
                                                .ml(px(10.))
                                                .text_size(px(12.))
                                                .text_color(p.text_muted)
                                                .child("请假(h):"),
                                        )
                                        .children([0u32, 4, 8].into_iter().map(|h| {
                                            let active = app.daily_report.leave_hours == h;
                                            div()
                                                .id(("dr-lv", h as usize))
                                                .px(px(8.))
                                                .py(px(3.))
                                                .rounded(px(6.))
                                                .bg(if active {
                                                    p.active_pill
                                                } else {
                                                    p.pill_track_bg
                                                })
                                                .text_size(px(11.5))
                                                .text_color(if active {
                                                    p.sprout_strong
                                                } else {
                                                    p.text_secondary
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.daily_report.leave_hours = h;
                                                    cx.notify();
                                                }))
                                                .child(format!("{h}"))
                                        })),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .id("dr-save-draft")
                                                .px(px(14.))
                                                .py(px(6.))
                                                .rounded(px(8.))
                                                .bg(p.pill_track_bg)
                                                .hover(move |s| s.bg(p.hover_bg))
                                                .text_size(px(12.5))
                                                .text_color(p.text_primary)
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.save_or_submit_daily_report(false, cx);
                                                }))
                                                .child("保存草稿"),
                                        )
                                        .child(
                                            div()
                                                .id("dr-submit")
                                                .px(px(14.))
                                                .py(px(6.))
                                                .rounded(px(8.))
                                                .bg(p.brand)
                                                .hover(move |s| s.bg(p.brand_hover))
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(gpui::white())
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.save_or_submit_daily_report(true, cx);
                                                }))
                                                .child("提交日报"),
                                        ),
                                ),
                        ),
                ),
        )
}
