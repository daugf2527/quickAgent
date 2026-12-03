//! Built-in Engineering Workbenches in Pure-Paper Flat Poster Style:
//! 1. Blueprint Workbench (interactive Canvas + MiniMap + Inspector + Playbooks + Inbox)
//! 2. Git Workbench (Commit Graph Canvas + Working Tree Stage/Commit/Branch/Stash + Recursive Files)
//! 3. Daily Report Workbench (Monthly Calendar + History Load/Update + 3-Part Editor + Guide + Auth)

use super::daily_report::daily_editor_style;
use crate::icons::{DockIcon, UiIcon, dock_icon, material_file_icon, ui_icon};
use crate::kernel::{
    layout_git_graph, workspace_basename,
};
use crate::state::*;
use crate::theme::*;
use crate::views::typography::{self as typo, TextTone, TitleLevel};
use crate::views::{
    bold_font, leaf_primary_btn, mono_font, panel_resizer, semibold_font, split_portions, ui_font,
};
use crate::widgets::leaf_dot;
use iced::mouse;
use iced::widget::canvas::{self, Canvas, Geometry, Path, Stroke};
use iced::widget::{
    button, column, container, image as iced_image, row, space, svg, text, text_editor, text_input,
};
use iced::{
    Alignment, Color, ContentFit, Element, Length, Padding, Point, Rectangle,
    Renderer, Theme,
};


// =========================================================================
// PHASE 6 (T30–T32) · GIT WORKBENCH (Aligned to `builtin_plugins/git/page.tsx`)
// =========================================================================

const GIT_LANE_COLORS: [Color; 6] = [
    Color::from_rgb(0.114, 0.620, 0.459), // Emerald #1d9e75
    Color::from_rgb(0.231, 0.510, 0.965), // Blue #3b82f6
    Color::from_rgb(0.851, 0.467, 0.024), // Amber #d97706
    Color::from_rgb(0.545, 0.361, 0.965), // Violet #8b5cf6
    Color::from_rgb(0.925, 0.286, 0.600), // Rose #ec4899
    Color::from_rgb(0.055, 0.647, 0.914), // Sky #0ea5e9
];

struct GitLaneCell {
    column: usize,
    top: Vec<(usize, usize)>,
    bottom: Vec<(usize, usize)>,
    center_bg: Color,
}

impl canvas::Program<Message> for GitLaneCell {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let step = 14.0;
        let cy = bounds.height * 0.5;
        let x_of = |col: usize| 9.0 + col as f32 * step;
        let lane_c = |idx: usize| GIT_LANE_COLORS[idx % GIT_LANE_COLORS.len()];

        for &(a, b) in &self.top {
            let x0 = x_of(a);
            let x1 = x_of(b);
            let p = if a == b {
                Path::line(Point::new(x0, 0.0), Point::new(x1, cy))
            } else {
                Path::new(|builder| {
                    builder.move_to(Point::new(x0, 0.0));
                    builder.bezier_curve_to(
                        Point::new(x0, cy * 0.5),
                        Point::new(x1, cy * 0.5),
                        Point::new(x1, cy),
                    );
                })
            };
            frame.stroke(&p, Stroke::default().with_width(1.8).with_color(lane_c(a)));
        }
        for &(a, b) in &self.bottom {
            let x0 = x_of(a);
            let x1 = x_of(b);
            let p = if a == b {
                Path::line(Point::new(x0, cy), Point::new(x1, bounds.height))
            } else {
                Path::new(|builder| {
                    builder.move_to(Point::new(x0, cy));
                    builder.bezier_curve_to(
                        Point::new(x0, (cy + bounds.height) * 0.5),
                        Point::new(x1, (cy + bounds.height) * 0.5),
                        Point::new(x1, bounds.height),
                    );
                })
            };
            frame.stroke(&p, Stroke::default().with_width(1.8).with_color(lane_c(b)));
        }
        let c = Point::new(x_of(self.column), cy);
        frame.fill(&Path::circle(c, 5.2), lane_c(self.column));
        frame.fill(&Path::circle(c, 2.7), self.center_bg);
        vec![frame.into_geometry()]
    }
}

