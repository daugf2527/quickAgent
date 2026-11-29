//! 1:1 GPUI translation of `frontend/src/components/Sidebar.tsx` + `CodexSidebar.module.css`.
//!
//! Structure mirrored identically from React:
//! 1. `48px` header: `BrandMark(26px)` + `QuickAgent` on left, Search + Collapse (`28×28`) on right
//! 2. `actionStack` (horizontal row): soft-emerald `+ 新会话` button (`flex: 1`, `34px`) +
//!    segmented `代码 | 聊天` mode switch (`#f3f4f6` track, crisp white active tab)
//! 3. Collapsible search input (`searchBox`)
//! 4. Scrollable `工作区` / `最近聊天` section header (with Archive toggle + Add Project `+`)
//! 5. Collapsible project folder tree (`chevron` + `FolderGlyph(16px)` + title + count pill)
//!    with 2-line session cards (active session = lifted white card with 1px `#d0d5dd` border +
//!    left `6px` emerald dot + subline `{relative_time} · {short_model}`)

use crate::{
    app::{QuickAgentApp, SidebarMode},
    assets::QuickIcon,
    kernel::{TaskItem, filter_and_sort_tasks, group_projects},
    theme::{HEADER_HEIGHT, QuickPalette},
};
use gpui::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::Input;

