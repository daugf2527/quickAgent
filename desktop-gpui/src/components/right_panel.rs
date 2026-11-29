//! 1:1 GPUI translation of `frontend/src/components/CodexRightPanel.tsx` + `CodexRightPanel.module.css`
//! + `FilePreviewPane.tsx` + `ChangesCard.tsx`.
//!
//! Strictly 2 modes matching React (`预览 | 变更`), default closed (`right_panel_open = false`):
//! - `48px` header: `[FolderIcon + projectName]` | `[预览 | 变更]` | `[×]`
//! - `预览` mode (`FilePreviewPane`): open-file tabs bar + Tree-sitter editor wired to `/workspace-doc`
//! - `变更` mode (`ChangesCard`): collapsible `各轮改动累计` with `+added / -deleted` badges,
//!   per-turn `撤销本轮` (2-step inline confirm), and inline native colored Diff preview!

use crate::{
    app::{QuickAgentApp, RightPanelMode},
    assets::QuickIcon,
    kernel::{
        DiffLineKind, compute_diff_render_lines, extract_turn_changes, find_preview_module,
        workspace_basename,
    },
    theme::{HEADER_HEIGHT, QuickPalette},
};
use gpui::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, img, prelude::FluentBuilder as _, px,
};
use gpui_component::input::Input;

pub fn render_codex_right_panel(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let ws = app
        .active_task()
        .and_then(|t| t.workspace.as_deref())
        .or(app.active_workspace.as_deref())
        .unwrap_or("");
    let project_name = if ws.is_empty() {
        "工作区".to_owned()
    } else {
        workspace_basename(ws)
    };
    let mode = app.right_panel_mode;
    let summaries = extract_turn_changes(&app.events);
    let total_added: usize = summaries
        .iter()
        .flat_map(|s| s.files.iter())
        .filter(|f| !f.reverted)
        .map(|f| f.added)
        .sum();
    let total_deleted: usize = summaries
        .iter()
        .flat_map(|s| s.files.iter())
        .filter(|f| !f.reverted)
        .map(|f| f.deleted)
        .sum();

    let mode_btn = move |id: &'static str, active: bool, label: &'static str| {
        div()
            .id(id)
            .h(px(24.))
            .px(px(10.))
            .rounded(px(6.))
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
            .text_size(px(11.5))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(if active { p.text_primary } else { p.text_muted })
            .child(label)
    };

    div()
        .w(px(app.right_panel_width))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .bg(p.panel_bg)
        .border_l_1()
        .border_color(p.border_subtle)
        .overflow_hidden()
        .child(
            // 48px Header matching CodexRightPanel.tsx identically
            div()
                .h(px(HEADER_HEIGHT))
                .flex_none()
                .px(px(14.))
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
                        .gap(px(8.))
                        .child(QuickIcon::PanelFolder.svg(15., p.text_muted))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(project_name),
                        ),
                )
                .child(
                    // Strictly 2 segmented modes: `预览 | 变更`
                    div()
                        .flex_none()
                        .p(px(2.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(p.border_subtle)
                        .bg(p.pill_track_bg)
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .child(
                            mode_btn("rp-mode-preview", mode == RightPanelMode::Preview, "预览")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.right_panel_mode = RightPanelMode::Preview;
                                    cx.notify();
                                })),
                        )
                        .child(
                            mode_btn("rp-mode-changes", mode == RightPanelMode::Changes, "变更")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.right_panel_mode = RightPanelMode::Changes;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .id("rp-close-btn")
                        .w(px(28.))
                        .h(px(28.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.hover_bg))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.right_panel_open = false;
                            cx.notify();
                        }))
                        .child(QuickIcon::PanelClose.svg(14., p.text_muted)),
                ),
        )
        .child(match mode {
            RightPanelMode::Preview => render_preview_pane(app, p, cx).into_any_element(),
            RightPanelMode::Changes => {
                render_changes_pane(app, p, &summaries, total_added, total_deleted, cx)
                    .into_any_element()
            }
        })
}

