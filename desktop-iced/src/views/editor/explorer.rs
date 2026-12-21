//! True multi-level lazy workspace folder tree & global workspace full-text search
//! (Zed `project_panel` + VSCode Explorer/Search ergonomics).

use crate::icons::{UiIcon, material_file_icon, ui_icon};
use crate::kernel::{FileOpenKind, classify_file_open_kind, workspace_basename};
use crate::state::{AppRuntime, EditorMessage, EditorSidebarTab, InlineFsOp, Message};
use crate::theme::{Palette, borderless_input, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::{mono_font, semibold_font, ui_font};
use crate::widgets::leaf_dot;
use iced::widget::{Id, button, column, container, mouse_area, row, space, text, text_input};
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
                    .color(if entry.git_ignored { ink3 } else { ink1 }),
                space::horizontal(),
            ]
            .spacing(5)
            .align_y(Alignment::Center)
            .width(Length::Fill);

            if dir_dirty {
                r = r.push(leaf_dot(5.0, rgba(p.ochre)));
            }

            rows = rows.push(
                mouse_area(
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
                )
                .on_right_press(Message::Editor(EditorMessage::OpenTreeContextMenu {
                    path: entry.rel_path.clone(),
                    is_dir: true,
                })),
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
                    .color(if is_open_tab {
                        rgba(p.brand_deep)
                    } else if entry.git_ignored {
                        ink3
                    } else {
                        ink2
                    }),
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
                mouse_area(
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
                )
                .on_right_press(Message::Editor(EditorMessage::OpenTreeContextMenu {
                    path: entry.rel_path.clone(),
                    is_dir: false,
                })),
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

fn view_open_editors_section<'a>(app: &'a AppRuntime, p: Palette) -> Option<Element<'a, Message>> {
    if app.open_preview_tabs.is_empty() {
        return None;
    }
    let (ink1, ink2, ink3, brand_deep) = (
        rgba(p.ink_1),
        rgba(p.ink_2),
        rgba(p.ink_3),
        rgba(p.brand_deep),
    );
    let expanded = app.editor.open_editors_expanded;
    let hdr = button(
        row![
            text(if expanded { "▾" } else { "▸" })
                .size(10.0)
                .color(ink3),
            text(format!("打开的编辑器 ({})", app.open_preview_tabs.len()))
                .size(10.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            space::horizontal(),
        ]
        .spacing(4)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding([3, 4])
    .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 5.0.into()))
    .on_press(Message::Editor(EditorMessage::ToggleOpenEditorsSection));

    if !expanded {
        return Some(hdr.into());
    }

    let mut rows = column![hdr].spacing(1).width(Length::Fill);
    for (idx, tab) in app.open_preview_tabs.iter().take(12).enumerate() {
        let active = idx == app.active_preview_idx;
        let base = workspace_basename(&tab.path);
        let mut r = row![
            material_file_icon(&tab.path, 13.5),
            text(base)
                .size(11.3)
                .font(if active { semibold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { brand_deep } else { ink2 }),
            space::horizontal(),
        ]
        .spacing(5)
        .align_y(Alignment::Center)
        .width(Length::Fill);
        if tab.dirty {
            r = r.push(leaf_dot(5.0, rgba(p.ochre)));
        }
        rows = rows.push(
            row![
                button(r)
                    .width(Length::Fill)
                    .padding([3, 6])
                    .style(flat_button(
                        if active { p.brand_soft } else { Color::TRANSPARENT },
                        p.bg_tint_hover,
                        ink1,
                        5.0.into(),
                    ))
                    .on_press(Message::SelectPreviewTab(idx)),
                button(ui_icon(UiIcon::Close, 10.0, ink3))
                    .padding([3, 4])
                    .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 4.0.into()))
                    .on_press(Message::ClosePreviewTab(idx)),
            ]
            .spacing(2)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        );
    }

    Some(
        container(rows)
            .padding([3, 2])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid.scale_alpha(0.35), 7.0.into()))
            .into(),
    )
}

