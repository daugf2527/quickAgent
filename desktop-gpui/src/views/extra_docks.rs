//! 1:1 GPUI views for Dock tabs 3–6:
//! - Git Workbench (`builtin_plugins/git/page.tsx`): branch, working tree status, commit history, colored git diff
//! - Plugins & Skills (`SkillPagesView.tsx` + `/agent/plugins` + `/agent/skill-packages`)
//! - Office Studio (`OfficeStudioView.tsx`): workspace document catalog
//! - SSH Workbench (`builtin_plugins/ssh/page.tsx`): kernel SSH session overview

use crate::{
    app::{QuickAgentApp, SshRightTab},
    assets::QuickIcon,
    kernel::{build_studio_catalog, workspace_basename},
    theme::{HEADER_HEIGHT, QuickPalette},
};
use gpui::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::Input;

pub fn render_git_workbench(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let ws = app
        .active_workspace
        .as_deref()
        .or(app.default_workspace.as_deref())
        .unwrap_or("");
    let ws_name = if ws.is_empty() {
        "未选择工作区".to_owned()
    } else {
        workspace_basename(ws)
    };
    let snap = &app.git_snapshot;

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
                        .child(QuickIcon::DockGit.svg(16., p.brand))
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(format!("Git · {ws_name}")),
                        )
                        .child(
                            div()
                                .px(px(8.))
                                .py(px(2.))
                                .rounded(px(6.))
                                .bg(p.active_pill)
                                .border_1()
                                .border_color(p.accent_border)
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.sprout_strong)
                                .child(snap.branch.clone()),
                        )
                        .children(
                            snap.branches
                                .iter()
                                .filter(|b| b.as_str() != snap.branch.as_str())
                                .take(4)
                                .enumerate()
                                .map(|(bi, br)| {
                                    let b_clone = br.clone();
                                    div()
                                        .id(("git-br-switch", bi))
                                        .px(px(7.))
                                        .py(px(2.))
                                        .rounded(px(6.))
                                        .bg(p.pill_track_bg)
                                        .hover(move |s| s.bg(p.hover_bg))
                                        .text_size(px(11.))
                                        .text_color(p.text_muted)
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.git_checkout_branch_action(b_clone.clone(), cx);
                                        }))
                                        .child(br.clone())
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .children(app.projects.iter().take(4).enumerate().map(|(pi, proj)| {
                            let is_cur = proj.path == ws;
                            let ppath = proj.path.clone();
                            div()
                                .id(("git-repo-pick", pi))
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .bg(if is_cur { p.active_pill } else { p.pill_track_bg })
                                .border_1()
                                .border_color(if is_cur {
                                    p.accent_border
                                } else {
                                    p.border_subtle
                                })
                                .text_size(px(11.))
                                .text_color(if is_cur {
                                    p.sprout_strong
                                } else {
                                    p.text_muted
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_git_repo(ppath.clone(), cx);
                                }))
                                .child(proj.title.clone())
                        }))
                        .child(
                            div()
                                .id("git-pull-btn")
                                .px(px(9.))
                                .py(px(4.))
                                .rounded(px(7.))
                                .bg(p.pill_track_bg)
                                .hover(move |s| s.bg(p.hover_bg))
                                .text_size(px(12.))
                                .text_color(p.text_primary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.git_pull_action(cx);
                                }))
                                .child("↓ Pull"),
                        )
                        .child(
                            div()
                                .id("git-push-btn")
                                .px(px(9.))
                                .py(px(4.))
                                .rounded(px(7.))
                                .bg(p.active_pill)
                                .border_1()
                                .border_color(p.accent_border)
                                .text_size(px(12.))
                                .text_color(p.sprout_strong)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.git_push_action(cx);
                                }))
                                .child("↑ Push"),
                        )
                        .child(
                            div()
                                .id("git-refresh-btn")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(7.))
                                .bg(p.pill_track_bg)
                                .hover(move |s| s.bg(p.hover_bg))
                                .text_size(px(12.))
                                .text_color(p.text_secondary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.refresh_git_async(cx);
                                }))
                                .child("刷新"),
                        ),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(
                    // Left column: segmented `改动与提交 | 仓库文件树`
                    div()
                        .id("git-left-scroll")
                        .w(px(360.))
                        .h_full()
                        .flex_none()
                        .overflow_y_scroll()
                        .border_r_1()
                        .border_color(p.border_subtle)
                        .bg(p.sidebar_bg)
                        .p(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(
                            div()
                                .p(px(2.))
                                .rounded(px(8.))
                                .bg(p.pill_track_bg)
                                .flex()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .id("git-mode-changes")
                                        .flex_1()
                                        .py(px(4.))
                                        .rounded(px(6.))
                                        .bg(if !app.git_tree_mode {
                                            p.card_bg
                                        } else {
                                            p.pill_track_bg
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(11.5))
                                        .font_weight(if !app.git_tree_mode {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(if !app.git_tree_mode {
                                            p.text_primary
                                        } else {
                                            p.text_muted
                                        })
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.git_tree_mode = false;
                                            cx.notify();
                                        }))
                                        .child("改动与提交"),
                                )
                                .child(
                                    div()
                                        .id("git-mode-tree")
                                        .flex_1()
                                        .py(px(4.))
                                        .rounded(px(6.))
                                        .bg(if app.git_tree_mode {
                                            p.card_bg
                                        } else {
                                            p.pill_track_bg
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(11.5))
                                        .font_weight(if app.git_tree_mode {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(if app.git_tree_mode {
                                            p.text_primary
                                        } else {
                                            p.text_muted
                                        })
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.git_tree_mode = true;
                                            if this.git_repo_files.is_empty() {
                                                this.refresh_git_async(cx);
                                            }
                                            cx.notify();
                                        }))
                                        .child(format!("仓库文件 ({})", app.git_repo_files.len())),
                                ),
                        )
                        .when(app.git_tree_mode, |el| {
                            let filter = app
                                .git_file_filter_state
                                .read(cx)
                                .value()
                                .trim()
                                .to_lowercase();
                            let mut grouped: std::collections::BTreeMap<String, Vec<String>> =
                                std::collections::BTreeMap::new();
                            for rel in &app.git_repo_files {
                                if !filter.is_empty() && !rel.to_lowercase().contains(&filter) {
                                    continue;
                                }
                                let dir_key = rel
                                    .rsplit_once('/')
                                    .map(|(d, _)| d.to_owned())
                                    .unwrap_or_else(|| ".".to_owned());
                                grouped.entry(dir_key).or_default().push(rel.clone());
                            }
                            let mut rows: Vec<gpui::AnyElement> = Vec::new();
                            for (di, (dir_name, files)) in grouped.into_iter().enumerate() {
                                let collapsed = filter.is_empty()
                                    && app.git_collapsed_dirs.contains(&dir_name);
                                let d_toggle = dir_name.clone();
                                rows.push(
                                    div()
                                        .id(("git-dir-hdr", di))
                                        .px(px(6.))
                                        .py(px(3.))
                                        .rounded(px(5.))
                                        .hover(move |s| s.bg(p.hover_bg))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !this.git_collapsed_dirs.remove(&d_toggle) {
                                                this.git_collapsed_dirs.insert(d_toggle.clone());
                                            }
                                            cx.notify();
                                        }))
                                        .flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.text_muted)
                                        .child(if collapsed { "▸" } else { "▾" })
                                        .child(format!(
                                            "{} ({})",
                                            if dir_name == "." {
                                                "根目录"
                                            } else {
                                                dir_name.as_str()
                                            },
                                            files.len()
                                        ))
                                        .into_any_element(),
                                );
                                if !collapsed {
                                    for (fi, rel) in files.into_iter().enumerate() {
                                        let fp = rel.clone();
                                        let fname = rel.rsplit('/').next().unwrap_or(&rel).to_owned();
                                        let active = app.git_selected_file.as_deref()
                                            == Some(rel.as_str());
                                        rows.push(
                                            div()
                                                .id(("git-tree-file", di * 1000 + fi))
                                                .pl(px(18.))
                                                .pr(px(8.))
                                                .py(px(3.))
                                                .rounded(px(6.))
                                                .bg(if active { p.card_bg } else { p.sidebar_bg })
                                                .border_1()
                                                .border_color(if active {
                                                    p.accent_border
                                                } else {
                                                    p.sidebar_bg
                                                })
                                                .hover(move |s| s.bg(p.hover_bg))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.load_repo_file_preview(
                                                        fp.clone(),
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .text_size(px(11.5))
                                                .text_color(if active {
                                                    p.sprout_strong
                                                } else {
                                                    p.text_primary
                                                })
                                                .truncate()
                                                .child(fname)
                                                .into_any_element(),
                                        );
                                    }
                                }
                            }
                            el.child(
                                div()
                                    .rounded(px(7.))
                                    .border_1()
                                    .border_color(p.card_border)
                                    .bg(p.card_bg)
                                    .px(px(6.))
                                    .child(
                                        Input::new(&app.git_file_filter_state)
                                            .bordered(false)
                                            .appearance(false),
                                    ),
                            )
                            .children(rows)
                        })
                        .when(!app.git_tree_mode, |el| {
                            el.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text_muted)
                                            .child(format!("工作区改动（{} 个文件）", snap.status.len())),
                                    )
                                    .when(!snap.status.is_empty(), |r| {
                                        r.child(
                                            div()
                                                .id("git-stage-all")
                                                .px(px(7.))
                                                .py(px(2.))
                                                .rounded(px(5.))
                                                .bg(p.active_pill)
                                                .text_size(px(11.))
                                                .text_color(p.sprout_strong)
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.git_stage_all_action(cx);
                                                }))
                                                .child("全部暂存"),
                                        )
                                    }),
                            )
                            .when(!snap.status.is_empty(), |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .rounded(px(7.))
                                                .border_1()
                                                .border_color(p.card_border)
                                                .bg(p.card_bg)
                                                .px(px(6.))
                                                .child(
                                                    Input::new(&app.git_commit_msg_state)
                                                        .bordered(false)
                                                        .appearance(false),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("git-commit-submit")
                                                .px(px(10.))
                                                .py(px(5.))
                                                .rounded(px(7.))
                                                .bg(p.brand)
                                                .text_size(px(11.5))
                                                .text_color(gpui::white())
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.git_commit_action(window, cx);
                                                }))
                                                .child("提交"),
                                        ),
                                )
                            })
                            .when(snap.status.is_empty(), |box_el| {
                                box_el.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(p.text_muted)
                                        .child("工作区干净，暂无未提交改动"),
                                )
                            })
                            .children(snap.status.iter().enumerate().map(|(i, st)| {
                                let fp = st.path.clone();
                                let fp_stage = st.path.clone();
                                let will_stage = !st.staged || st.unstaged;
                                let active =
                                    app.git_selected_file.as_deref() == Some(st.path.as_str());
                                div()
                                    .id(("git-st-row", i))
                                    .px(px(9.))
                                    .py(px(6.))
                                    .rounded(px(7.))
                                    .cursor_pointer()
                                    .bg(if active { p.card_bg } else { p.sidebar_bg })
                                    .border_1()
                                    .border_color(if active {
                                        p.accent_border
                                    } else {
                                        p.sidebar_bg
                                    })
                                    .hover(move |s| s.bg(p.hover_bg))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.load_git_diff(fp.clone(), cx);
                                    }))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .w(px(22.))
                                            .flex_none()
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if st.code.contains('?') {
                                                p.diff_add
                                            } else if st.code.contains('D') {
                                                p.diff_del
                                            } else {
                                                p.amber
                                            })
                                            .child(st.code.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(12.))
                                            .text_color(p.text_primary)
                                            .child(st.path.clone()),
                                    )
                                    .child(
                                        div()
                                            .id(("git-stage-btn", i))
                                            .px(px(6.))
                                            .py(px(1.))
                                            .rounded(px(5.))
                                            .bg(if will_stage {
                                                p.active_pill
                                            } else {
                                                p.pill_track_bg
                                            })
                                            .text_size(px(10.5))
                                            .text_color(if will_stage {
                                                p.sprout_strong
                                            } else {
                                                p.text_muted
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.git_stage_toggle_action(
                                                    fp_stage.clone(),
                                                    will_stage,
                                                    cx,
                                                );
                                            }))
                                            .child(if will_stage { "暂存" } else { "撤回" }),
                                    )
                            }))
                            .child(
                                div()
                                    .mt(px(8.))
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_muted)
                                    .child(format!("最近提交（{}）", snap.commits.len())),
                            )
                            .children(snap.commits.iter().map(|c| {
                                div()
                                    .p(px(9.))
                                    .rounded(px(8.))
                                    .bg(p.card_bg)
                                    .border_1()
                                    .border_color(p.border_subtle)
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.text_primary)
                                            .truncate()
                                            .child(c.subject.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .text_size(px(11.))
                                            .text_color(p.text_muted)
                                            .child(c.hash.clone())
                                            .child("·")
                                            .child(c.author.clone())
                                            .child("·")
                                            .child(c.relative_time.clone()),
                                    )
                            }))
                        }),
                )
                .child(if app.git_tree_mode && app.git_selected_file.is_some() {
                    // Right column in FileTree mode: Tree-sitter syntax highlighted `CodeView`
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex_none()
                                .px(px(14.))
                                .py(px(7.))
                                .border_b_1()
                                .border_color(p.border_subtle)
                                .bg(p.sidebar_bg)
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_primary)
                                .child(
                                    app.git_selected_file
                                        .clone()
                                        .unwrap_or_default(),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .w_full()
                                .child(
                                    Input::new(&app.git_code_editor_state)
                                        .h_full()
                                        .bordered(false)
                                        .appearance(false),
                                ),
                        )
                        .into_any_element()
                } else {
                    // Right column: Staged/Unstaged toggle + colored git diff viewer
                    let sel_for_unstaged = app.git_selected_file.clone();
                    let sel_for_staged = app.git_selected_file.clone();
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .when_some(app.git_selected_file.clone(), |col, sel_name| {
                            col.child(
                                div()
                                    .flex_none()
                                    .px(px(14.))
                                    .py(px(6.))
                                    .border_b_1()
                                    .border_color(p.border_subtle)
                                    .bg(p.sidebar_bg)
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.text_primary)
                                            .child(sel_name),
                                    )
                                    .child(
                                        div()
                                            .p(px(2.))
                                            .rounded(px(6.))
                                            .bg(p.pill_track_bg)
                                            .flex()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .id("git-diff-unstaged")
                                                    .px(px(8.))
                                                    .py(px(2.))
                                                    .rounded(px(5.))
                                                    .bg(if !app.git_diff_staged {
                                                        p.card_bg
                                                    } else {
                                                        p.pill_track_bg
                                                    })
                                                    .text_size(px(11.))
                                                    .text_color(if !app.git_diff_staged {
                                                        p.text_primary
                                                    } else {
                                                        p.text_muted
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Some(f) = sel_for_unstaged.clone() {
                                                            this.load_git_diff_scoped(f, false, cx);
                                                        }
                                                    }))
                                                    .child("未暂存 Diff"),
                                            )
                                            .child(
                                                div()
                                                    .id("git-diff-staged")
                                                    .px(px(8.))
                                                    .py(px(2.))
                                                    .rounded(px(5.))
                                                    .bg(if app.git_diff_staged {
                                                        p.card_bg
                                                    } else {
                                                        p.pill_track_bg
                                                    })
                                                    .text_size(px(11.))
                                                    .text_color(if app.git_diff_staged {
                                                        p.text_primary
                                                    } else {
                                                        p.text_muted
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Some(f) = sel_for_staged.clone() {
                                                            this.load_git_diff_scoped(f, true, cx);
                                                        }
                                                    }))
                                                    .child("已暂存 Diff"),
                                            ),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .id("git-diff-scroll")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .p(px(16.))
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .when(app.git_diff_text.is_empty(), |el| {
                                    el.items_center().justify_center().child(
                                        div()
                                            .text_size(px(13.))
                                            .text_color(p.text_muted)
                                            .child("点击左侧工作区改动文件查看实时 Git Diff"),
                                    )
                                })
                                .children(app.git_diff_text.lines().take(500).map(|line| {
                                    let (bg, fg) =
                                        if line.starts_with('+') && !line.starts_with("+++") {
                                            (p.diff_add_bg, p.diff_add)
                                        } else if line.starts_with('-') && !line.starts_with("---")
                                        {
                                            (p.diff_del_bg, p.diff_del)
                                        } else if line.starts_with("@@") {
                                            (p.active_pill, p.sprout_strong)
                                        } else {
                                            (p.bg_main, p.text_secondary)
                                        };
                                    div()
                                        .w_full()
                                        .px(px(8.))
                                        .py(px(1.))
                                        .bg(bg)
                                        .text_size(px(12.))
                                        .line_height(px(18.))
                                        .text_color(fg)
                                        .child(line.to_owned())
                                })),
                        )
                        .into_any_element()
                }),
        )
}