pub fn render_codex_sidebar(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let query = app.sidebar_search_state.read(cx).value().to_string();
    let filtered = filter_and_sort_tasks(&app.tasks, &query, app.sidebar_archived);
    let default_ws = app
        .active_workspace
        .as_deref()
        .or(app.default_workspace.as_deref())
        .unwrap_or("");
    let (groups, ungrouped) = group_projects(&app.projects, &filtered, default_ws);
    let chats: Vec<TaskItem> = filtered.iter().filter(|t| t.is_chat()).cloned().collect();
    let mode = app.sidebar_mode;
    let current_id = app.selected_task_id.as_deref();
    let active_ws = app.active_workspace.as_deref();

    let render_session_row = |task: &TaskItem, row_id: String, cx: &mut Context<QuickAgentApp>| {
        let is_active = current_id == Some(task.task_id.as_str());
        let running = task.is_running();
        let time_text = task.relative_time();
        let status_text = task.sub_status();
        let model_tag = task.short_model();
        let sub_right = if !model_tag.is_empty() {
            model_tag
        } else {
            status_text.to_owned()
        };
        let sub_left = if running {
            "进行中".to_owned()
        } else if !time_text.is_empty() {
            time_text.clone()
        } else {
            status_text.to_owned()
        };
        let tid = task.task_id.clone();
        let tid_pin = task.task_id.clone();
        let tid_arch = task.task_id.clone();
        let tid_del = task.task_id.clone();
        let pinned_cur = task.pinned;
        let archived_cur = task.archived;
        let confirming_del = app.confirm_delete_task.as_deref() == Some(task.task_id.as_str());

        div()
            .id(gpui::SharedString::from(row_id))
            .w_full()
            .min_w_0()
            .min_h(px(50.))
            .px(px(12.))
            .py(px(9.))
            .rounded(px(12.))
            .cursor_pointer()
            .bg(if is_active { p.card_bg } else { p.sidebar_bg })
            .border_1()
            .border_color(if is_active {
                p.card_border
            } else {
                p.sidebar_bg
            })
            .hover(move |s| {
                if is_active {
                    s
                } else {
                    s.bg(p.hover_bg).border_color(p.hover_bg)
                }
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_task_from_sidebar(tid.clone(), cx);
            }))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(is_active, |el| {
                        el.child(
                            div()
                                .w(px(6.))
                                .h(px(6.))
                                .flex_none()
                                .rounded_full()
                                .bg(if p.dark { p.brand_mark } else { p.brand }),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(13.5))
                                            .line_height(px(18.))
                                            .font_weight(if is_active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(p.text_primary)
                                            .child(task.display_title()),
                                    )
                                    .when(task.pinned, |el| {
                                        el.child(
                                            div()
                                                .flex_none()
                                                .text_size(px(11.))
                                                .text_color(p.text_muted)
                                                .child("⌃"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .text_size(px(11.5))
                                    .line_height(px(16.))
                                    .text_color(p.text_muted)
                                    .when(is_active || running, |el| {
                                        el.child(
                                            div()
                                                .w(px(5.))
                                                .h(px(5.))
                                                .flex_none()
                                                .rounded_full()
                                                .bg(if p.dark { p.brand_mark } else { p.brand }),
                                        )
                                    })
                                    .child(sub_left)
                                    .when(!running && !time_text.is_empty(), |el| {
                                        el.child("·").child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .child(sub_right),
                                        )
                                    }),
                            ),
                    ),
            )
            .when(is_active, |el| {
                let id_base = task.task_id.clone();
                let tid_rename = task.task_id.clone();
                let title_rename = task.display_title();
                let is_renaming = app.renaming_task_id.as_deref() == Some(task.task_id.as_str());
                el.child(
                    div()
                        .pt(px(4.))
                        .border_t_1()
                        .border_color(p.border_subtle)
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .when(is_renaming, |box_el| {
                            box_el.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .rounded(px(5.))
                                            .border_1()
                                            .border_color(p.card_border)
                                            .bg(p.sidebar_bg)
                                            .px(px(4.))
                                            .child(
                                                Input::new(&app.rename_input_state)
                                                    .bordered(false)
                                                    .appearance(false),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id(gpui::SharedString::from(format!(
                                                "act-ren-ok-{id_base}"
                                            )))
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(4.))
                                            .bg(p.brand)
                                            .text_size(px(10.5))
                                            .text_color(gpui::white())
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.submit_rename_session(cx);
                                            }))
                                            .child("存"),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap(px(5.))
                                .child(
                                    div()
                                        .id(gpui::SharedString::from(format!(
                                            "act-ren-{id_base}"
                                        )))
                                        .px(px(5.))
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .text_size(px(11.))
                                        .text_color(p.text_muted)
                                        .hover(move |s| {
                                            s.bg(p.hover_bg).text_color(p.text_primary)
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.start_rename_session(
                                                tid_rename.clone(),
                                                title_rename.clone(),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child("改名"),
                                )
                                .child(
                                    div()
                                        .id(gpui::SharedString::from(format!("act-pin-{id_base}")))
                                        .px(px(5.))
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .text_size(px(11.))
                                        .text_color(p.text_muted)
                                        .hover(move |s| {
                                            s.bg(p.hover_bg).text_color(p.text_primary)
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.toggle_pin_session(
                                                tid_pin.clone(),
                                                !pinned_cur,
                                                cx,
                                            );
                                        }))
                                        .child(if pinned_cur { "取消置顶" } else { "置顶" }),
                                )
                                .child(
                                    div()
                                        .id(gpui::SharedString::from(format!(
                                            "act-arch-{id_base}"
                                        )))
                                        .px(px(5.))
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .text_size(px(11.))
                                        .text_color(p.text_muted)
                                        .hover(move |s| {
                                            s.bg(p.hover_bg).text_color(p.text_primary)
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.toggle_archive_session(
                                                tid_arch.clone(),
                                                !archived_cur,
                                                cx,
                                            );
                                        }))
                                        .child(if archived_cur { "取消归档" } else { "归档" }),
                                )
                                .child(if confirming_del {
                                    div()
                                        .id(gpui::SharedString::from(format!(
                                            "act-del-ok-{id_base}"
                                        )))
                                        .px(px(5.))
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .bg(p.danger)
                                        .text_size(px(11.))
                                        .text_color(gpui::white())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.delete_session_confirmed(tid_del.clone(), cx);
                                        }))
                                        .child("确认删除")
                                } else {
                                    div()
                                        .id(gpui::SharedString::from(format!("act-del-{id_base}")))
                                        .px(px(5.))
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .text_size(px(11.))
                                        .text_color(p.danger)
                                        .hover(move |s| s.bg(p.danger_bg))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.confirm_delete_task = Some(tid_del.clone());
                                            cx.notify();
                                        }))
                                        .child("删除")
                                }),
                        ),
                )
            })
    };

    // Build project tree rows sequentially so `cx.listener` borrows cleanly
    let mut tree_children = Vec::new();
    let q_lower = query.trim().to_lowercase();
    if mode == SidebarMode::Code {
        for (g_idx, group) in groups.iter().enumerate() {
            if !q_lower.is_empty()
                && group.tasks.is_empty()
                && !group.title.to_lowercase().contains(&q_lower)
            {
                continue;
            }
            let is_closed = app
                .collapsed_projects
                .get(&group.path)
                .copied()
                .unwrap_or(false)
                && q_lower.is_empty();
            let is_active_proj = active_ws == Some(group.path.as_str());
            let toggle_path = group.path.clone();
            let select_path = group.path.clone();
            let task_count = group.tasks.len();

            let mut sub_rows = Vec::new();
            if !is_closed {
                for (t_idx, task) in group.tasks.iter().enumerate() {
                    sub_rows.push(render_session_row(
                        task,
                        format!("proj-{g_idx}-task-{t_idx}-{}", task.task_id),
                        cx,
                    ));
                }
            }

            let folder_color = if is_active_proj {
                p.text_primary
            } else {
                p.text_muted
            };

            tree_children.push(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .mb(px(10.))
                    .child(
                        div()
                            .id(("proj-hdr", g_idx))
                            .w_full()
                            .min_w_0()
                            .min_h(px(34.))
                            .px(px(6.))
                            .rounded(px(8.))
                            .hover(move |s| s.bg(p.hover_bg))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(
                                div()
                                    .id(("proj-toggle", g_idx))
                                    .px(px(2.))
                                    .py(px(3.))
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let entry = this
                                            .collapsed_projects
                                            .entry(toggle_path.clone())
                                            .or_insert(false);
                                        *entry = !*entry;
                                        cx.notify();
                                    }))
                                    .child(
                                        if is_closed {
                                            QuickIcon::SidebarChevronRight
                                        } else {
                                            QuickIcon::SidebarChevronDown
                                        }
                                        .svg(12., p.text_muted),
                                    )
                                    .child(QuickIcon::SidebarFolder.svg(16., folder_color)),
                            )
                            .child(
                                div()
                                    .id(("proj-select", g_idx))
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .px(px(2.))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.select_workspace(select_path.clone(), cx);
                                    }))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(13.))
                                            .font_weight(if is_active_proj {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(p.text_primary)
                                            .child(group.title.clone()),
                                    )
                                    .when(task_count > 0, |el| {
                                        el.child(
                                            div()
                                                .flex_none()
                                                .px(px(7.))
                                                .py(px(1.))
                                                .rounded_full()
                                                .bg(p.count_badge_bg)
                                                .text_size(px(11.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(p.text_muted)
                                                .child(task_count.to_string()),
                                        )
                                    }),
                            )
                            .when(is_active_proj, |row| {
                                let mp = group.path.clone();
                                let mt = group.title.clone();
                                let np = group.path.clone();
                                let nt = group.title.clone();
                                row.child(
                                    div()
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .id(("proj-mem", g_idx))
                                                .px(px(5.))
                                                .py(px(1.))
                                                .rounded(px(4.))
                                                .text_size(px(10.5))
                                                .text_color(p.text_muted)
                                                .hover(move |s| {
                                                    s.bg(p.card_bg).text_color(p.sprout_strong)
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.open_memory_modal(
                                                        mp.clone(),
                                                        mt.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child("记忆"),
                                        )
                                        .child(
                                            div()
                                                .id(("proj-notes", g_idx))
                                                .px(px(5.))
                                                .py(px(1.))
                                                .rounded(px(4.))
                                                .text_size(px(10.5))
                                                .text_color(p.text_muted)
                                                .hover(move |s| {
                                                    s.bg(p.card_bg).text_color(p.sprout_strong)
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.open_notes_modal(
                                                            np.clone(),
                                                            nt.clone(),
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                ))
                                                .child("备注"),
                                        )
                                        .child({
                                            let rp = group.path.clone();
                                            let rt = group.title.clone();
                                            div()
                                                .id(("proj-ren", g_idx))
                                                .px(px(4.))
                                                .py(px(1.))
                                                .rounded(px(4.))
                                                .text_size(px(10.5))
                                                .text_color(p.text_muted)
                                                .hover(move |s| {
                                                    s.bg(p.card_bg).text_color(p.text_primary)
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.start_rename_project(
                                                            rp.clone(),
                                                            rt.clone(),
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                ))
                                                .child("改名")
                                        })
                                        .child({
                                            let dp = group.path.clone();
                                            div()
                                                .id(("proj-rm", g_idx))
                                                .px(px(4.))
                                                .py(px(1.))
                                                .rounded(px(4.))
                                                .text_size(px(10.5))
                                                .text_color(p.danger)
                                                .hover(move |s| s.bg(p.danger_bg))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.remove_project_action(dp.clone(), cx);
                                                }))
                                                .child("×")
                                        }),
                                )
                            })
                            .when(
                                app.renaming_project_path.as_deref() == Some(group.path.as_str()),
                                |row| {
                                    row.child(
                                        div()
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .w(px(100.))
                                                    .rounded(px(5.))
                                                    .border_1()
                                                    .border_color(p.card_border)
                                                    .bg(p.card_bg)
                                                    .px(px(4.))
                                                    .child(
                                                        Input::new(&app.rename_input_state)
                                                            .bordered(false)
                                                            .appearance(false),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id(("proj-ren-ok", g_idx))
                                                    .px(px(5.))
                                                    .py(px(1.))
                                                    .rounded(px(4.))
                                                    .bg(p.brand)
                                                    .text_size(px(10.5))
                                                    .text_color(gpui::white())
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.submit_rename_project(cx);
                                                    }))
                                                    .child("存"),
                                            ),
                                    )
                                },
                            ),
                    )
                    .when(!sub_rows.is_empty(), |el| {
                        el.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .mt(px(4.))
                                .mb(px(6.))
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .children(sub_rows),
                        )
                    })
                    .into_any_element(),
            );
        }

        if !ungrouped.is_empty() {
            tree_children.push(
                div()
                    .px(px(6.))
                    .pt(px(8.))
                    .pb(px(4.))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_muted)
                    .child("未分组")
                    .into_any_element(),
            );
            for (u_idx, task) in ungrouped.iter().enumerate() {
                tree_children.push(
                    render_session_row(task, format!("ungrouped-{u_idx}-{}", task.task_id), cx)
                        .into_any_element(),
                );
            }
        }

        if tree_children.is_empty() {
            let msg = if !q_lower.is_empty() {
                "没有匹配的会话"
            } else if app.sidebar_archived {
                "暂无归档会话"
            } else {
                "添加项目，开始代码会话"
            };
            tree_children.push(
                div()
                    .px(px(8.))
                    .py(px(14.))
                    .text_size(px(12.))
                    .text_color(p.text_muted)
                    .child(msg)
                    .into_any_element(),
            );
        }
    } else if chats.is_empty() {
        let msg = if !q_lower.is_empty() {
            "没有匹配的聊天"
        } else if app.sidebar_archived {
            "暂无归档聊天"
        } else {
            "暂无聊天"
        };
        tree_children.push(
            div()
                .px(px(8.))
                .py(px(14.))
                .text_size(px(12.))
                .text_color(p.text_muted)
                .child(msg)
                .into_any_element(),
        );
    } else {
        for (c_idx, task) in chats.iter().enumerate() {
            tree_children.push(
                render_session_row(task, format!("chat-{c_idx}-{}", task.task_id), cx)
                    .into_any_element(),
            );
        }
    }

    let icon_btn = move |id: &'static str, icon: QuickIcon, size_px: f32| {
        div()
            .id(id)
            .w(px(28.))
            .h(px(28.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(p.hover_bg))
            .child(icon.svg(size_px, p.text_muted))
    };

    let mode_btn = move |id: &'static str, active: bool, icon: QuickIcon, label: &'static str| {
        let fg = if active { p.text_primary } else { p.text_muted };
        div()
            .id(id)
            .h(px(28.))
            .px(px(9.))
            .rounded(px(8.))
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
            .gap(px(4.))
            .text_size(px(12.))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(fg)
            .child(icon.svg(14., fg))
            .child(label)
    };

    let section_title = format!(
        "{}{}",
        if mode == SidebarMode::Code {
            "工作区"
        } else {
            "最近聊天"
        },
        if app.sidebar_archived {
            " · 已归档"
        } else {
            ""
        }
    );

    div()
        .w(px(app.sidebar_width))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .bg(p.sidebar_bg)
        .border_r_1()
        .border_color(p.border_subtle)
        .overflow_hidden()
        .child(
            // 1. 48px Header: BrandMark(26px) + QuickAgent + Search/Collapse icons
            div()
                .h(px(HEADER_HEIGHT))
                .flex_none()
                .pl(px(14.))
                .pr(px(12.))
                .border_b_1()
                .border_color(p.border_subtle)
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(QuickIcon::BrandMark.svg(26., p.brand_mark))
                        .child(
                            div()
                                .text_size(px(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("QuickAgent"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            icon_btn("sb-search-btn", QuickIcon::SidebarSearch, 16.).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.sidebar_search_open = !this.sidebar_search_open;
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            icon_btn("sb-collapse-btn", QuickIcon::SidebarCollapse, 16.).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.sidebar_collapsed = true;
                                    cx.notify();
                                }),
                            ),
                        ),
                ),
        )
        .child(
            // 2. actionStack: soft-emerald "+ 新会话" (flex: 1) + segmented "代码 | 聊天"
            div()
                .flex_none()
                .pt(px(10.))
                .pb(px(6.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .id("sb-new-chat-btn")
                        .flex_1()
                        .min_w_0()
                        .h(px(34.))
                        .px(px(10.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(p.accent_border)
                        .bg(p.sprout_soft)
                        .hover(move |s| s.bg(p.active_hover))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.sprout_strong)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.start_new_hero_session(cx);
                        }))
                        .child(QuickIcon::SidebarPlus.svg(14., p.sprout_strong))
                        .child(if mode == SidebarMode::Chat {
                            "新聊天"
                        } else {
                            "新会话"
                        }),
                )
                .child(
                    div()
                        .flex_none()
                        .p(px(2.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(p.border_subtle)
                        .bg(p.pill_track_bg)
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .child(
                            mode_btn(
                                "sb-mode-code",
                                mode == SidebarMode::Code,
                                QuickIcon::SidebarCode,
                                "代码",
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar_mode = SidebarMode::Code;
                                cx.notify();
                            })),
                        )
                        .child(
                            mode_btn(
                                "sb-mode-chat",
                                mode == SidebarMode::Chat,
                                QuickIcon::SidebarChat,
                                "聊天",
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar_mode = SidebarMode::Chat;
                                cx.notify();
                            })),
                        ),
                ),
        )
        .when(app.sidebar_search_open, |el| {
            el.child(
                div().flex_none().px(px(12.)).pt(px(2.)).pb(px(8.)).child(
                    div()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(p.card_border)
                        .bg(p.card_bg)
                        .px(px(4.))
                        .child(
                            Input::new(&app.sidebar_search_state)
                                .bordered(false)
                                .appearance(false),
                        ),
                ),
            )
        })
        .child(
            // 4. Scrollable Workspace / Sessions list
            div()
                .id("sidebar-scroll-area")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(8.))
                .pb(px(20.))
                .flex()
                .flex_col()
                .child(
                    div()
                        .pt(px(12.))
                        .pb(px(6.))
                        .px(px(4.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_muted)
                                .child(section_title),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .id("sb-archive-toggle")
                                        .w(px(24.))
                                        .h(px(24.))
                                        .rounded(px(4.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(if app.sidebar_archived {
                                            p.active_pill
                                        } else {
                                            p.sidebar_bg
                                        })
                                        .hover(move |s| s.bg(p.hover_bg))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.sidebar_archived = !this.sidebar_archived;
                                            cx.notify();
                                        }))
                                        .child(QuickIcon::SidebarArchive.svg(
                                            14.,
                                            if app.sidebar_archived {
                                                p.brand
                                            } else {
                                                p.text_muted
                                            },
                                        )),
                                )
                                .when(mode == SidebarMode::Code, |row| {
                                    row.child(
                                        div()
                                            .id("sb-add-project")
                                            .w(px(24.))
                                            .h(px(24.))
                                            .rounded(px(4.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(p.hover_bg))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.workspace_modal_open = true;
                                                cx.notify();
                                            }))
                                            .child(QuickIcon::SidebarPlus.svg(14., p.text_muted)),
                                    )
                                }),
                        ),
                )
                .children(tree_children),
        )
}