pub fn view_git<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let ochre = rgba(p.ochre);
    let tab = app.git.tab.unwrap_or(GitTab::ChangesAndCommits);

    let ws = app.active_workspace();
    let repo_name = if ws.trim().is_empty() {
        "Git 仓库".to_string()
    } else {
        workspace_basename(&ws)
    };

    let (branch, ahead, behind, changes_cnt, stash_cnt) = app
        .git
        .snapshot
        .as_ref()
        .map(|s| {
            (
                s.branch.as_str(),
                s.ahead,
                s.behind,
                s.status.len(),
                s.stashes.len(),
            )
        })
        .unwrap_or(("—", 0, 0, 0, 0));

    // 1. Persistent Left Repository FileTree (`FileTree.tsx` parity)
    let changed_map: std::collections::HashMap<&str, &str> = app
        .git
        .snapshot
        .as_ref()
        .map(|s| {
            s.status
                .iter()
                .map(|st| (st.path.as_str(), st.code.as_str()))
                .collect()
        })
        .unwrap_or_default();

    let mut tree_col = column![].spacing(2);
    for f in app
        .git
        .repo_files
        .iter()
        .filter(|f| {
            !f.starts_with("target/")
                && !f.contains("/target/")
                && !f.starts_with("node_modules/")
                && !f.contains("/node_modules/")
        })
        .take(180)
    {
        let active = tab == GitTab::Files && app.git.active_file_path == *f;
        let code_opt = changed_map.get(f.as_str()).copied();
        let mut r = row![
            material_file_icon(f, 16.0),
            text(f.clone())
                .size(11.5)
                .font(if active { semibold_font() } else { mono_font() })
                .wrapping(text::Wrapping::None)
                .color(if active { ink1 } else { ink2 }),
            space::horizontal(),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .width(Length::Fill);

        if let Some(code) = code_opt {
            let c = if code.contains('D') {
                coral
            } else if code.contains('?') || code.contains('A') {
                brand_deep
            } else {
                ochre
            };
            r = r.push(
                text(code.trim().to_string())
                    .size(10.0)
                    .font(mono_font())
                    .color(c),
            );
        }

        tree_col = tree_col.push(
            button(r)
                .width(Length::Fill)
                .padding([4, 8])
                .style(flat_button(
                    if active { p.bg_paper } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink1,
                    8.0.into(),
                ))
                .on_press(Message::GitSelectRepoFile(f.clone())),
        );
    }

    let left_tree = container(
        column![
            container(
                row![
                    ui_icon(UiIcon::Folder, 14.5, brand),
                    typo::title(repo_name.clone(), TitleLevel::H5, p)
                        .wrapping(text::Wrapping::None),
                    space::horizontal(),
                    container(
                        text(app.git.repo_files.len().to_string())
                            .size(11.0)
                            .font(mono_font())
                            .color(ink3),
                    )
                    .padding([1, 7])
                    .style(move |_| flat_surface(p.bg_paper, 999.0.into())),
                ]
                .spacing(7)
                .align_y(Alignment::Center),
            )
            .height(Length::Fixed(52.0))
            .align_y(Alignment::Center),
            paper_scroll(tree_col, p).height(Length::Fill),
        ]
        .spacing(4)
        .height(Length::Fill),
    )
    .width(Length::Fixed(app.splits.git_left_width))
    .height(Length::Fill)
    .padding(Padding {
        top: 0.0,
        right: 10.0,
        bottom: 14.0,
        left: 14.0,
    })
    .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()));

    // 2. Top 52px Git Header (matching React `git/page.tsx`)
    let pull_lbl = if behind > 0 {
        format!("拉取 {behind}")
    } else {
        "拉取".into()
    };
    let push_lbl = if ahead > 0 {
        format!("推送 {ahead}")
    } else {
        "推送".into()
    };

    let seg_btn = |target: GitTab, label: String| {
        let active = tab == target;
        button(
            text(label)
                .size(12.0)
                .font(if active { semibold_font() } else { ui_font() })
                .shaping(text::Shaping::Advanced)
                .color(if active { ink1 } else { ink2 }),
        )
        .padding([4, 11])
        .style(flat_button(
            if active { p.bg_paper } else { Color::TRANSPARENT },
            if active { p.bg_paper } else { p.bg_tint_hover },
            ink1,
            7.0.into(),
        ))
        .on_press(Message::SelectGitTab(target))
    };

    let tab_switch = container(
        row![
            seg_btn(
                GitTab::ChangesAndCommits,
                if changes_cnt > 0 {
                    format!("提交与变更 {changes_cnt}")
                } else {
                    "提交与变更".into()
                },
            ),
            seg_btn(GitTab::Files, "代码查看".into()),
            seg_btn(
                GitTab::BranchesAndStash,
                if stash_cnt > 0 {
                    format!("分支与储藏 {stash_cnt}")
                } else {
                    "分支与储藏".into()
                },
            ),
        ]
        .spacing(2),
    )
    .padding(3)
    .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into()));

    let branch_display: String = if app.code_chat.open && branch.chars().count() > 14 {
        format!("{}…", branch.chars().take(13).collect::<String>())
    } else {
        branch.to_string()
    };
    let top_header = container(
        row![
            container(
                row![
                    dock_icon(DockIcon::Git, 13.5, brand_deep),
                    text(branch_display)
                        .size(12.0)
                        .font(mono_font())
                        .wrapping(text::Wrapping::None)
                        .color(brand_deep),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .padding([4, 9])
            .style(move |_| flat_surface(p.brand_soft, capsule_cut_radius())),
            tab_switch,
            space::horizontal(),
            button(
                text("获取")
                    .size(11.5)
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([5, 9])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
            .on_press(Message::GitFetch),
            button(
                text(pull_lbl)
                    .size(11.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            )
            .padding([5, 9])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
            .on_press(Message::GitPull),
            button(
                text(push_lbl)
                    .size(11.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([5, 9])
            .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, capsule_cut_radius()))
            .on_press(Message::GitPush),
            button(
                text("刷新")
                    .size(12.0)
                    .font(bold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            )
            .padding([6, 13])
            .style(flat_button(
                rgba(p.brand),
                rgba(p.brand_deep),
                p.brand_ink,
                leaf_dual_radius(),
            ))
            .on_press(Message::LoadGit),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .height(Length::Fixed(52.0))
    .width(Length::Fill)
    .padding(Padding::from([0, 14]))
    .align_y(Alignment::Center);

    // 3. Body Content per Tab
    let body: Element<'a, Message> = match tab {
        GitTab::ChangesAndCommits => {
            let mut left_col = column![].spacing(12);

            if let Some(snap) = &app.git.snapshot {
                // Working tree changes + single-line Commit bar
                let mut status_col = column![
                    row![
                        typo::title(format!("工作区变更 ({})", snap.status.len()), TitleLevel::H5, p),
                        space::horizontal(),
                        button(
                            text("全部暂存")
                                .size(11.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(brand_deep),
                        )
                        .padding([3, 9])
                        .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 7.0.into()))
                        .on_press(Message::GitStageAll),
                    ]
                    .align_y(Alignment::Center),
                ]
                .spacing(6);

                if snap.status.is_empty() {
                    status_col = status_col.push(typo::caption("工作区干净，暂无未提交变更。", p));
                } else {
                    let mut st_rows = column![].spacing(3);
                    for st in snap.status.iter().take(40) {
                        let c = if st.staged {
                            brand_deep
                        } else if st.code.contains('D') {
                            coral
                        } else {
                            ochre
                        };
                        let bg = if st.staged { p.brand_soft } else { p.bg_paper };
                        st_rows = st_rows.push(
                            row![
                                container(
                                    text(st.code.trim().to_string())
                                        .size(10.0)
                                        .font(mono_font())
                                        .color(c),
                                )
                                .padding([2, 6])
                                .style(move |_| flat_surface(bg, 6.0.into())),
                                container(
                                    button(
                                        text(st.path.clone())
                                            .size(11.5)
                                            .font(mono_font())
                                            .wrapping(text::Wrapping::None)
                                            .color(ink1),
                                    )
                                    .width(Length::Fill)
                                    .padding([3, 4])
                                    .style(ghost_button(ink1, brand))
                                    .on_press(Message::GitSelectWorkingDiff(st.path.clone(), st.staged)),
                                )
                                .width(Length::Fill)
                                .clip(true),
                                button(
                                    text(if st.staged { "取消" } else { "暂存" })
                                        .size(10.5)
                                        .wrapping(text::Wrapping::None)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink2),
                                )
                                .padding([3, 8])
                                .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 6.0.into()))
                                .on_press(if st.staged {
                                    Message::GitUnstageFile(st.path.clone())
                                } else {
                                    Message::GitStageFile(st.path.clone())
                                }),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center),
                        );
                    }
                    status_col = status_col.push(
                        container(paper_scroll(st_rows, p)).max_height(150.0),
                    );
                }

                let commit_bar = container(
                    row![
                        text_input("输入 Commit 提交说明…", &app.git.commit_message)
                            .on_input(Message::GitCommitMsgChanged)
                            .on_submit(Message::GitCommitSubmit)
                            .size(12.5)
                            .padding([4, 0])
                            .style(borderless_input(p)),
                        leaf_primary_btn("提交", p, Message::GitCommitSubmit),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding([6, 12])
                .style(move |_| flat_surface(p.bg_paper, composer_radius()));

                left_col = left_col.push(
                    container(column![status_col, commit_bar].spacing(8))
                        .padding(12)
                        .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into())),
                );

                // Commit Graph list with multi-color lanes + search filter
                let q = app.git.filter.trim().to_lowercase();
                let filtered_commits: Vec<_> = snap
                    .commits
                    .iter()
                    .filter(|c| {
                        q.is_empty()
                            || c.subject.to_lowercase().contains(&q)
                            || c.author.to_lowercase().contains(&q)
                            || c.hash.to_lowercase().contains(&q)
                    })
                    .cloned()
                    .collect();
                let graph_rows = layout_git_graph(&filtered_commits);

                let mut gcol = column![
                    row![
                        typo::title(format!("提交图谱 ({})", filtered_commits.len()), TitleLevel::H5, p),
                        space::horizontal(),
                        container(
                            row![
                                ui_icon(UiIcon::Search, 12.5, ink3),
                                text_input("筛选作者或提交…", &app.git.filter)
                                    .on_input(Message::GitFilterChanged)
                                    .size(12.0)
                                    .width(Length::Fixed(145.0))
                                    .style(borderless_input(p)),
                            ]
                            .spacing(5)
                            .align_y(Alignment::Center),
                        )
                        .padding([3, 9])
                        .style(move |_| flat_surface(p.bg_paper, capsule_cut_radius())),
                    ]
                    .align_y(Alignment::Center),
                ]
                .spacing(4);

                let sel_hash = app
                    .git
                    .selected_commit
                    .as_ref()
                    .map(|d| d.hash.as_str());

                for (c, grow) in filtered_commits.iter().zip(graph_rows.iter()).take(50) {
                    let is_sel = sel_hash == Some(c.hash.as_str());
                    let lane_w = ((grow.width.max(1) as f32) * 14.0 + 12.0).min(88.0);
                    let lane: Element<'a, Message> = Canvas::new(GitLaneCell {
                        column: grow.column,
                        top: grow.top.clone(),
                        bottom: grow.bottom.clone(),
                        center_bg: if is_sel { p.brand_soft } else { p.bg_tint_panel },
                    })
                    .width(Length::Fixed(lane_w))
                    .height(Length::Fixed(30.0))
                    .into();

                    let max_subj_units = if app.code_chat.open { 18 } else { 34 };
                    let subj_short: String = {
                        let mut units = 0usize;
                        let mut out = String::new();
                        for ch in c.subject.chars() {
                            let w = if ch.is_ascii() { 1 } else { 2 };
                            if units + w > max_subj_units {
                                out.push('…');
                                break;
                            }
                            units += w;
                            out.push(ch);
                        }
                        out
                    };

                    gcol = gcol.push(
                        button(
                            row![
                                lane,
                                container(
                                    text(c.hash.clone())
                                        .size(10.5)
                                        .font(mono_font())
                                        .wrapping(text::Wrapping::None)
                                        .color(brand_deep),
                                )
                                .padding([1, 6])
                                .style(move |_| flat_surface(p.bg_paper, 5.0.into())),
                                container(
                                    text(subj_short)
                                        .size(12.0)
                                        .font(if is_sel { semibold_font() } else { ui_font() })
                                        .wrapping(text::Wrapping::None)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink1),
                                )
                                .width(Length::Fill)
                                .clip(true),
                                text(c.relative_time.clone())
                                    .size(10.5)
                                    .wrapping(text::Wrapping::None)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                            ]
                            .spacing(7)
                            .align_y(Alignment::Center),
                        )
                        .width(Length::Fill)
                        .padding([1, 6])
                        .style(flat_button(
                            if is_sel { p.brand_soft } else { Color::TRANSPARENT },
                            p.bg_tint_hover,
                            ink1,
                            8.0.into(),
                        ))
                        .on_press(Message::GitSelectCommit(c.full_hash.clone())),
                    );
                }

                left_col = left_col.push(
                    container(paper_scroll(gcol, p))
                        .padding(12)
                        .height(Length::Fill)
                        .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into())),
                );
            }

            // Right Diff / Commit Detail pane with colored unified diff lines
            let mut right_col = column![
                row![
                    ui_icon(UiIcon::Doc, 14.5, brand_deep),
                    typo::title(
                        if app.git.active_diff_title.is_empty() {
                            "选择左侧文件或提交查看 Diff"
                        } else {
                            app.git.active_diff_title.as_str()
                        },
                        TitleLevel::H4,
                        p,
                    ),
                ]
                .spacing(7)
                .align_y(Alignment::Center),
            ]
            .spacing(10)
            .height(Length::Fill);

            if let Some(detail) = &app.git.selected_commit {
                right_col = right_col.push(
                    text(format!("{} · {} · {}", detail.hash, detail.author, detail.date))
                        .size(11.0)
                        .font(mono_font())
                        .color(brand_deep),
                );
                if !detail.files.is_empty() {
                    let mut frow = column![].spacing(3);
                    for (path, add, del) in detail.files.iter().take(15) {
                        frow = frow.push(
                            row![
                                text(path.clone())
                                    .size(11.0)
                                    .font(mono_font())
                                    .color(ink2)
                                    .width(Length::Fill),
                                text(format!("+{add}")).size(10.5).font(mono_font()).color(brand),
                                text(format!("-{del}")).size(10.5).font(mono_font()).color(coral),
                            ]
                            .spacing(6),
                        );
                    }
                    right_col = right_col.push(
                        container(paper_scroll(frow, p))
                            .padding(8)
                            .width(Length::Fill)
                            .max_height(104.0)
                            .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
                    );
                }
            }

            let diff_body: Element<'a, Message> = if app.git.active_diff_text.trim().is_empty() {
                container(
                    column![
                        ui_icon(UiIcon::Doc, 22.0, ink3),
                        typo::secondary("点击左侧工作区变更文件或提交节点查看彩色 Diff", p),
                    ]
                    .spacing(8)
                    .align_x(Alignment::Center),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| flat_surface(p.bg_paper, 14.0.into()))
                .into()
            } else {
                let mut dcol = column![].spacing(1);
                for line in app.git.active_diff_text.lines().take(360) {
                    let (fg, bg) = if line.starts_with("+++") || line.starts_with("---") {
                        (ink3, None)
                    } else if line.starts_with('+') {
                        (brand_deep, Some(p.brand_mist))
                    } else if line.starts_with('-') {
                        (coral, Some(p.coral_soft))
                    } else if line.starts_with("@@") {
                        (brand, Some(p.brand_soft))
                    } else {
                        (ink2, None)
                    };
                    let t = text(line.to_string())
                        .size(11.0)
                        .font(mono_font())
                        .shaping(text::Shaping::Advanced)
                        .color(fg);
                    if let Some(bg_c) = bg {
                        dcol = dcol.push(
                            container(t)
                                .width(Length::Fill)
                                .padding([1, 5])
                                .style(move |_| flat_surface(bg_c, 3.0.into())),
                        );
                    } else {
                        dcol = dcol.push(t);
                    }
                }
                container(paper_scroll(dcol, p))
                    .padding(12)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 14.0.into()))
                    .into()
            };

            right_col = right_col.push(diff_body);

            let (left_p, right_p) = split_portions(app.splits.git_inner_ratio);
            row![
                container(left_col).width(Length::FillPortion(left_p)).height(Length::Fill),
                panel_resizer(app, ResizeSide::GitInnerSplit, p),
                container(right_col)
                    .width(Length::FillPortion(right_p))
                    .height(Length::Fill)
                    .padding(12)
                    .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into())),
            ]
            .spacing(2)
            .height(Length::Fill)
            .into()
        }
        GitTab::Files => {
            let active_path = app.git.active_file_path.as_str();
            let mut header_bar = row![
                if active_path.is_empty() {
                    ui_icon(UiIcon::Doc, 14.5, brand_deep)
                } else {
                    material_file_icon(active_path, 16.0)
                },
                typo::title(
                    if active_path.is_empty() {
                        "点击左侧仓库文件树打开代码、图片或 Office/PDF 插件"
                    } else {
                        active_path
                    },
                    TitleLevel::H4,
                    p,
                ),
                space::horizontal(),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            if !active_path.is_empty() && app.git.active_file_image.is_none() {
                if app.git.active_file_dirty {
                    header_bar = header_bar.push(typo::status_pill("未保存", TextTone::Warning, p));
                }
                if app.git.active_file_dirty || app.git.active_file_saving {
                    header_bar = header_bar.push(leaf_primary_btn(
                        if app.git.active_file_saving { "保存中…" } else { "保存修改" },
                        p,
                        Message::GitSaveActiveFile,
                    ));
                }
            }

            if !active_path.is_empty() {
                header_bar = header_bar.push(
                    button(
                        text("引用到 AI 对话 ↗")
                            .size(11.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([4, 11])
                    .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, capsule_cut_radius()))
                    .on_press(Message::GitSendFileToChat(active_path.to_string())),
                );
            }

            let file_stage: Element<'a, Message> = if let Some(img_path) = &app.git.active_file_image {
                let lb_item = LightboxItem {
                    title: workspace_basename(active_path),
                    subtitle: active_path.to_string(),
                    path: img_path.clone(),
                    task_id: app.active_task_id.clone(),
                };
                let visual: Element<'a, Message> = if app.git.active_file_is_svg {
                    svg(svg::Handle::from_path(img_path))
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .content_fit(ContentFit::Contain)
                        .into()
                } else {
                    iced_image(iced_image::Handle::from_path(img_path))
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .content_fit(ContentFit::Contain)
                        .into()
                };
                container(
                    column![
                        container(visual)
                            .width(Length::Fill)
                            .height(Length::Fill)
                            .padding(16)
                            .align_x(Alignment::Center)
                            .align_y(Alignment::Center)
                            .style(move |_| flat_surface(p.bg_tint_solid, 12.0.into())),
                        row![
                            typo::caption(active_path, p),
                            space::horizontal(),
                            leaf_primary_btn(
                                "在灯箱中放大",
                                p,
                                Message::OpenLightbox {
                                    items: vec![lb_item],
                                    index: 0,
                                },
                            ),
                        ]
                        .align_y(Alignment::Center),
                    ]
                    .spacing(10)
                    .width(Length::Fill)
                    .height(Length::Fill),
                )
                .padding(14)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(move |_| flat_surface(p.bg_paper, 14.0.into()))
                .into()
            } else if active_path.is_empty() {
                container(
                    column![
                        ui_icon(UiIcon::Code, 24.0, ink3),
                        typo::secondary("在左侧文件树选择代码文件即可直接编辑保存；图片将直接展示；Office / PDF 将打开对应插件。", p),
                    ]
                    .spacing(10)
                    .align_x(Alignment::Center),
                )
                .padding(24)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| flat_surface(p.bg_paper, 14.0.into()))
                .into()
            } else {
                let editor = text_editor(&app.git.active_file_editor)
                    .on_action(Message::GitEditorAction)
                    .font(mono_font())
                    .size(12.5)
                    .padding(14)
                    .height(Length::Fill)
                    .style(daily_editor_style(p.bg_paper, p));
                container(editor)
                    .padding(4)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 14.0.into()))
                    .into()
            };

            container(
                column![header_bar, file_stage]
                    .spacing(10)
                    .width(Length::Fill)
                    .height(Length::Fill),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(14)
            .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into()))
            .into()
        }
        GitTab::BranchesAndStash => {
            let mut bcol = column![typo::title("本地分支", TitleLevel::H4, p)].spacing(8);
            let mut scol = column![
                row![
                    typo::title("储藏 Stash", TitleLevel::H4, p),
                    space::horizontal(),
                    leaf_primary_btn("暂存当前改动", p, Message::GitStashPush),
                ]
                .align_y(Alignment::Center),
            ]
            .spacing(8);

            if let Some(snap) = &app.git.snapshot {
                for b in &snap.branches {
                    let is_cur = b == &snap.branch;
                    bcol = bcol.push(
                        container(
                            row![
                                leaf_dot(6.5, if is_cur { brand } else { rgba(p.ink_4) }),
                                text(b.clone())
                                    .size(12.5)
                                    .font(if is_cur { semibold_font() } else { mono_font() })
                                    .color(if is_cur { ink1 } else { ink2 }),
                                space::horizontal(),
                                if is_cur {
                                    typo::status_pill("当前", TextTone::Success, p)
                                } else {
                                    Element::from(
                                        button(
                                            text("切换")
                                                .size(11.5)
                                                .font(semibold_font())
                                                .shaping(text::Shaping::Advanced)
                                                .color(brand_deep),
                                        )
                                        .padding([3, 10])
                                        .style(flat_button(
                                            p.brand_soft,
                                            p.bg_tint_hover,
                                            brand_deep,
                                            capsule_cut_radius(),
                                        ))
                                        .on_press(Message::GitCheckout(b.clone())),
                                    )
                                },
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center),
                        )
                        .padding([8, 11])
                        .style(move |_| {
                            flat_surface(
                                if is_cur { p.brand_mist } else { p.bg_paper },
                                10.0.into(),
                            )
                        }),
                    );
                }

                if snap.stashes.is_empty() {
                    scol = scol.push(
                        container(typo::secondary(
                            "暂无储藏记录，点击右上角「暂存当前改动」可随时收起未提交修改。",
                            p,
                        ))
                        .padding(16)
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
                    );
                } else {
                    for st in &snap.stashes {
                        scol = scol.push(
                            container(
                                row![
                                    text(format!("{} · {}", st.index, st.message))
                                        .size(12.0)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink1)
                                        .width(Length::Fill),
                                    button(text("应用").size(11.0).color(brand_deep))
                                        .padding([3, 8])
                                        .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 6.0.into()))
                                        .on_press(Message::GitStashApply(st.index.clone())),
                                    button(text("弹出").size(11.0).color(ink2))
                                        .padding([3, 8])
                                        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 6.0.into()))
                                        .on_press(Message::GitStashPop(st.index.clone())),
                                    button(text("删除").size(11.0).color(coral))
                                        .padding([3, 8])
                                        .style(flat_button(Color::TRANSPARENT, p.coral_soft, coral, 6.0.into()))
                                        .on_press(Message::GitStashDrop(st.index.clone())),
                                ]
                                .spacing(6)
                                .align_y(Alignment::Center),
                            )
                            .padding([9, 12])
                            .style(move |_| flat_surface(p.bg_paper, 11.0.into())),
                        );
                    }
                }
            }

            let (branch_p, stash_p) = split_portions(app.splits.git_branches_ratio);
            row![
                container(paper_scroll(bcol, p))
                    .width(Length::FillPortion(branch_p))
                    .height(Length::Fill)
                    .padding(14)
                    .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into())),
                panel_resizer(app, ResizeSide::GitBranchesSplit, p),
                container(paper_scroll(scol, p))
                    .width(Length::FillPortion(stash_p))
                    .height(Length::Fill)
                    .padding(14)
                    .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into())),
            ]
            .spacing(2)
            .height(Length::Fill)
            .into()
        }
    };

    let right_col = column![
        top_header,
        container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding {
                top: 4.0,
                right: 18.0,
                bottom: 14.0,
                left: 18.0,
            }),
    ]
    .spacing(0)
    .width(Length::Fill)
    .height(Length::Fill);

    row![
        left_tree,
        panel_resizer(app, ResizeSide::GitLeft, p),
        right_col,
    ]
    .spacing(0)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

// =========================================================================
// 3. DAILY REPORT WORKBENCH