fn render_preview_pane(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let active_path = app
        .active_preview_path
        .as_deref()
        .or_else(|| app.active_doc.as_ref().map(|d| d.path.as_str()));
    let has_doc = app.active_doc.is_some();
    let plugin_match = active_path
        .and_then(|path| find_preview_module(path, &app.plugins_inventory.packages));
    let active_web_host = if app.preview_use_web_plugin {
        app.preview_web_plugin_key
            .as_ref()
            .and_then(|k| app.web_hosts.get(k))
    } else {
        None
    };

    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .when(!app.open_preview_files.is_empty(), |el| {
            el.child(
                div()
                    .flex_none()
                    .px(px(8.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(p.border_subtle)
                    .flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .children(app.open_preview_files.iter().enumerate().map(|(i, path)| {
                        let is_active = active_path == Some(path.as_str());
                        let label = path.rsplit('/').next().unwrap_or(path).to_owned();
                        let p_open = path.clone();
                        let p_close = path.clone();
                        div()
                            .id(("preview-tab", i))
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(if is_active {
                                p.card_border
                            } else {
                                p.panel_bg
                            })
                            .bg(if is_active { p.card_bg } else { p.panel_bg })
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .id(("preview-tab-sel", i))
                                    .text_size(px(11.5))
                                    .font_weight(if is_active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if is_active {
                                        p.text_primary
                                    } else {
                                        p.text_muted
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_doc_in_editor(p_open.clone(), window, cx);
                                    }))
                                    .child(label),
                            )
                            .child(
                                div()
                                    .id(("preview-tab-x", i))
                                    .text_size(px(10.))
                                    .text_color(p.text_muted)
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.close_preview_tab(&p_close, cx);
                                    }))
                                    .child("×"),
                            )
                    })),
            )
        })
        .when(active_path.is_some(), |el| {
            let toggle_path = active_path.unwrap_or("").to_owned();
            let in_web = app.preview_use_web_plugin && plugin_match.is_some();
            el.child(
                div()
                    .flex_none()
                    .px(px(12.))
                    .py(px(6.))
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
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(p.text_muted)
                            .child(if in_web {
                                format!(
                                    "Web 插件 · {}",
                                    active_path.unwrap_or("")
                                )
                            } else {
                                app.doc_status.clone()
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .when(plugin_match.is_some(), |row| {
                                let tp = toggle_path.clone();
                                row.child(
                                    div()
                                        .p(px(2.))
                                        .rounded(px(7.))
                                        .border_1()
                                        .border_color(p.border_subtle)
                                        .bg(p.pill_track_bg)
                                        .flex()
                                        .items_center()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .id("rp-preview-src")
                                                .px(px(7.))
                                                .py(px(2.))
                                                .rounded(px(5.))
                                                .bg(if !in_web {
                                                    p.pill_active_bg
                                                } else {
                                                    p.pill_track_bg
                                                })
                                                .text_size(px(11.))
                                                .text_color(if !in_web {
                                                    p.text_primary
                                                } else {
                                                    p.text_muted
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.preview_use_web_plugin = false;
                                                    cx.notify();
                                                }))
                                                .child("源码"),
                                        )
                                        .child(
                                            div()
                                                .id("rp-preview-web")
                                                .px(px(7.))
                                                .py(px(2.))
                                                .rounded(px(5.))
                                                .bg(if in_web {
                                                    p.pill_active_bg
                                                } else {
                                                    p.pill_track_bg
                                                })
                                                .text_size(px(11.))
                                                .font_weight(if in_web {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::NORMAL
                                                })
                                                .text_color(if in_web {
                                                    p.sprout_strong
                                                } else {
                                                    p.text_muted
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.open_preview_web_plugin(&tp, window, cx);
                                                }))
                                                .child("插件预览"),
                                        ),
                                )
                            })
                            .when(
                                !in_web && app.active_doc.as_ref().is_some_and(|d| d.editable),
                                |row| {
                                    row.child(
                                        div()
                                            .id("rp-doc-save")
                                            .px(px(10.))
                                            .py(px(3.))
                                            .rounded(px(6.))
                                            .bg(p.brand)
                                            .hover(move |s| s.bg(p.brand_hover))
                                            .text_color(gpui::white())
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_active_doc(false, cx);
                                            }))
                                            .child("增量保存"),
                                    )
                                },
                            ),
                    ),
            )
        })
        .when(!app.preview_use_web_plugin, |el| {
            el.when_some(app.doc_error.clone(), |el, err| {
                let conflict = app.doc_conflict;
                let reload_path = app.active_doc.as_ref().map(|d| d.path.clone());
                el.child(
                    div()
                        .flex_none()
                        .px(px(12.))
                        .py(px(7.))
                        .bg(if conflict { p.amber_bg } else { p.danger_bg })
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(11.5))
                                .text_color(if conflict { p.amber } else { p.danger })
                                .child(err),
                        )
                        .when(conflict, |row| {
                            row.child(
                                div()
                                    .flex()
                                    .gap(px(4.))
                                    .when_some(reload_path, |r, rp| {
                                        r.child(
                                            div()
                                                .id("rp-doc-reload")
                                                .px(px(8.))
                                                .py(px(2.))
                                                .rounded(px(5.))
                                                .bg(p.card_bg)
                                                .text_size(px(11.))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.open_doc_in_editor(
                                                        rp.clone(),
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child("重载"),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("rp-doc-force")
                                            .px(px(8.))
                                            .py(px(2.))
                                            .rounded(px(5.))
                                            .bg(p.danger)
                                            .text_color(gpui::white())
                                            .text_size(px(11.))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_active_doc(true, cx);
                                            }))
                                            .child("强制覆盖"),
                                    ),
                            )
                        }),
                )
            })
        })
        .child(if let Some(host) = active_web_host {
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(host.webview.clone())
                .into_any_element()
        } else if let Some(img_path) = app.active_preview_image.clone() {
            div()
                .id("rp-image-preview-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(16.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .child(
                    div()
                        .id("rp-image-zoom")
                        .cursor_pointer()
                        .on_click(cx.listener({
                            let p_zoom = img_path.clone();
                            move |this, _, _, cx| {
                                this.lightbox_image = Some(p_zoom.clone());
                                cx.notify();
                            }
                        }))
                        .child(
                            img(img_path.clone())
                                .max_w_full()
                                .max_h(px(540.))
                                .rounded(px(8.)),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.text_muted)
                        .child(img_path.to_string_lossy().into_owned()),
                )
                .into_any_element()
        } else if has_doc {
            div()
                .flex_1()
                .min_h_0()
                .p(px(4.))
                .child(Input::new(&app.editor_state).h_full().bordered(false))
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .px(px(24.))
                .child(QuickIcon::HeaderDoc.svg(22., p.text_muted))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(p.text_muted)
                        .child("点击对话中的文件链接或变更记录以在此预览和编辑"),
                )
                .into_any_element()
        })
}

