//! 1:1 GPUI translation of `frontend/src/components/ApprovalCards.tsx`.
//!
//! Renders live `approval/request` cards at the end of `ChatView` when the agent waits for
//! user permission (`执行前询问` or AI-escalated `自动审批`), calling `POST /agent/tasks/{id}/approvals`.

use crate::{
    app::QuickAgentApp,
    assets::QuickIcon,
    kernel::extract_pending_approvals,
    theme::QuickPalette,
};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};

fn approval_tool_label(tool: &str) -> String {
    match tool {
        "exec_command" | "run_program" => "运行命令".into(),
        "run_project_script" => "运行项目脚本".into(),
        "install_dependencies" => "安装依赖".into(),
        "browser_open" => "打开浏览器".into(),
        "write_file" | "edit_file" | "replace_range" => "写入工作区外的文件".into(),
        "read_file" | "read_file_lines" | "list_dir" => "读取工作区外的文件".into(),
        other => format!("调用 {other}"),
    }
}

pub fn render_approval_cards(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> Option<AnyElement> {
    let pending = extract_pending_approvals(&app.events);
    if pending.is_empty() {
        return None;
    }

    let mut cards = Vec::with_capacity(pending.len());
    for (idx, item) in pending.into_iter().enumerate() {
        let high_risk =
            item.unsandboxed || item.outside_write || !item.outside_paths.is_empty();
        let submitted = app.submitted_approvals.contains(&item.call_id);
        let cid_deny = item.call_id.clone();
        let cid_once = item.call_id.clone();
        let cid_sess = item.call_id.clone();
        let cid_proj = item.call_id.clone();

        cards.push(
            div()
                .w_full()
                .p(px(14.))
                .rounded(px(14.))
                .bg(p.card_bg)
                .border_1()
                .border_color(if high_risk {
                    p.amber_border
                } else {
                    p.accent_border
                })
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div()
                                .w(px(30.))
                                .h(px(30.))
                                .rounded_full()
                                .bg(if high_risk {
                                    p.amber_bg
                                } else {
                                    p.active_pill
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    if high_risk {
                                        QuickIcon::ComposerFullAccess
                                    } else {
                                        QuickIcon::ComposerShieldAsk
                                    }
                                    .svg(
                                        15.,
                                        if high_risk { p.amber } else { p.sprout_strong },
                                    ),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.text_primary)
                                        .child(approval_tool_label(&item.tool)),
                                )
                                .when(!item.workdir.is_empty() || !item.shell.is_empty(), |el| {
                                    let meta = [item.shell.as_str(), item.workdir.as_str()]
                                        .into_iter()
                                        .filter(|s| !s.is_empty())
                                        .collect::<Vec<_>>()
                                        .join(" · ");
                                    el.child(
                                        div()
                                            .truncate()
                                            .text_size(px(11.5))
                                            .text_color(p.text_muted)
                                            .child(meta),
                                    )
                                }),
                        ),
                )
                .when(item.unsandboxed, |el| {
                    el.child(
                        div()
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(8.))
                            .bg(p.amber_bg)
                            .text_size(px(12.))
                            .text_color(p.amber)
                            .child("命令将以当前系统用户权限运行，可访问该用户有权限使用的文件与系统资源。"),
                    )
                })
                .when(!item.review_reason.is_empty(), |el| {
                    el.child(
                        div()
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(8.))
                            .bg(p.amber_bg)
                            .text_size(px(12.))
                            .text_color(p.amber)
                            .child(format!("自动审批转交给你：{}", item.review_reason)),
                    )
                })
                .when(!item.outside_paths.is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_muted)
                            .child(format!("工作区外路径：{}", item.outside_paths.join("、"))),
                    )
                })
                .when(!item.summary.is_empty(), |el| {
                    el.child(
                        div()
                            .w_full()
                            .px(px(10.))
                            .py(px(8.))
                            .rounded(px(8.))
                            .bg(p.sidebar_bg)
                            .border_1()
                            .border_color(p.border_subtle)
                            .text_size(px(12.))
                            .text_color(p.text_primary)
                            .child(item.summary),
                    )
                })
                .child(
                    div()
                        .pt(px(2.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .when(!item.once_only && !submitted, |row| {
                                    row.child(
                                        div()
                                            .id(("appr-sess", idx))
                                            .px(px(9.))
                                            .py(px(5.))
                                            .rounded(px(7.))
                                            .bg(p.pill_track_bg)
                                            .hover(move |s| s.bg(p.hover_bg))
                                            .text_size(px(11.5))
                                            .text_color(p.text_secondary)
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.submit_approval(
                                                    cid_sess.clone(),
                                                    "session",
                                                    cx,
                                                );
                                            }))
                                            .child("本会话允许"),
                                    )
                                    .when(item.allow_project, |r| {
                                        r.child(
                                            div()
                                                .id(("appr-proj", idx))
                                                .px(px(9.))
                                                .py(px(5.))
                                                .rounded(px(7.))
                                                .bg(p.pill_track_bg)
                                                .hover(move |s| s.bg(p.hover_bg))
                                                .text_size(px(11.5))
                                                .text_color(p.text_secondary)
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.submit_approval(
                                                        cid_proj.clone(),
                                                        "project",
                                                        cx,
                                                    );
                                                }))
                                                .child("该项目允许"),
                                        )
                                    })
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .id(("appr-deny", idx))
                                        .px(px(12.))
                                        .py(px(5.))
                                        .rounded(px(8.))
                                        .bg(p.pill_track_bg)
                                        .hover(move |s| s.bg(p.hover_bg))
                                        .text_size(px(12.))
                                        .text_color(p.text_secondary)
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !submitted {
                                                this.submit_approval(cid_deny.clone(), "deny", cx);
                                            }
                                        }))
                                        .child("拒绝"),
                                )
                                .child(
                                    div()
                                        .id(("appr-once", idx))
                                        .px(px(12.))
                                        .py(px(5.))
                                        .rounded(px(8.))
                                        .bg(p.brand)
                                        .hover(move |s| s.bg(p.brand_hover))
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(gpui::white())
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !submitted {
                                                this.submit_approval(cid_once.clone(), "once", cx);
                                            }
                                        }))
                                        .child(if submitted { "已提交…" } else { "允许这一次" }),
                                ),
                        ),
                ),
        );
    }

    Some(
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(cards)
            .into_any_element(),
    )
}
