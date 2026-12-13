//! True multi-level lazy workspace folder tree & global workspace full-text search
//! (Zed `project_panel` + VSCode Explorer/Search ergonomics).

use crate::icons::{UiIcon, material_file_icon, ui_icon};
use crate::kernel::{FileOpenKind, classify_file_open_kind, workspace_basename};
use crate::state::{AppRuntime, EditorMessage, EditorSidebarTab, InlineFsOp, Message};
use crate::theme::{Palette, borderless_input, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::{mono_font, semibold_font, ui_font};
use crate::widgets::leaf_dot;
use iced::widget::{Id, button, column, container, row, space, text, text_input};
use iced::{Alignment, Border, Color, Element, Length, Padding};

fn tiny_action_btn<'a>(
    icon: UiIcon,
    label: &'static str,
    p: Palette,
    msg: Message,
) -> Element<'a, Message> {
    let ink2 = rgba(p.ink_2);
    let content: Element<'a, Message> = if label.is_empty() {
        container(ui_icon(icon, 13.0, ink2))
            .width(Length::Fixed(22.0))
            .height(Length::Fixed(22.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
    } else {
        row![
            ui_icon(icon, 12.0, ink2),
            text(label)
                .size(10.5)
                .font(ui_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        ]
        .spacing(4)
        .align_y(Alignment::Center)
        .into()
    };
    button(content)
        .padding(if label.is_empty() { [0, 0] } else { [3, 6] })
        .style(flat_button(
            Color::TRANSPARENT,
            p.bg_tint_hover,
            rgba(p.ink_1),
            6.0.into(),
        ))
        .on_press(msg)
        .into()
}

fn git_badge_style(code: char, p: Palette) -> (&'static str, Color) {
    match code {
        'M' => ("M", rgba(p.ochre)),
        'A' => ("A", rgba(p.brand)),
        'D' => ("D", rgba(p.coral)),
        'R' => ("R", rgba(p.brand_deep)),
        '?' => ("U", Color::from_rgb8(37, 99, 235)),
        _ => ("", rgba(p.ink_3)),
    }
}

fn render_dir_rows<'a>(
    mut rows: iced::widget::Column<'a, Message>,
    rel_dir: &str,
    depth: usize,
    app: &'a AppRuntime,
    p: Palette,
) -> iced::widget::Column<'a, Message> {
    let (ink1, ink2, ink3) = (rgba(p.ink_1), rgba(p.ink_2), rgba(p.ink_3));
    let active_file = app.active_preview_tab().map(|t| t.path.as_str());
    let selected = app.editor.selected_tree_path.as_deref();
    let indent = (depth.min(10) * 14 + 6) as f32;

    if app.editor.loading_dirs.contains(rel_dir) && !app.editor.dir_children.contains_key(rel_dir) {
        return rows.push(
            container(
                text("加载中…")
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding(Padding {
                left: indent + 14.0,
                top: 3.0,
                bottom: 3.0,
                right: 6.0,
            }),
        );
    }

    let Some(entries) = app.editor.dir_children.get(rel_dir) else {
        return rows;
    };

    if entries.is_empty() && depth > 0 {
        return rows.push(
            container(
                text("（空文件夹）")
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding(Padding {
                left: indent + 16.0,
                top: 2.0,
                bottom: 2.0,
                right: 6.0,
            }),
        );
    }

    for entry in entries {
        let is_selected = selected == Some(entry.rel_path.as_str());
        let is_open_tab = !entry.is_dir && active_file == Some(entry.rel_path.as_str());
        let row_bg = if is_open_tab {
            p.brand_soft
        } else if is_selected {
            p.bg_tint_solid
        } else {
            Color::TRANSPARENT
        };

        if entry.is_dir {
            let expanded = app.editor.expanded_dirs.contains(&entry.rel_path);
            let dir_dirty = app.editor.git_status.get(&entry.rel_path).is_some();
            let mut r = row![
                container(
                    text(if expanded { "▾" } else { "▸" })
                        .size(11.0)
                        .color(ink3),
                )
                .width(Length::Fixed(12.0))
                .align_x(Alignment::Center),
                ui_icon(
                    UiIcon::Folder,
                    14.5,
                    if expanded { rgba(p.brand_deep) } else { rgba(p.ochre) },
                ),
                text(entry.name.as_str())
                    .size(12.0)
                    .font(if expanded { semibold_font() } else { ui_font() })
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                space::horizontal(),
            ]
            .spacing(5)
            .align_y(Alignment::Center)
            .width(Length::Fill);

            if dir_dirty {
                r = r.push(leaf_dot(5.0, rgba(p.ochre)));
            }

            rows = rows.push(
                button(r)
                    .width(Length::Fill)
                    .padding(Padding {
                        top: 4.0,
                        right: 8.0,
                        bottom: 4.0,
                        left: indent,
                    })
                    .style(flat_button(row_bg, p.bg_tint_hover, ink1, 6.0.into()))
                    .on_press(Message::Editor(EditorMessage::ToggleDir(
                        entry.rel_path.clone(),
                    ))),
            );

            if expanded {
                rows = render_dir_rows(rows, &entry.rel_path, depth + 1, app, p);
            }
        } else {
            let git_code = app.editor.git_status.get(&entry.rel_path).copied();
            let open_kind = classify_file_open_kind(&entry.rel_path);
            let mut r = row![
                space().width(Length::Fixed(12.0)),
                material_file_icon(&entry.rel_path, 15.0),
                text(entry.name.as_str())
                    .size(12.0)
                    .font(if is_open_tab { semibold_font() } else { ui_font() })
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if is_open_tab { rgba(p.brand_deep) } else { ink2 }),
                space::horizontal(),
            ]
            .spacing(5)
            .align_y(Alignment::Center)
            .width(Length::Fill);

            if let FileOpenKind::Plugin { .. } = open_kind {
                r = r.push(
                    text("↗")
                        .size(10.0)
                        .color(ink3)
                        .wrapping(text::Wrapping::None),
                );
            }
            if let Some(code) = git_code {
                let (label, color) = git_badge_style(code, p);
                if !label.is_empty() {
                    r = r.push(
                        text(label)
                            .size(10.0)
                            .font(mono_font())
                            .color(color)
                            .wrapping(text::Wrapping::None),
                    );
                }
            }

            rows = rows.push(
                button(r)
                    .width(Length::Fill)
                    .padding(Padding {
                        top: 4.0,
                        right: 8.0,
                        bottom: 4.0,
                        left: indent,
                    })
                    .style(flat_button(row_bg, p.bg_tint_hover, ink1, 6.0.into()))
                    .on_press(Message::PreviewFile(entry.rel_path.clone())),
            );
        }
    }

    rows
}