fn render_changes_pane(
    app: &QuickAgentApp,
    p: QuickPalette,
    summaries: &[crate::kernel::TurnChangeSummary],
    added: usize,
    deleted: usize,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let expanded = app.changes_expanded;
    let running = app.active_task().is_some_and(|t| t.is_running());

    div()
        .id("rp-changes-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(16.))
        .pt(px(14.))
        .pb(px(24.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(
            div()
                .id("rp-changes-header")
                .w_full()
                .px(px(4.))
                .py(px(6.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |s| s.bg(p.hover_bg))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.changes_expanded = !this.changes_expanded;
                    cx.notify();
                }))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            if expanded {
                                QuickIcon::SidebarChevronDown
                            } else {
                                QuickIcon::SidebarChevronRight
                            }
                            .svg(12., p.text_muted),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("各轮改动累计"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .px(px(6.))
                                .py(px(1.))
                                .rounded(px(4.))
                                .bg(p.diff_add_bg)
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.diff_add)
                                .child(format!("+{added}")),
                        )
                        .child(
                            div()
                                .px(px(6.))
                                .py(px(1.))
                                .rounded(px(4.))
                                .bg(p.diff_del_bg)
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.diff_del)
                                .child(format!("-{deleted}")),
                        ),
                ),
        )
        .when(expanded, |el| {
            if summaries.is_empty() {
                el.child(
                    div()
                        .py(px(36.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(8.))
                        .child(QuickIcon::HeaderDoc.svg(22., p.text_muted))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(p.text_muted)
                                .child("尚未记录到文件变更"),
                        ),
                )
            } else {
                let mut turn_els = Vec::new();
                for (ti, s) in summaries.iter().enumerate() {
                    let turn_no = s.turn;
                    let confirming = app.confirm_undo_turn == Some(turn_no);
                    let mut file_rows = Vec::new();
                    for (fi, f) in s.files.iter().enumerate() {
                        let fp_diff = f.path.clone();
                        let fp_open = f.path.clone();
                        let short = f.path.rsplit('/').next().unwrap_or(&f.path).to_owned();
                        let is_selected_diff = app
                            .active_diff
                            .as_ref()
                            .is_some_and(|d| d.path == f.path);

                        file_rows.push(
                            div()
                                .id(("chg-file", ti * 1000 + fi))
                                .px(px(10.))
                                .py(px(7.))
                                .rounded(px(8.))
                                .bg(p.card_bg)
                                .border_1()
                                .border_color(if is_selected_diff {
                                    p.accent_border
                                } else {
                                    p.border_subtle
                                })
                                .hover(move |st| st.border_color(p.card_border))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .id(("chg-file-diff", ti * 1000 + fi))
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .cursor_pointer()
                                        .text_size(px(12.5))
                                        .text_color(if f.reverted {
                                            p.text_muted
                                        } else {
                                            p.text_primary
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_change_diff(turn_no, fp_diff.clone(), cx);
                                        }))
                                        .child(short),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .text_size(px(11.))
                                        .child(
                                            div()
                                                .text_color(p.diff_add)
                                                .child(format!("+{}", f.added)),
                                        )
                                        .child(
                                            div()
                                                .text_color(p.diff_del)
                                                .child(format!("-{}", f.deleted)),
                                        )
                                        .child(
                                            div()
                                                .id(("chg-file-edit", ti * 1000 + fi))
                                                .px(px(5.))
                                                .py(px(1.))
                                                .rounded(px(4.))
                                                .bg(p.pill_track_bg)
                                                .text_color(p.file_link)
                                                .cursor_pointer()
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.open_doc_in_editor(
                                                            fp_open.clone(),
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                ))
                                                .child("编辑"),
                                        ),
                                ),
                        );
                    }
                    turn_els.push(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .text_size(px(11.5))
                                            .text_color(p.text_muted)
                                            .child(format!("第 {turn_no} 轮"))
                                            .child(format!("· {} 个文件", s.files.len())),
                                    )
                                    .when(!running, |row| {
                                        if confirming {
                                            row.child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .child(
                                                        div()
                                                            .id(("undo-cancel", ti))
                                                            .px(px(6.))
                                                            .py(px(2.))
                                                            .rounded(px(5.))
                                                            .bg(p.pill_track_bg)
                                                            .text_size(px(11.))
                                                            .text_color(p.text_secondary)
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.confirm_undo_turn = None;
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child("取消"),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(("undo-confirm", ti))
                                                            .px(px(7.))
                                                            .py(px(2.))
                                                            .rounded(px(5.))
                                                            .bg(p.danger)
                                                            .text_size(px(11.))
                                                            .text_color(gpui::white())
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.undo_turn_changes(
                                                                        turn_no, cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child("确认撤销"),
                                                    ),
                                            )
                                        } else {
                                            row.child(
                                                div()
                                                    .id(("undo-ask", ti))
                                                    .px(px(7.))
                                                    .py(px(2.))
                                                    .rounded(px(5.))
                                                    .text_size(px(11.))
                                                    .text_color(p.text_muted)
                                                    .cursor_pointer()
                                                    .hover(move |st| {
                                                        st.bg(p.hover_bg)
                                                            .text_color(p.text_primary)
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.confirm_undo_turn = Some(turn_no);
                                                        cx.notify();
                                                    }))
                                                    .child("撤销本轮"),
                                            )
                                        }
                                    }),
                            )
                            .children(file_rows),
                    );
                }
                el.children(turn_els)
            }
        })
        // Inline colored Diff Viewer card when a changed file is clicked
        .when_some(app.active_diff.clone(), |el, diff| {
            let diff_lines = compute_diff_render_lines(
                &diff.old_text,
                diff.new_text.as_deref().unwrap_or(""),
            );
            el.child(
                div()
                    .mt(px(4.))
                    .rounded(px(10.))
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(p.card_border)
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px(px(10.))
                            .py(px(6.))
                            .border_b_1()
                            .border_color(p.border_subtle)
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child(format!("Diff · {}", diff.path)),
                            )
                            .child(
                                div()
                                    .id("rp-diff-close")
                                    .px(px(5.))
                                    .text_size(px(12.))
                                    .text_color(p.text_muted)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.active_diff = None;
                                        cx.notify();
                                    }))
                                    .child("×"),
                            ),
                    )
                    .child(
                        div()
                            .id("rp-diff-lines")
                            .max_h(px(340.))
                            .overflow_y_scroll()
                            .py(px(4.))
                            .flex()
                            .flex_col()
                            .children(diff_lines.into_iter().take(200).map(|dl| {
                                let (bg, fg, prefix) = match dl.kind {
                                    DiffLineKind::Added => (p.diff_add_bg, p.diff_add, "+"),
                                    DiffLineKind::Deleted => (p.diff_del_bg, p.diff_del, "-"),
                                    DiffLineKind::Context => (p.card_bg, p.text_secondary, " "),
                                };
                                let line_no = dl
                                    .new_no
                                    .or(dl.old_no)
                                    .map(|n| format!("{n:>4}"))
                                    .unwrap_or_else(|| "    ".to_owned());
                                div()
                                    .w_full()
                                    .px(px(8.))
                                    .py(px(1.))
                                    .bg(bg)
                                    .flex()
                                    .gap(px(6.))
                                    .text_size(px(11.5))
                                    .line_height(px(17.))
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_color(p.text_muted)
                                            .child(line_no),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(fg)
                                            .child(prefix),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_color(fg)
                                            .child(dl.text),
                                    )
                            })),
                    ),
            )
        })
        // RequestContextPanel debug inspector (`RequestContextPanel.tsx` parity)
        .child(
            div()
                .mt(px(8.))
                .pt(px(10.))
                .border_t_1()
                .border_color(p.border_subtle)
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("请求上下文快照 (Debug)"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .id("rp-ctx-toggle")
                                        .px(px(8.))
                                        .py(px(2.))
                                        .rounded(px(999.))
                                        .bg(if app.context_debug_enabled {
                                            p.active_pill
                                        } else {
                                            p.pill_track_bg
                                        })
                                        .text_size(px(11.))
                                        .text_color(if app.context_debug_enabled {
                                            p.sprout_strong
                                        } else {
                                            p.text_muted
                                        })
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_context_debug_action(cx);
                                        }))
                                        .child(if app.context_debug_enabled {
                                            "记录中"
                                        } else {
                                            "已关闭"
                                        }),
                                )
                                .child(
                                    div()
                                        .id("rp-ctx-refresh")
                                        .px(px(7.))
                                        .py(px(2.))
                                        .rounded(px(5.))
                                        .bg(p.pill_track_bg)
                                        .text_size(px(11.))
                                        .text_color(p.text_secondary)
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.refresh_request_contexts_action(cx);
                                        }))
                                        .child("刷新"),
                                ),
                        ),
                )
                .when(!app.request_contexts.is_empty(), |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .children(app.request_contexts.iter().take(12).enumerate().map(
                                |(ri, meta)| {
                                    let req_id = meta.id;
                                    let is_sel = app.selected_request_ctx_id == Some(req_id);
                                    div()
                                        .id(("rp-ctx-row", ri))
                                        .px(px(8.))
                                        .py(px(5.))
                                        .rounded(px(6.))
                                        .bg(if is_sel { p.active_pill } else { p.card_bg })
                                        .border_1()
                                        .border_color(if is_sel {
                                            p.accent_border
                                        } else {
                                            p.border_subtle
                                        })
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.load_request_context_detail(req_id, cx);
                                        }))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .text_size(px(11.))
                                        .child(
                                            div()
                                                .text_color(p.text_primary)
                                                .child(format!("#{} · {}", meta.id, meta.model)),
                                        )
                                        .child(
                                            div()
                                                .text_color(p.text_muted)
                                                .child(format!(
                                                    "{} msgs · {} tok",
                                                    meta.message_count, meta.estimated_tokens
                                                )),
                                        )
                                },
                            )),
                    )
                })
                .when(!app.request_context_detail.is_empty(), |el| {
                    el.child(
                        div()
                            .id("rp-ctx-json")
                            .max_h(px(220.))
                            .overflow_y_scroll()
                            .p(px(8.))
                            .rounded(px(8.))
                            .bg(p.card_bg)
                            .border_1()
                            .border_color(p.border_subtle)
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(p.text_secondary)
                            .child(
                                app.request_context_detail
                                    .chars()
                                    .take(4000)
                                    .collect::<String>(),
                            ),
                    )
                }),
        )
}