pub fn render_plugins_workbench(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let inv = &app.plugins_inventory;

    if let Some(active_key) = app.active_plugin_page_key.as_ref()
        && let Some(host) = app.web_hosts.get(active_key)
    {
        let reload_key = active_key.clone();
        return div()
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
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .id("plugin-page-back")
                                    .px(px(9.))
                                    .py(px(4.))
                                    .rounded(px(7.))
                                    .bg(p.pill_track_bg)
                                    .hover(move |s| s.bg(p.hover_bg))
                                    .text_size(px(12.))
                                    .text_color(p.text_secondary)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.active_plugin_page_key = None;
                                        cx.notify();
                                    }))
                                    .child("← 返回插件清单"),
                            )
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child(host.title.clone()),
                            ),
                    )
                    .child(
                        div()
                            .id("plugin-page-reload")
                            .px(px(9.))
                            .py(px(4.))
                            .rounded(px(7.))
                            .bg(p.pill_track_bg)
                            .hover(move |s| s.bg(p.hover_bg))
                            .text_size(px(12.))
                            .text_color(p.text_secondary)
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(h) = this.web_hosts.get(&reload_key) {
                                    h.reload(cx);
                                }
                            }))
                            .child("重载页面"),
                    ),
            )
            .child(div().flex_1().min_h_0().w_full().child(host.webview.clone()));
    }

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
                        .gap(px(8.))
                        .child(QuickIcon::DockPlugins.svg(16., p.brand))
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("插件工具与技能页面"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .id("plugins-open-daily-report")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(7.))
                                .bg(p.active_pill)
                                .border_1()
                                .border_color(p.accent_border)
                                .hover(move |s| s.bg(p.hover_bg))
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.sprout_strong)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_daily_report_workbench(window, cx);
                                }))
                                .child("工作日报工作台 ↗"),
                        )
                        .child(
                            div()
                                .id("plugins-install-local")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(7.))
                                .bg(p.active_pill)
                                .border_1()
                                .border_color(p.accent_border)
                                .hover(move |s| s.bg(p.hover_bg))
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.sprout_strong)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.install_local_skill_package(cx);
                                }))
                                .child("+ 安装本地插件…"),
                        )
                        .child(
                            div()
                                .id("plugins-remote-toggle")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(7.))
                                .bg(p.pill_track_bg)
                                .hover(move |s| s.bg(p.hover_bg))
                                .text_size(px(12.))
                                .text_color(p.text_secondary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.plugin_remote_bar_open = !this.plugin_remote_bar_open;
                                    cx.notify();
                                }))
                                .child("连接远程插件"),
                        )
                        .child(
                            div()
                                .id("plugins-refresh-btn")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(7.))
                                .bg(p.pill_track_bg)
                                .hover(move |s| s.bg(p.hover_bg))
                                .text_size(px(12.))
                                .text_color(p.text_secondary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.refresh_plugins_async(cx);
                                }))
                                .child("刷新"),
                        ),
                ),
        )
        .when(app.plugin_remote_bar_open, |el| {
            el.child(
                div()
                    .flex_none()
                    .px(px(16.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(p.border_subtle)
                    .bg(p.sidebar_bg)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .rounded(px(7.))
                            .border_1()
                            .border_color(p.card_border)
                            .bg(p.card_bg)
                            .px(px(6.))
                            .child(
                                Input::new(&app.plugin_remote_url_state)
                                    .bordered(false)
                                    .appearance(false),
                            ),
                    )
                    .child(
                        div()
                            .w(px(220.))
                            .rounded(px(7.))
                            .border_1()
                            .border_color(p.card_border)
                            .bg(p.card_bg)
                            .px(px(6.))
                            .child(
                                Input::new(&app.plugin_remote_token_state)
                                    .bordered(false)
                                    .appearance(false),
                            ),
                    )
                    .child(
                        div()
                            .id("plugins-remote-submit")
                            .px(px(12.))
                            .py(px(5.))
                            .rounded(px(7.))
                            .bg(p.brand)
                            .text_size(px(12.))
                            .text_color(gpui::white())
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.connect_remote_plugin_submit(window, cx);
                            }))
                            .child("连接"),
                    ),
            )
        })
        .child(
            div()
                .id("plugins-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(20.))
                .flex()
                .flex_col()
                .gap(px(18.))
                .when(!inv.packages.is_empty(), |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child(format!("技能包与 Web 插件页面（{}）", inv.packages.len())),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(10.))
                                    .children(inv.packages.iter().enumerate().map(|(pi, pk)| {
                                        let html_pages: Vec<_> = pk
                                            .pages
                                            .iter()
                                            .filter(|pg| pg.renderer == "html")
                                            .cloned()
                                            .collect();
                                        let page_btns: Vec<_> = if pk.enabled {
                                            html_pages
                                                .into_iter()
                                                .enumerate()
                                                .map(|(j, pg)| {
                                                    let oid = pk.id.clone();
                                                    let pid = pg.id.clone();
                                                    let title = pg.title.clone();
                                                    div()
                                                        .id(("pl-open-pg", pi * 32 + j))
                                                        .px(px(9.))
                                                        .py(px(3.))
                                                        .rounded(px(6.))
                                                        .bg(p.active_pill)
                                                        .border_1()
                                                        .border_color(p.accent_border)
                                                        .hover(move |s| s.bg(p.hover_bg))
                                                        .text_size(px(11.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(p.sprout_strong)
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.open_plugin_page(
                                                                    oid.clone(),
                                                                    pid.clone(),
                                                                    title.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(format!("打开 {} ↗", pg.title))
                                                })
                                                .collect()
                                        } else {
                                            Vec::new()
                                        };
                                        div()
                                            .w(px(300.))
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
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(6.))
                                                    .child(
                                                        div()
                                                            .text_size(px(13.))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(p.text_primary)
                                                            .child(pk.title.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(6.))
                                                            .py(px(1.))
                                                            .rounded(px(5.))
                                                            .bg(if pk.enabled {
                                                                p.active_pill
                                                            } else {
                                                                p.pill_track_bg
                                                            })
                                                            .text_size(px(10.5))
                                                            .text_color(if pk.enabled {
                                                                p.sprout_strong
                                                            } else {
                                                                p.text_muted
                                                            })
                                                            .child(if pk.enabled {
                                                                "已启用"
                                                            } else {
                                                                "已停用"
                                                            }),
                                                    ),
                                            )
                                            .when(!pk.description.is_empty(), |c| {
                                                c.child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .text_color(p.text_muted)
                                                        .child(pk.description.clone()),
                                                )
                                            })
                                            .when(!page_btns.is_empty(), |c| {
                                                c.child(
                                                    div()
                                                        .pt(px(4.))
                                                        .flex()
                                                        .flex_wrap()
                                                        .gap(px(6.))
                                                        .children(page_btns),
                                                )
                                            })
                                            .child({
                                                let id_toggle = pk.id.clone();
                                                let id_reload = pk.id.clone();
                                                let id_del = pk.id.clone();
                                                let next_en = !pk.enabled;
                                                div()
                                                    .pt(px(6.))
                                                    .mt(px(2.))
                                                    .border_t_1()
                                                    .border_color(p.border_subtle)
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(8.))
                                                    .child(
                                                        div()
                                                            .id(("pl-toggle", pi))
                                                            .text_size(px(11.))
                                                            .text_color(p.text_secondary)
                                                            .hover(move |s| {
                                                                s.text_color(p.sprout_strong)
                                                            })
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.toggle_skill_package_enabled(
                                                                        id_toggle.clone(),
                                                                        next_en,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(if pk.enabled {
                                                                "停用"
                                                            } else {
                                                                "启用"
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(("pl-reload", pi))
                                                            .text_size(px(11.))
                                                            .text_color(p.text_secondary)
                                                            .hover(move |s| {
                                                                s.text_color(p.text_primary)
                                                            })
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.reload_skill_package_action(
                                                                        id_reload.clone(),
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child("重载"),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(("pl-del", pi))
                                                            .text_size(px(11.))
                                                            .text_color(p.danger)
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.remove_skill_package_action(
                                                                        id_del.clone(),
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child("卸载"),
                                                    )
                                            })
                                    })),
                            ),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(format!("已加载插件（{}）", inv.plugins.len())),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(10.))
                                .children(inv.plugins.iter().map(|pl| {
                                    div()
                                        .w(px(280.))
                                        .p(px(12.))
                                        .rounded(px(10.))
                                        .bg(p.card_bg)
                                        .border_1()
                                        .border_color(p.border_subtle)
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_size(px(13.))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(p.text_primary)
                                                        .child(pl.name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .px(px(6.))
                                                        .py(px(1.))
                                                        .rounded(px(5.))
                                                        .bg(p.active_pill)
                                                        .text_size(px(11.))
                                                        .text_color(p.sprout_strong)
                                                        .child(pl.status.clone()),
                                                ),
                                        )
                                        .when(!pl.description.is_empty(), |el| {
                                            el.child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(p.text_muted)
                                                    .child(pl.description.clone()),
                                            )
                                        })
                                })),
                        ),
                )
                .when(!inv.mcp_servers.is_empty(), |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child(format!("MCP 服务器（{}）", inv.mcp_servers.len())),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(10.))
                                    .children(inv.mcp_servers.iter().map(|m| {
                                        div()
                                            .w(px(260.))
                                            .p(px(12.))
                                            .rounded(px(10.))
                                            .bg(p.card_bg)
                                            .border_1()
                                            .border_color(p.border_subtle)
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.))
                                            .child(
                                                div()
                                                    .text_size(px(13.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(p.text_primary)
                                                    .child(m.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(p.text_muted)
                                                    .child(format!(
                                                        "{} · {} 个工具",
                                                        m.transport, m.tool_count
                                                    )),
                                            )
                                    })),
                            ),
                    )
                }),
        )
}