fn view_inline_fs_bar<'a>(op: &'a InlineFsOp, p: Palette) -> Element<'a, Message> {
    let (ink1, ink3, brand, brand_deep) =
        (rgba(p.ink_1), rgba(p.ink_3), rgba(p.brand), rgba(p.brand_deep));
    let (title, placeholder, draft) = match op {
        InlineFsOp::NewFile { parent_dir, draft } => (
            if parent_dir.is_empty() {
                "新建文件（根目录）".to_string()
            } else {
                format!("新建文件于 {parent_dir}/")
            },
            "输入文件名，如 utils.rs…",
            draft.as_str(),
        ),
        InlineFsOp::NewFolder { parent_dir, draft } => (
            if parent_dir.is_empty() {
                "新建文件夹（根目录）".to_string()
            } else {
                format!("新建文件夹于 {parent_dir}/")
            },
            "输入文件夹名…",
            draft.as_str(),
        ),
        InlineFsOp::Rename { old_path, draft } => (
            format!("重命名 {}", workspace_basename(old_path)),
            "输入新的相对路径…",
            draft.as_str(),
        ),
    };

    container(
        column![
            text(title)
                .size(10.5)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(brand_deep),
            row![
                text_input(placeholder, draft)
                    .size(11.5)
                    .padding([4, 7])
                    .font(mono_font())
                    .style(borderless_input(p))
                    .on_input(|v| Message::Editor(EditorMessage::InlineFsDraftChanged(v)))
                    .on_submit(Message::Editor(EditorMessage::CommitInlineFs)),
                button(
                    text("确定")
                        .size(10.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(p.brand_ink),
                )
                .padding([4, 8])
                .style(flat_button(brand, brand_deep, p.brand_ink, 6.0.into()))
                .on_press(Message::Editor(EditorMessage::CommitInlineFs)),
                button(ui_icon(UiIcon::Close, 11.0, ink3))
                    .padding(4)
                    .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
                    .on_press(Message::Editor(EditorMessage::CancelInlineFs)),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        ]
        .spacing(5),
    )
    .padding([7, 8])
    .width(Length::Fill)
    .style(move |_| {
        flat_surface(p.brand_soft, 8.0.into()).border(Border {
            color: brand.scale_alpha(0.32),
            width: 1.0,
            radius: 8.0.into(),
        })
    })
    .into()
}

fn view_global_search_tab<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let (ink1, ink2, ink3) = (rgba(p.ink_1), rgba(p.ink_2), rgba(p.ink_3));
    let (brand, brand_deep) = (rgba(p.brand), rgba(p.brand_deep));
    let ed = &app.editor;

    let search_bar = row![
        text_input("全局搜索代码内容（Enter 执行）…", &ed.global_query)
            .size(11.5)
            .padding([5, 8])
            .font(mono_font())
            .style(borderless_input(p))
            .on_input(|v| Message::Editor(EditorMessage::GlobalQueryChanged(v)))
            .on_submit(Message::Editor(EditorMessage::RunGlobalSearch)),
        button(
            text("Aa")
                .size(11.0)
                .font(if ed.global_case_sensitive { semibold_font() } else { mono_font() })
                .color(if ed.global_case_sensitive { brand_deep } else { ink3 }),
        )
        .padding([4, 6])
        .style(flat_button(
            if ed.global_case_sensitive { p.brand_soft } else { p.bg_tint_solid },
            p.bg_tint_hover,
            ink1,
            6.0.into(),
        ))
        .on_press(Message::Editor(EditorMessage::ToggleGlobalCase)),
        button(
            text("搜索")
                .size(11.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(p.brand_ink),
        )
        .padding([4, 9])
        .style(flat_button(brand, brand_deep, p.brand_ink, 6.0.into()))
        .on_press(Message::Editor(EditorMessage::RunGlobalSearch)),
    ]
    .spacing(4)
    .align_y(Alignment::Center);

    let total_hits: usize = ed.global_results.iter().map(|g| g.hits.len()).sum();
    let status_line = if ed.global_searching {
        "正在扫描工作区文件…".to_string()
    } else if ed.global_query.trim().is_empty() {
        "输入关键词后按 Enter 搜索整个工作区（Ctrl+Shift+F）".to_string()
    } else if total_hits == 0 {
        "未找到匹配项".to_string()
    } else {
        format!("共 {total_hits} 处匹配 · 分布于 {} 个文件", ed.global_results.len())
    };

    let mut list = column![].spacing(6).width(Length::Fill);
    for group in &ed.global_results {
        let mut grp_col = column![
            row![
                material_file_icon(&group.path, 14.0),
                text(group.path.as_str())
                    .size(11.0)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .color(ink1),
                space::horizontal(),
                container(
                    text(group.hits.len().to_string())
                        .size(9.5)
                        .font(mono_font())
                        .color(brand_deep),
                )
                .padding([1, 5])
                .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        ]
        .spacing(2);

        for hit in &group.hits {
            let line_no = hit.line;
            grp_col = grp_col.push(
                button(
                    row![
                        text(format!("L{line_no}"))
                            .size(10.0)
                            .font(mono_font())
                            .color(brand_deep)
                            .wrapping(text::Wrapping::None),
                        text(hit.preview.as_str())
                            .size(11.0)
                            .font(mono_font())
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
                )
                .width(Length::Fill)
                .padding([3, 6])
                .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 5.0.into()))
                .on_press(Message::PreviewFileAt {
                    path: group.path.clone(),
                    lines: Some((line_no, line_no)),
                }),
            );
        }

        list = list.push(
            container(grp_col)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_| flat_surface(p.bg_paper, 8.0.into())),
        );
    }

    column![
        search_bar,
        text(status_line)
            .size(10.5)
            .shaping(text::Shaping::Advanced)
            .color(ink3),
        paper_scroll(list, p).width(Length::Fill).height(Length::Fill),
    ]
    .spacing(6)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// Shared Zed/VSCode-style Explorer + Global Search panel, reused in BOTH:
/// 1) Right Inspector panel (in normal Chat mode)
/// 2) Full 3-column IDE Overview left sidebar ("坐在编辑器上的 Agent")
pub fn view_explorer_panel<'a>(
    app: &'a AppRuntime,
    p: Palette,
    show_search_tab: bool,
) -> Element<'a, Message> {
    let (ink1, ink2, ink3, coral) = (rgba(p.ink_1), rgba(p.ink_2), rgba(p.ink_3), rgba(p.coral));
    let ed = &app.editor;

    let tab_btn = |tab: EditorSidebarTab, label: &'static str| {
        let active = ed.sidebar_tab == tab;
        button(
            text(label)
                .size(11.0)
                .font(if active { semibold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { ink1 } else { ink3 }),
        )
        .padding([3, 8])
        .style(flat_button(
            if active { p.bg_paper } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink1,
            6.0.into(),
        ))
        .on_press(Message::Editor(EditorMessage::SetSidebarTab(tab)))
    };

    let mut header = row![].spacing(4).align_y(Alignment::Center).width(Length::Fill);
    if show_search_tab {
        header = header.push(
            container(
                row![
                    tab_btn(EditorSidebarTab::Explorer, "文件树"),
                    tab_btn(EditorSidebarTab::Search, "全局搜索"),
                ]
                .spacing(2),
            )
            .padding(2)
            .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
        );
    } else {
        header = header.push(
            text("工作区文件树")
                .size(12.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        );
    }

    header = header.push(space::horizontal());
    if ed.sidebar_tab == EditorSidebarTab::Explorer || !show_search_tab {
        header = header
            .push(tiny_action_btn(
                UiIcon::Plus,
                "",
                p,
                Message::Editor(EditorMessage::StartNewFile(String::new())),
            ))
            .push(tiny_action_btn(
                UiIcon::Folder,
                "",
                p,
                Message::Editor(EditorMessage::StartNewFolder(String::new())),
            ))
            .push(tiny_action_btn(
                UiIcon::Layers,
                "",
                p,
                Message::Editor(EditorMessage::CollapseAllDirs),
            ))
            .push(tiny_action_btn(
                UiIcon::Rewind,
                "",
                p,
                Message::Editor(EditorMessage::RefreshTree),
            ));
    }

    if show_search_tab && ed.sidebar_tab == EditorSidebarTab::Search {
        return container(
            column![header, view_global_search_tab(app, p)]
                .spacing(8)
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .padding([8, 8])
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .style(move |_| flat_surface(p.bg_paper, 12.0.into()))
        .into();
    }

    let filter_bar = row![
        text_input("筛选文件名（Ctrl+P 快速打开）…", &ed.tree_filter)
            .size(11.0)
            .padding([4, 8])
            .style(borderless_input(p))
            .on_input(|v| Message::Editor(EditorMessage::TreeFilterChanged(v))),
        button(ui_icon(UiIcon::Search, 12.5, rgba(p.brand_deep)))
            .padding([5, 7])
            .style(flat_button(p.brand_soft, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press(Message::Editor(EditorMessage::OpenQuickOpen)),
    ]
    .spacing(4)
    .align_y(Alignment::Center);

    let mut body = column![header, filter_bar]
        .spacing(6)
        .width(Length::Fill)
        .height(Length::Fill);

    if let Some(op) = &ed.inline_fs_op {
        body = body.push(view_inline_fs_bar(op, p));
    }

    // Selected entry contextual micro-actions (Rename / Reveal in Explorer / Delete)
    let action_target = ed
        .selected_tree_path
        .as_deref()
        .map(|s| (s, ed.selected_tree_is_dir))
        .or_else(|| app.active_preview_tab().map(|t| (t.path.as_str(), false)));
    if let Some((sel_path, is_dir)) = action_target {
        let sel_owned = sel_path.to_owned();
        let short_name = workspace_basename(sel_path);
        body = body.push(
            container(
                row![
                    container(
                        text(short_name)
                            .size(10.5)
                            .font(mono_font())
                            .wrapping(text::Wrapping::None)
                            .color(ink2),
                    )
                    .width(Length::Fill)
                    .clip(true),
                    button(
                        text("重命名")
                            .size(10.0)
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                    )
                    .padding([2, 5])
                    .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 5.0.into()))
                    .on_press(Message::Editor(EditorMessage::StartRename(sel_owned.clone()))),
                    button(
                        text("定位")
                            .size(10.0)
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                    )
                    .padding([2, 5])
                    .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 5.0.into()))
                    .on_press(Message::Editor(EditorMessage::RevealInSystemExplorer(
                        sel_owned.clone(),
                    ))),
                    button(
                        text("删除")
                            .size(10.0)
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(coral),
                    )
                    .padding([2, 5])
                    .style(flat_button(Color::TRANSPARENT, p.coral_soft, coral, 5.0.into()))
                    .on_press(Message::Editor(EditorMessage::RequestDeleteEntry(
                        sel_owned,
                        is_dir,
                    ))),
                ]
                .spacing(2)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .padding([3, 6])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 6.0.into())),
        );
    }

    let tree_rows: iced::widget::Column<'a, Message> = if !ed.tree_filter.trim().is_empty() {
        let mut col = column![].spacing(1).width(Length::Fill);
        if ed.tree_filter_hits.is_empty() {
            col = col.push(
                container(
                    text("没有匹配的工作区文件")
                        .size(11.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                )
                .padding([8, 8]),
            );
        } else {
            for hit in &ed.tree_filter_hits {
                let base = workspace_basename(hit);
                let parent = hit.rsplit_once('/').map_or("", |(d, _)| d);
                col = col.push(
                    button(
                        row![
                            material_file_icon(hit, 15.0),
                            text(base)
                                .size(11.5)
                                .font(semibold_font())
                                .wrapping(text::Wrapping::None)
                                .color(ink1),
                            text(parent)
                                .size(10.0)
                                .font(mono_font())
                                .wrapping(text::Wrapping::None)
                                .color(ink3),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                    )
                    .width(Length::Fill)
                    .padding([4, 8])
                    .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
                    .on_press(Message::PreviewFile(hit.clone())),
                );
            }
        }
        col
    } else {
        let root_rows = render_dir_rows(column![].spacing(1).width(Length::Fill), "", 0, app, p);
        if ed.dir_children.get("").is_none_or(|v| v.is_empty())
            && !ed.loading_dirs.contains("")
        {
            column![
                container(
                    text("工作区暂无文件，点击上方 + 文件 / + 目录 新建")
                        .size(11.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                )
                .padding([10, 8]),
            ]
            .width(Length::Fill)
        } else {
            root_rows
        }
    };

    body = body.push(
        paper_scroll(tree_rows, p)
            .width(Length::Fill)
            .height(Length::Fill),
    );

    container(body)
        .id(Id::new("preview-workspace-files"))
        .padding([8, 8])
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .style(move |_| flat_surface(p.bg_paper, 12.0.into()))
        .into()
}