fn view_outline_section<'a>(app: &'a AppRuntime, p: Palette) -> Option<Element<'a, Message>> {
    let tab = app.active_preview_tab()?;
    if tab.is_image || tab.doc.as_ref().is_some_and(|d| d.binary) {
        return None;
    }
    let symbols = tab.code.outline();
    let (ink1, ink2, ink3, brand_deep) = (
        rgba(p.ink_1),
        rgba(p.ink_2),
        rgba(p.ink_3),
        rgba(p.brand_deep),
    );
    let expanded = app.editor.outline_expanded;
    let hdr = button(
        row![
            text(if expanded { "▾" } else { "▸" })
                .size(10.0)
                .color(ink3),
            text(format!("大纲 ({})", symbols.len()))
                .size(10.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            space::horizontal(),
        ]
        .spacing(4)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding([3, 4])
    .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 5.0.into()))
    .on_press(Message::Editor(EditorMessage::ToggleOutlineSection));

    if !expanded {
        return Some(hdr.into());
    }

    let mut list = column![].spacing(1).width(Length::Fill);
    if symbols.is_empty() {
        list = list.push(
            container(
                text("当前文件无可提取的符号大纲")
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([4, 6]),
        );
    } else {
        for sym in symbols.into_iter().take(60) {
            let line = sym.line;
            let path = tab.path.clone();
            list = list.push(
                button(
                    row![
                        container(
                            text(sym.kind)
                                .size(9.0)
                                .font(mono_font())
                                .color(brand_deep),
                        )
                        .padding([1, 4])
                        .style(move |_| flat_surface(p.brand_soft, 4.0.into())),
                        text(sym.name)
                            .size(11.0)
                            .font(mono_font())
                            .wrapping(text::Wrapping::None)
                            .color(ink2),
                        space::horizontal(),
                        text(format!("L{line}"))
                            .size(9.5)
                            .font(mono_font())
                            .color(ink3),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
                )
                .width(Length::Fill)
                .padding([3, 6])
                .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 5.0.into()))
                .on_press(Message::Editor(EditorMessage::JumpToLocation { path, line })),
            );
        }
    }

    Some(
        container(
            column![
                hdr,
                paper_scroll(list, p)
                    .width(Length::Fill)
                    .height(Length::Fixed(128.0)),
            ]
            .spacing(2),
        )
        .padding([3, 2])
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid.scale_alpha(0.35), 7.0.into()))
        .into(),
    )
}

/// Shared Zed/VSCode-style Explorer + Global Search panel, reused in BOTH:
/// 1) Right Inspector panel (in normal Chat mode)
/// 2) Full 3-column IDE Overview left sidebar ("坐在编辑器上的 Agent")
pub fn view_explorer_panel<'a>(
    app: &'a AppRuntime,
    p: Palette,
    show_search_tab: bool,
) -> Element<'a, Message> {
    let (ink1, ink3) = (rgba(p.ink_1), rgba(p.ink_3));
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
        let git_dirty_cnt = app
            .git
            .snapshot
            .as_ref()
            .map(|s| s.status.len())
            .unwrap_or_else(|| {
                ed.git_status
                    .values()
                    .filter(|&&c| c != 'm')
                    .count()
            });
        let git_tab_label = if git_dirty_cnt > 0 {
            format!("Git ({git_dirty_cnt})")
        } else {
            "Git".to_string()
        };
        let git_active = ed.sidebar_tab == EditorSidebarTab::SourceControl;
        let git_btn = button(
            text(git_tab_label)
                .size(11.0)
                .font(if git_active { semibold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if git_active { ink1 } else { ink3 }),
        )
        .padding([3, 7])
        .style(flat_button(
            if git_active { p.bg_paper } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink1,
            6.0.into(),
        ))
        .on_press(Message::Editor(EditorMessage::SetSidebarTab(
            EditorSidebarTab::SourceControl,
        )));

        header = header.push(
            container(
                row![
                    tab_btn(EditorSidebarTab::Explorer, "文件"),
                    tab_btn(EditorSidebarTab::Search, "搜索"),
                    git_btn,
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
            column![header, super::search_panel::view_global_search_tab(app, p)]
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

    if show_search_tab && ed.sidebar_tab == EditorSidebarTab::SourceControl {
        return container(
            column![header, super::scm_panel::view_scm_sidebar_tab(app, p)]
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

    if show_search_tab && let Some(open_sec) = view_open_editors_section(app, p) {
        body = body.push(open_sec);
    }

    if let Some(op) = &ed.inline_fs_op {
        body = body.push(view_inline_fs_bar(op, p));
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
                    mouse_area(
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
                    )
                    .on_right_press(Message::Editor(EditorMessage::OpenTreeContextMenu {
                        path: hit.clone(),
                        is_dir: false,
                    })),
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

    if show_search_tab && let Some(outline_sec) = view_outline_section(app, p) {
        body = body.push(outline_sec);
    }

    container(body)
        .id(Id::new("preview-workspace-files"))
        .padding([8, 8])
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .style(move |_| flat_surface(p.bg_paper, 12.0.into()))
        .into()
}