/// 1:1 GPUI port of `OfficeStudioView.tsx` with native `wry` WebView embedding for
/// Markdown / PPT / Word / Excel / PDF / DB Studio Web plugins.
pub fn render_office_studio(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let catalog = build_studio_catalog(&app.plugins_inventory.packages);
    let active_host = app
        .active_office_key
        .as_ref()
        .and_then(|k| app.web_hosts.get(k));

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .bg(p.bg_main)
        .child(
            // 48px Studio header + open module tabs
            div()
                .h(px(HEADER_HEIGHT))
                .flex_none()
                .px(px(14.))
                .border_b_1()
                .border_color(p.border_subtle)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .id("office-hub-btn")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(7.))
                                .bg(if app.active_office_key.is_none() {
                                    p.active_pill
                                } else {
                                    p.pill_track_bg
                                })
                                .border_1()
                                .border_color(if app.active_office_key.is_none() {
                                    p.accent_border
                                } else {
                                    p.border_subtle
                                })
                                .hover(move |s| s.bg(p.hover_bg))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.active_office_key = None;
                                    cx.notify();
                                }))
                                .child(QuickIcon::DockOffice.svg(14., p.brand))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.text_primary)
                                        .child("办公创作台"),
                                ),
                        )
                        .children(app.office_open_keys.iter().enumerate().filter_map(|(i, key)| {
                            let host = app.web_hosts.get(key)?;
                            let is_active =
                                app.active_office_key.as_deref() == Some(key.as_str());
                            let k_sel = key.clone();
                            let k_close = key.clone();
                            Some(
                                div()
                                    .id(("office-tab", i))
                                    .h(px(28.))
                                    .px(px(9.))
                                    .rounded(px(7.))
                                    .bg(if is_active {
                                        p.card_bg
                                    } else {
                                        p.pill_track_bg
                                    })
                                    .border_1()
                                    .border_color(if is_active {
                                        p.accent_border
                                    } else {
                                        p.border_subtle
                                    })
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .id(("office-tab-sel", i))
                                            .text_size(px(12.))
                                            .font_weight(if is_active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(if is_active {
                                                p.text_primary
                                            } else {
                                                p.text_secondary
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.active_office_key = Some(k_sel.clone());
                                                cx.notify();
                                            }))
                                            .child(host.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .id(("office-tab-x", i))
                                            .text_size(px(11.))
                                            .text_color(p.text_muted)
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.close_office_module(&k_close, cx);
                                            }))
                                            .child("×"),
                                    ),
                            )
                        })),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .id("office-file-menu-btn")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(7.))
                                .bg(if app.office_file_menu_open {
                                    p.active_pill
                                } else {
                                    p.pill_track_bg
                                })
                                .border_1()
                                .border_color(if app.office_file_menu_open {
                                    p.accent_border
                                } else {
                                    p.border_subtle
                                })
                                .hover(move |s| s.bg(p.hover_bg))
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if app.office_file_menu_open {
                                    p.sprout_strong
                                } else {
                                    p.text_primary
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.office_file_menu_open = !this.office_file_menu_open;
                                    if this.office_file_menu_open {
                                        this.refresh_office_recent_docs(cx);
                                    }
                                    cx.notify();
                                }))
                                .child("文件 ▾"),
                        )
                        .when_some(app.active_office_key.clone(), |el, rk| {
                            el.child(
                                div()
                                    .id("office-reload-btn")
                                    .px(px(9.))
                                    .py(px(4.))
                                    .rounded(px(7.))
                                    .bg(p.pill_track_bg)
                                    .hover(move |s| s.bg(p.hover_bg))
                                    .text_size(px(11.5))
                                    .text_color(p.text_secondary)
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(h) = this.web_hosts.get(&rk) {
                                            h.reload(cx);
                                        }
                                    }))
                                    .child("重载"),
                            )
                        })
                        .child(
                            div()
                                .id("office-refresh-btn")
                                .px(px(9.))
                                .py(px(4.))
                                .rounded(px(7.))
                                .bg(p.pill_track_bg)
                                .hover(move |s| s.bg(p.hover_bg))
                                .text_size(px(11.5))
                                .text_color(p.text_secondary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.refresh_plugins_async(cx);
                                }))
                                .child("刷新模块"),
                        ),
                ),
        )
        .when(app.office_file_menu_open, |el| {
            el.child(
                div()
                    .flex_none()
                    .px(px(16.))
                    .py(px(12.))
                    .border_b_1()
                    .border_color(p.border_subtle)
                    .bg(p.sidebar_bg)
                    .flex()
                    .flex_col()
                    .gap(px(10.))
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
                                            .id("office-open-local-file")
                                            .px(px(12.))
                                            .py(px(5.))
                                            .rounded(px(7.))
                                            .bg(p.brand)
                                            .hover(move |s| s.bg(p.brand_hover))
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(gpui::white())
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.pick_and_open_local_office_file(window, cx);
                                            }))
                                            .child("打开本地文档 (.md / .docx / .xlsx / .pptx / .pdf)…"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(p.text_muted)
                                            .child(format!(
                                                "工作区最近文档（{}）",
                                                app.office_recent_docs.len()
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .id("office-file-menu-close")
                                    .text_size(px(11.5))
                                    .text_color(p.text_muted)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.office_file_menu_open = false;
                                        cx.notify();
                                    }))
                                    .child("收起 ✕"),
                            ),
                    )
                    .when(!app.office_recent_docs.is_empty(), |box_el| {
                        box_el.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(6.))
                                .children(app.office_recent_docs.iter().take(12).enumerate().map(
                                    |(di, doc)| {
                                        let slot = doc.slot_id.clone();
                                        let url = doc.file_url.clone();
                                        let name = doc.name.clone();
                                        let path_rev = doc.path.clone();
                                        div()
                                            .px(px(9.))
                                            .py(px(5.))
                                            .rounded(px(7.))
                                            .bg(p.card_bg)
                                            .border_1()
                                            .border_color(p.border_subtle)
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .id(("office-recent-open", di))
                                                    .text_size(px(12.))
                                                    .text_color(p.file_link)
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.open_office_doc_by_url(
                                                                &slot,
                                                                &url,
                                                                &name,
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(doc.name.clone()),
                                            )
                                            .when(!path_rev.is_empty(), |row| {
                                                row.child(
                                                    div()
                                                        .id(("office-recent-rev", di))
                                                        .text_size(px(10.5))
                                                        .text_color(p.text_muted)
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.reveal_office_path(
                                                                    path_rev.clone(),
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child("目录"),
                                                )
                                            })
                                    },
                                )),
                        )
                    }),
            )
        })
        .child(if let Some(host) = active_host {
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(host.webview.clone())
                .into_any_element()
        } else {
            div()
                .id("office-hub-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(24.))
                .flex()
                .flex_col()
                .gap(px(18.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(18.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("办公创作台 · 统一插件工作台"),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(p.text_muted)
                                .child("原生 GPUI 宿主按需加载本地 WebView2/WKWebView/WebKitGTK，完整复用 PPT / Word / Markdown / Excel / PDF / DB Web 插件。"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(14.))
                        .children(catalog.into_iter().enumerate().map(|(i, card)| {
                            let badge_color = match card.accent {
                                "ppt" => gpui::rgb(0xd9480f),
                                "word" => gpui::rgb(0x1d4ed8),
                                "markdown" => gpui::rgb(0x0f766e),
                                "excel" => gpui::rgb(0x15803d),
                                "pdf" => gpui::rgb(0xb91c1c),
                                "database" => gpui::rgb(0x7c3aed),
                                _ => p.brand.into(),
                            };
                            let ready = card.ready;
                            let owner = card.owner.clone();
                            let page = card.page.clone();
                            let title = card.title.clone();
                            div()
                                .id(("office-card", i))
                                .w(px(300.))
                                .p(px(16.))
                                .rounded(px(14.))
                                .bg(p.card_bg)
                                .border_1()
                                .border_color(if ready {
                                    p.card_border
                                } else {
                                    p.border_subtle
                                })
                                .when(ready, |el| {
                                    el.cursor_pointer()
                                        .hover(move |s| s.border_color(p.accent_border))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if let (Some(o), Some(pg)) =
                                                (owner.clone(), page.clone())
                                            {
                                                this.open_office_module(
                                                    o,
                                                    pg,
                                                    title.clone(),
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }))
                                })
                                .flex()
                                .flex_col()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .px(px(8.))
                                                .py(px(3.))
                                                .rounded(px(7.))
                                                .bg(badge_color)
                                                .text_color(gpui::white())
                                                .text_size(px(11.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(card.slot_id.to_uppercase()),
                                        )
                                        .child(
                                            div()
                                                .px(px(7.))
                                                .py(px(2.))
                                                .rounded(px(999.))
                                                .bg(if ready {
                                                    p.active_pill
                                                } else {
                                                    p.pill_track_bg
                                                })
                                                .text_size(px(10.5))
                                                .text_color(if ready {
                                                    p.sprout_strong
                                                } else {
                                                    p.text_muted
                                                })
                                                .child(if ready {
                                                    format!("已就绪 · {} 工具", card.tool_count)
                                                } else {
                                                    "未装配".into()
                                                }),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(14.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.text_primary)
                                        .child(card.title),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .line_height(px(18.))
                                        .text_color(p.text_muted)
                                        .child(card.subtitle),
                                )
                                .when(!card.formats.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .flex()
                                            .gap(px(6.))
                                            .children(card.formats.into_iter().map(|fmt| {
                                                div()
                                                    .px(px(6.))
                                                    .py(px(1.))
                                                    .rounded(px(5.))
                                                    .bg(p.pill_track_bg)
                                                    .text_size(px(10.5))
                                                    .text_color(p.text_secondary)
                                                    .child(fmt)
                                            })),
                                    )
                                })
                        })),
                )
                .into_any_element()
        })
}

/// Native GPUI SSH Workbench wired directly to `/agent/ssh/servers/*` (servers CRUD, test, SFTP browser & preview, audit history).
pub fn render_ssh_workbench(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let selected = app
        .ssh_selected_id
        .as_deref()
        .and_then(|id| app.ssh_servers.iter().find(|s| s.id == id));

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
                        .gap(px(8.))
                        .child(QuickIcon::DockSsh.svg(16., p.brand))
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("远程终端与 SFTP (SSH)"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .id("ssh-add-toggle")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(7.))
                                .bg(p.active_pill)
                                .border_1()
                                .border_color(p.accent_border)
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.sprout_strong)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ssh_editing_id = None;
                                    this.ssh_add_form_open = !this.ssh_add_form_open;
                                    cx.notify();
                                }))
                                .child("+ 新增主机"),
                        )
                        .child(
                            div()
                                .id("ssh-refresh-btn")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(7.))
                                .bg(p.pill_track_bg)
                                .hover(move |s| s.bg(p.hover_bg))
                                .text_size(px(12.))
                                .text_color(p.text_secondary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.refresh_ssh_servers_async(cx);
                                }))
                                .child("刷新主机"),
                        ),
                ),
        )
        .when(app.ssh_add_form_open, |el| {
            let is_edit = app.ssh_editing_id.is_some();
            el.child(
                div()
                    .flex_none()
                    .px(px(16.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(p.border_subtle)
                    .bg(p.sidebar_bg)
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .w(px(130.))
                                    .rounded(px(7.))
                                    .border_1()
                                    .border_color(p.card_border)
                                    .bg(p.card_bg)
                                    .px(px(6.))
                                    .child(
                                        Input::new(&app.ssh_name_state)
                                            .bordered(false)
                                            .appearance(false),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(170.))
                                    .rounded(px(7.))
                                    .border_1()
                                    .border_color(p.card_border)
                                    .bg(p.card_bg)
                                    .px(px(6.))
                                    .child(
                                        Input::new(&app.ssh_host_state)
                                            .bordered(false)
                                            .appearance(false),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(66.))
                                    .rounded(px(7.))
                                    .border_1()
                                    .border_color(p.card_border)
                                    .bg(p.card_bg)
                                    .px(px(6.))
                                    .child(
                                        Input::new(&app.ssh_port_state)
                                            .bordered(false)
                                            .appearance(false),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(110.))
                                    .rounded(px(7.))
                                    .border_1()
                                    .border_color(p.card_border)
                                    .bg(p.card_bg)
                                    .px(px(6.))
                                    .child(
                                        Input::new(&app.ssh_user_state)
                                            .bordered(false)
                                            .appearance(false),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(170.))
                                    .rounded(px(7.))
                                    .border_1()
                                    .border_color(p.card_border)
                                    .bg(p.card_bg)
                                    .px(px(6.))
                                    .child(
                                        Input::new(&app.ssh_cred_state)
                                            .bordered(false)
                                            .appearance(false),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(210.))
                                    .rounded(px(7.))
                                    .border_1()
                                    .border_color(p.card_border)
                                    .bg(p.card_bg)
                                    .px(px(6.))
                                    .child(
                                        Input::new(&app.ssh_key_path_state)
                                            .bordered(false)
                                            .appearance(false),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(p.text_muted)
                                            .child("认证:"),
                                    )
                                    .children(["agent", "password", "key_file"].into_iter().enumerate().map(|(ai, a)| {
                                        let active = app.ssh_auth_type == a;
                                        div()
                                            .id(("ssh-auth", ai))
                                            .px(px(7.))
                                            .py(px(2.))
                                            .rounded(px(5.))
                                            .bg(if active { p.active_pill } else { p.card_bg })
                                            .border_1()
                                            .border_color(if active {
                                                p.accent_border
                                            } else {
                                                p.card_border
                                            })
                                            .text_size(px(11.))
                                            .text_color(if active {
                                                p.sprout_strong
                                            } else {
                                                p.text_secondary
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.ssh_auth_type = a.to_owned();
                                                cx.notify();
                                            }))
                                            .child(a)
                                    }))
                                    .child(
                                        div()
                                            .ml(px(8.))
                                            .text_size(px(11.5))
                                            .text_color(p.text_muted)
                                            .child("环境等级:"),
                                    )
                                    .children(["dev", "staging", "prod"].into_iter().enumerate().map(|(ti, tier)| {
                                        let active = app.ssh_env_tier == tier;
                                        div()
                                            .id(("ssh-tier", ti))
                                            .px(px(7.))
                                            .py(px(2.))
                                            .rounded(px(5.))
                                            .bg(if active {
                                                if tier == "prod" {
                                                    p.danger_bg
                                                } else {
                                                    p.active_pill
                                                }
                                            } else {
                                                p.card_bg
                                            })
                                            .border_1()
                                            .border_color(p.card_border)
                                            .text_size(px(11.))
                                            .text_color(if active && tier == "prod" {
                                                p.danger
                                            } else if active {
                                                p.sprout_strong
                                            } else {
                                                p.text_secondary
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.ssh_env_tier = tier.to_owned();
                                                cx.notify();
                                            }))
                                            .child(tier)
                                    }))
                                    .child(
                                        div()
                                            .id("ssh-req-approval")
                                            .ml(px(8.))
                                            .px(px(8.))
                                            .py(px(2.))
                                            .rounded(px(5.))
                                            .bg(if app.ssh_require_approval {
                                                p.amber_bg
                                            } else {
                                                p.card_bg
                                            })
                                            .border_1()
                                            .border_color(p.card_border)
                                            .text_size(px(11.))
                                            .text_color(if app.ssh_require_approval {
                                                p.amber
                                            } else {
                                                p.text_muted
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ssh_require_approval = !this.ssh_require_approval;
                                                cx.notify();
                                            }))
                                            .child(if app.ssh_require_approval {
                                                "✓ 写入需审批"
                                            } else {
                                                "☐ 写入需审批"
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .id("ssh-form-cancel")
                                            .px(px(10.))
                                            .py(px(4.))
                                            .rounded(px(7.))
                                            .bg(p.pill_track_bg)
                                            .text_size(px(12.))
                                            .text_color(p.text_secondary)
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ssh_add_form_open = false;
                                                this.ssh_editing_id = None;
                                                cx.notify();
                                            }))
                                            .child("取消"),
                                    )
                                    .child(
                                        div()
                                            .id("ssh-create-submit")
                                            .px(px(12.))
                                            .py(px(4.))
                                            .rounded(px(7.))
                                            .bg(p.brand)
                                            .text_size(px(12.))
                                            .text_color(gpui::white())
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.create_ssh_server_submit(window, cx);
                                            }))
                                            .child(if is_edit { "更新主机" } else { "保存主机" }),
                                    ),
                            ),
                    ),
            )
        })
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(
                    // Left column: SSH server inventory
                    div()
                        .id("ssh-servers-scroll")
                        .w(px(290.))
                        .h_full()
                        .flex_none()
                        .overflow_y_scroll()
                        .border_r_1()
                        .border_color(p.border_subtle)
                        .bg(p.sidebar_bg)
                        .p(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .when(app.ssh_servers.is_empty(), |el| {
                            el.child(
                                div()
                                    .py(px(20.))
                                    .text_size(px(12.))
                                    .text_color(p.text_muted)
                                    .child("暂未添加 SSH 主机，点击右上角「+ 新增主机」配置。"),
                            )
                        })
                        .children(app.ssh_servers.iter().enumerate().map(|(si, srv)| {
                            let is_sel = app.ssh_selected_id.as_deref() == Some(srv.id.as_str());
                            let sid_sel = srv.id.clone();
                            let sid_test = srv.id.clone();
                            let sid_del = srv.id.clone();
                            let srv_edit = srv.clone();
                            div()
                                .id(("ssh-srv", si))
                                .p(px(10.))
                                .rounded(px(10.))
                                .bg(if is_sel { p.card_bg } else { p.sidebar_bg })
                                .border_1()
                                .border_color(if is_sel {
                                    p.accent_border
                                } else {
                                    p.border_subtle
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_ssh_server(sid_sel.clone(), cx);
                                }))
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(px(13.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(p.text_primary)
                                                .child(srv.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded(px(5.))
                                                .bg(if srv.env_tier == "prod" {
                                                    p.danger_bg
                                                } else {
                                                    p.active_pill
                                                })
                                                .text_size(px(10.5))
                                                .text_color(if srv.env_tier == "prod" {
                                                    p.danger
                                                } else {
                                                    p.sprout_strong
                                                })
                                                .child(srv.env_tier.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(p.text_muted)
                                        .child(format!(
                                            "{}@{}:{} ({})",
                                            srv.username, srv.host, srv.port, srv.auth_type
                                        )),
                                )
                                .child(
                                    div()
                                        .pt(px(3.))
                                        .flex()
                                        .gap(px(10.))
                                        .child(
                                            div()
                                                .id(("ssh-test", si))
                                                .text_size(px(11.))
                                                .text_color(p.file_link)
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.test_ssh_server_action(
                                                        sid_test.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child("测试连接"),
                                        )
                                        .child(
                                            div()
                                                .id(("ssh-edit", si))
                                                .text_size(px(11.))
                                                .text_color(p.text_secondary)
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    this.start_edit_ssh_server(
                                                        srv_edit.clone(),
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child("编辑"),
                                        )
                                        .child(
                                            div()
                                                .id(("ssh-del", si))
                                                .text_size(px(11.))
                                                .text_color(p.danger)
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.delete_ssh_server_action(
                                                        sid_del.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child("删除"),
                                        ),
                                )
                        })),
                )
                .child(if let Some(srv) = selected {
                    let srv_id_term = srv.id.clone();
                    let srv_id_up = srv.id.clone();
                    let srv_id_ref = srv.id.clone();
                    let srv_id_mkdir = srv.id.clone();
                    let srv_id_upload = srv.id.clone();
                    let srv_id_ren_submit = srv.id.clone();
                    let srv_id_ai = srv.id.clone();
                    let srv_name_ai = srv.name.clone();
                    let srv_host_ai = format!("{}@{}:{}", srv.username, srv.host, srv.port);
                    let term_key = format!("ssh-term:{}", srv.id);
                    let ai_key = format!("ssh-ai:{}", srv.id);
                    let cur_path = app.ssh_sftp_path.clone();
                    let parent_path = {
                        let trimmed = cur_path.trim_end_matches('/');
                        match trimmed.rfind('/') {
                            Some(0) | None => "/".to_owned(),
                            Some(pos) => trimmed[..pos].to_owned(),
                        }
                    };
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .when_some(app.ssh_host_key_prompt.clone(), |col, (_, _, received)| {
                            col.child(
                                div()
                                    .flex_none()
                                    .px(px(14.))
                                    .py(px(8.))
                                    .bg(p.amber_bg)
                                    .border_b_1()
                                    .border_color(p.amber_border)
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .text_size(px(11.5))
                                            .text_color(p.text_primary)
                                            .child(format!(
                                                "主机指纹待信任：{received}"
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .id("ssh-hk-dismiss")
                                                    .px(px(8.))
                                                    .py(px(3.))
                                                    .rounded(px(5.))
                                                    .bg(p.card_bg)
                                                    .text_size(px(11.))
                                                    .text_color(p.text_secondary)
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.ssh_host_key_prompt = None;
                                                        cx.notify();
                                                    }))
                                                    .child("忽略"),
                                            )
                                            .child(
                                                div()
                                                    .id("ssh-hk-trust")
                                                    .px(px(9.))
                                                    .py(px(3.))
                                                    .rounded(px(5.))
                                                    .bg(p.brand)
                                                    .text_size(px(11.))
                                                    .text_color(gpui::white())
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.trust_ssh_host_key_action(cx);
                                                    }))
                                                    .child("信任指纹并重试"),
                                            ),
                                    ),
                            )
                        })
                        .child(
                            // Right workbench header: Server label + 4 segmented tabs (`终端 (PTY) | SFTP 文件 | AI 实况流 | 审计历史`)
                            div()
                                .flex_none()
                                .px(px(14.))
                                .py(px(8.))
                                .border_b_1()
                                .border_color(p.border_subtle)
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .text_size(px(13.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(p.text_primary)
                                                .child(format!(
                                                    "{} ({}@{}:{})",
                                                    srv.name, srv.username, srv.host, srv.port
                                                )),
                                        )
                                        .child(
                                            div()
                                                .p(px(2.))
                                                .rounded(px(7.))
                                                .bg(p.pill_track_bg)
                                                .flex()
                                                .gap(px(2.))
                                                .children([
                                                    (SshRightTab::Terminal, "终端 (PTY)"),
                                                    (SshRightTab::Sftp, "SFTP 文件"),
                                                    (SshRightTab::AiLive, "AI 实况流"),
                                                    (SshRightTab::History, "审计历史"),
                                                ].into_iter().enumerate().map(|(ri, (tab, lbl))| {
                                                    let active = app.ssh_tab == tab;
                                                    let sid_tab = srv.id.clone();
                                                    div()
                                                        .id(("ssh-rtab", ri))
                                                        .px(px(9.))
                                                        .py(px(3.))
                                                        .rounded(px(5.))
                                                        .bg(if active { p.card_bg } else { p.pill_track_bg })
                                                        .text_size(px(11.5))
                                                        .font_weight(if active {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::NORMAL
                                                        })
                                                        .text_color(if active {
                                                            p.text_primary
                                                        } else {
                                                            p.text_muted
                                                        })
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            this.ssh_tab = tab;
                                                            if tab == SshRightTab::Sftp
                                                                && this.ssh_sftp_entries.is_empty()
                                                            {
                                                                let pth = this.ssh_sftp_path.clone();
                                                                this.load_ssh_sftp_dir(
                                                                    sid_tab.clone(),
                                                                    pth,
                                                                    cx,
                                                                );
                                                            } else if tab == SshRightTab::AiLive {
                                                                this.open_ssh_ai_stream(
                                                                    sid_tab.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            }
                                                            cx.notify();
                                                        }))
                                                        .child(lbl)
                                                })),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("ssh-ask-ai")
                                        .px(px(9.))
                                        .py(px(3.))
                                        .rounded(px(6.))
                                        .bg(p.active_pill)
                                        .border_1()
                                        .border_color(p.accent_border)
                                        .text_size(px(11.5))
                                        .text_color(p.sprout_strong)
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.code_chat_dock_open = true;
                                            this.dock_chat_input_state.update(cx, |st, cx| {
                                                st.set_value(
                                                    format!(
                                                        "请检查 SSH 主机 {srv_name_ai} ({srv_host_ai}) 的运行状态与最近日志。"
                                                    ),
                                                    window,
                                                    cx,
                                                );
                                            });
                                            cx.notify();
                                        }))
                                        .child("AI 诊断主机"),
                                ),
                        )
                        .child(match app.ssh_tab {
                            SshRightTab::Terminal => {
                                if let Some(host) = app.web_hosts.get(&term_key) {
                                    div()
                                        .flex_1()
                                        .min_h_0()
                                        .w_full()
                                        .child(host.webview.clone())
                                        .into_any_element()
                                } else {
                                    div()
                                        .flex_1()
                                        .min_h_0()
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(12.))
                                        .child(QuickIcon::DockSsh.svg(34., p.brand_mark))
                                        .child(
                                            div()
                                                .text_size(px(13.))
                                                .text_color(p.text_secondary)
                                                .child(format!(
                                                    "准备连接到 {} ({}@{}:{})",
                                                    srv.name, srv.username, srv.host, srv.port
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("ssh-open-pty-btn")
                                                .px(px(16.))
                                                .py(px(7.))
                                                .rounded(px(8.))
                                                .bg(p.brand)
                                                .hover(move |s| s.bg(p.brand_hover))
                                                .text_size(px(13.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(gpui::white())
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.open_ssh_terminal(
                                                        srv_id_term.clone(),
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child("启动交互式 PTY 终端"),
                                        )
                                        .into_any_element()
                                }
                            }
                            SshRightTab::Sftp => div()
                                .flex_1()
                                .min_h_0()
                                .flex()
                                .flex_col()
                                .child(
                                    // SFTP toolbar: path + Up + Reload + Upload + Mkdir
                                    div()
                                        .flex_none()
                                        .px(px(12.))
                                        .py(px(7.))
                                        .border_b_1()
                                        .border_color(p.border_subtle)
                                        .bg(p.sidebar_bg)
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(p.text_primary)
                                                .child(app.ssh_sftp_path.clone()),
                                        )
                                        .child(
                                            div()
                                                .id("ssh-sftp-up")
                                                .px(px(7.))
                                                .py(px(2.))
                                                .rounded(px(5.))
                                                .bg(p.pill_track_bg)
                                                .text_size(px(11.))
                                                .text_color(p.text_secondary)
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.load_ssh_sftp_dir(
                                                        srv_id_up.clone(),
                                                        parent_path.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child("↑ 上级"),
                                        )
                                        .child(
                                            div()
                                                .id("ssh-sftp-reload")
                                                .px(px(7.))
                                                .py(px(2.))
                                                .rounded(px(5.))
                                                .bg(p.pill_track_bg)
                                                .text_size(px(11.))
                                                .text_color(p.text_secondary)
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let path = this.ssh_sftp_path.clone();
                                                    this.load_ssh_sftp_dir(
                                                        srv_id_ref.clone(),
                                                        path,
                                                        cx,
                                                    );
                                                }))
                                                .child("刷新"),
                                        )
                                        .child(
                                            div()
                                                .id("ssh-sftp-upload")
                                                .px(px(8.))
                                                .py(px(2.))
                                                .rounded(px(5.))
                                                .bg(p.active_pill)
                                                .text_size(px(11.))
                                                .text_color(p.sprout_strong)
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.ssh_sftp_upload_action(
                                                        srv_id_upload.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child("↑ 上传文件…"),
                                        )
                                        .child(
                                            div()
                                                .w(px(150.))
                                                .rounded(px(6.))
                                                .border_1()
                                                .border_color(p.card_border)
                                                .bg(p.card_bg)
                                                .px(px(5.))
                                                .child(
                                                    Input::new(&app.ssh_mkdir_state)
                                                        .bordered(false)
                                                        .appearance(false),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("ssh-sftp-mkdir")
                                                .px(px(8.))
                                                .py(px(2.))
                                                .rounded(px(5.))
                                                .bg(p.pill_track_bg)
                                                .text_size(px(11.))
                                                .text_color(p.text_primary)
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.ssh_sftp_mkdir_action(
                                                        srv_id_mkdir.clone(),
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child("+ 新建目录"),
                                        ),
                                )
                                .when_some(app.ssh_renaming_path.clone(), |col, old_p| {
                                    col.child(
                                        div()
                                            .flex_none()
                                            .px(px(12.))
                                            .py(px(6.))
                                            .border_b_1()
                                            .border_color(p.border_subtle)
                                            .bg(p.active_pill)
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(p.text_secondary)
                                                    .child(format!("重命名 {old_p} 为:")),
                                            )
                                            .child(
                                                div()
                                                    .w(px(200.))
                                                    .rounded(px(6.))
                                                    .border_1()
                                                    .border_color(p.card_border)
                                                    .bg(p.card_bg)
                                                    .px(px(6.))
                                                    .child(
                                                        Input::new(&app.ssh_rename_state)
                                                            .bordered(false)
                                                            .appearance(false),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id("ssh-sftp-ren-ok")
                                                    .px(px(9.))
                                                    .py(px(2.))
                                                    .rounded(px(5.))
                                                    .bg(p.brand)
                                                    .text_size(px(11.))
                                                    .text_color(gpui::white())
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.submit_ssh_sftp_rename(
                                                            srv_id_ren_submit.clone(),
                                                            window,
                                                            cx,
                                                        );
                                                    }))
                                                    .child("确认"),
                                            )
                                            .child(
                                                div()
                                                    .id("ssh-sftp-ren-cancel")
                                                    .px(px(8.))
                                                    .py(px(2.))
                                                    .rounded(px(5.))
                                                    .bg(p.card_bg)
                                                    .text_size(px(11.))
                                                    .text_color(p.text_secondary)
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.ssh_renaming_path = None;
                                                        cx.notify();
                                                    }))
                                                    .child("取消"),
                                            ),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_h_0()
                                        .flex()
                                        .child(
                                            div()
                                                .id("ssh-sftp-scroll")
                                                .w(px(340.))
                                                .h_full()
                                                .flex_none()
                                                .overflow_y_scroll()
                                                .border_r_1()
                                                .border_color(p.border_subtle)
                                                .p(px(10.))
                                                .flex()
                                                .flex_col()
                                                .gap(px(4.))
                                                .when(app.ssh_sftp_entries.is_empty(), |el| {
                                                    el.child(
                                                        div()
                                                            .text_size(px(12.))
                                                            .text_color(p.text_muted)
                                                            .child("点击「刷新」加载远程目录列表"),
                                                    )
                                                })
                                                .children(app.ssh_sftp_entries.iter().enumerate().map(
                                                    |(ei, ent)| {
                                                        let is_dir = ent.kind == "directory";
                                                        let next_path = if cur_path == "/" {
                                                            format!("/{}", ent.name)
                                                        } else {
                                                            format!(
                                                                "{}/{}",
                                                                cur_path.trim_end_matches('/'),
                                                                ent.name
                                                            )
                                                        };
                                                        let sid = srv.id.clone();
                                                        let sid_dl = srv.id.clone();
                                                        let sid_del = srv.id.clone();
                                                        let p_dl = next_path.clone();
                                                        let p_ren = next_path.clone();
                                                        let p_del = next_path.clone();
                                                        let fname = ent.name.clone();
                                                        let fname_ren = ent.name.clone();
                                                        div()
                                                            .id(("sftp-ent", ei))
                                                            .px(px(8.))
                                                            .py(px(5.))
                                                            .rounded(px(6.))
                                                            .hover(move |s| s.bg(p.hover_bg))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    if is_dir {
                                                                        this.load_ssh_sftp_dir(
                                                                            sid.clone(),
                                                                            next_path.clone(),
                                                                            cx,
                                                                        );
                                                                    } else {
                                                                        this.preview_ssh_remote_file(
                                                                            sid.clone(),
                                                                            next_path.clone(),
                                                                            cx,
                                                                        );
                                                                    }
                                                                },
                                                            ))
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap(px(6.))
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_size(px(12.))
                                                                    .text_color(if is_dir {
                                                                        p.sprout_strong
                                                                    } else {
                                                                        p.text_primary
                                                                    })
                                                                    .child(format!(
                                                                        "{} {}",
                                                                        if is_dir { "📁" } else { "📄" },
                                                                        ent.name
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(6.))
                                                                    .when_some(ent.size, |r, sz| {
                                                                        r.child(
                                                                            div()
                                                                                .text_size(px(10.))
                                                                                .text_color(p.text_muted)
                                                                                .child(format!(
                                                                                    "{}K",
                                                                                    sz.div_ceil(1024)
                                                                                )),
                                                                        )
                                                                    })
                                                                    .when(!is_dir, |r| {
                                                                        r.child(
                                                                            div()
                                                                                .id(("sftp-dl", ei))
                                                                                .text_size(px(10.5))
                                                                                .text_color(p.file_link)
                                                                                .cursor_pointer()
                                                                                .on_click(cx.listener(
                                                                                    move |this, _, _, cx| {
                                                                                        cx.stop_propagation();
                                                                                        this.ssh_sftp_download_action(
                                                                                            sid_dl.clone(),
                                                                                            p_dl.clone(),
                                                                                            fname.clone(),
                                                                                            cx,
                                                                                        );
                                                                                    },
                                                                                ))
                                                                                .child("下载"),
                                                                        )
                                                                    })
                                                                    .child(
                                                                        div()
                                                                            .id(("sftp-ren", ei))
                                                                            .text_size(px(10.5))
                                                                            .text_color(p.text_secondary)
                                                                            .cursor_pointer()
                                                                            .on_click(cx.listener(
                                                                                move |this, _, window, cx| {
                                                                                    cx.stop_propagation();
                                                                                    this.start_ssh_sftp_rename(
                                                                                        p_ren.clone(),
                                                                                        fname_ren.clone(),
                                                                                        window,
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            ))
                                                                            .child("改名"),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .id(("sftp-rm", ei))
                                                                            .text_size(px(10.5))
                                                                            .text_color(p.danger)
                                                                            .cursor_pointer()
                                                                            .on_click(cx.listener(
                                                                                move |this, _, _, cx| {
                                                                                    cx.stop_propagation();
                                                                                    this.ssh_sftp_delete_action(
                                                                                        sid_del.clone(),
                                                                                        p_del.clone(),
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            ))
                                                                            .child("删"),
                                                                    ),
                                                            )
                                                    },
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("ssh-preview-scroll")
                                                .flex_1()
                                                .min_w_0()
                                                .h_full()
                                                .overflow_y_scroll()
                                                .p(px(14.))
                                                .child(if app.ssh_preview_text.is_empty() {
                                                    div()
                                                        .text_size(px(12.5))
                                                        .text_color(p.text_muted)
                                                        .child("点击左侧远程文件以实时预览内容")
                                                } else {
                                                    div()
                                                        .p(px(10.))
                                                        .rounded(px(8.))
                                                        .bg(p.sidebar_bg)
                                                        .border_1()
                                                        .border_color(p.border_subtle)
                                                        .text_size(px(11.5))
                                                        .line_height(px(17.))
                                                        .text_color(p.text_primary)
                                                        .child(app.ssh_preview_text.clone())
                                                }),
                                        ),
                                )
                                .into_any_element(),
                            SshRightTab::AiLive => {
                                if let Some(host) = app.web_hosts.get(&ai_key) {
                                    div()
                                        .flex_1()
                                        .min_h_0()
                                        .w_full()
                                        .child(host.webview.clone())
                                        .into_any_element()
                                } else {
                                    div()
                                        .flex_1()
                                        .min_h_0()
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(10.))
                                        .child(
                                            div()
                                                .text_size(px(13.))
                                                .text_color(p.text_muted)
                                                .child("连接 WebSocket /ai-stream 实时查看 AI 远程命令输出"),
                                        )
                                        .child(
                                            div()
                                                .id("ssh-open-ai-live")
                                                .px(px(14.))
                                                .py(px(6.))
                                                .rounded(px(8.))
                                                .bg(p.brand)
                                                .text_size(px(12.5))
                                                .text_color(gpui::white())
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.open_ssh_ai_stream(
                                                        srv_id_ai.clone(),
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child("连接 AI 实况流"),
                                        )
                                        .into_any_element()
                                }
                            }
                            SshRightTab::History => div()
                                .id("ssh-right-scroll")
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .overflow_y_scroll()
                                .p(px(14.))
                                .flex()
                                .flex_col()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.text_muted)
                                        .child(format!(
                                            "最近 SSH / AI 远程操作历史（{}）",
                                            app.ssh_history.len()
                                        )),
                                )
                                .when(app.ssh_history.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(p.text_muted)
                                            .child("暂无远程操作记录"),
                                    )
                                })
                                .children(app.ssh_history.iter().map(|u| {
                                    div()
                                        .p(px(10.))
                                        .rounded(px(8.))
                                        .bg(p.card_bg)
                                        .border_1()
                                        .border_color(p.border_subtle)
                                        .text_size(px(12.))
                                        .text_color(p.text_secondary)
                                        .child(format!("[{}] {}", u.action, u.summary))
                                }))
                                .into_any_element(),
                        })
                        .into_any_element()
                } else {
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(8.))
                        .child(QuickIcon::DockSsh.svg(34., p.brand_mark))
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(p.text_muted)
                                .child("从左侧选择一台 SSH 服务器以启动交互式 PTY 终端、管理 SFTP 或查看操作历史"),
                        )
                        .into_any_element()
                }),
        )
}
