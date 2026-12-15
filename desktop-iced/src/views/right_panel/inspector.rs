//! Right Tonal Inspector (`预览 | 变更` — exact React `CodexRightPanel.tsx`),
//! interactive `FlowView` canvas, and detachable `BlueprintObserver` drawer —
//! all in Pure Paper Flat style.

use crate::icons::{UiIcon, material_file_icon, ui_icon};
use crate::kernel::{
    DiffLineKind, compute_diff_render_lines, strip_verbatim_prefix, workspace_basename,
};
use crate::markdown_view::{MarkdownMedia, render_markdown};
use crate::preview_syntax;
use crate::views::preview_editor::{self, INSET, LINE_HEIGHT, NumberedEditor};
use crate::state::*;
use crate::text_cache::MacTextCache;
use crate::theme::*;
use crate::views::{
    bold_font, mono_font, semibold_font, ui_font,
};
use crate::widgets::leaf_dot;
use crate::workspace_columns::{MIN_CENTER_LAYOUT, MIN_INSPECTOR_WIDTH, MIN_SIDEBAR_WIDTH};
use iced::widget::{
    Id, button, column, container, image, pane_grid, row, scrollable, space, svg, text,
    text_editor,
};
use iced::{Alignment, Background, Border, Color, ContentFit, Element, Length, Padding, Theme};
use iced_highlighter::Highlighter;

use super::observer::view_observer_body;

fn preview_code_editor_style(
    p: Palette,
) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    move |_theme, _status| text_editor::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: 10.0.into(),
        },
        placeholder: ink3,
        value: ink1,
        selection: p.brand_soft,
    }
}

pub use preview_editor::LINE_HEIGHT as PREVIEW_CODE_LINE_HEIGHT;

pub fn preview_code_scroll_id() -> Id {
    Id::new("right_preview_code_scroll")
}

fn is_markdown_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".md") || lower.ends_with(".markdown") || lower.ends_with(".mdx")
}

fn truncate_tab_label(name: &str, max_chars: usize) -> String {
    let count = name.chars().count();
    if count <= max_chars {
        name.to_string()
    } else {
        let mut s: String = name.chars().take(max_chars.saturating_sub(1)).collect();
        s.push('…');
        s
    }
}

// =========================================================================
// T13 & T14 · REACT-ALIGNED `CodexRightPanel` (`预览 | 变更`) + `FilePreviewPane`
// =========================================================================

pub fn view_right_inspector<'a>(
    app: &'a AppRuntime,
    p: Palette,
    cache: &MacTextCache,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);

    let ws = app.active_session_workspace();
    let project_name = if ws.trim().is_empty() {
        "工作区".to_string()
    } else {
        workspace_basename(&ws)
    };

    // Segmented 2-mode pill (`预览` | `变更`) matching React `CodexRightPanel.tsx`
    let mode_btn = |tab: InspectorTab, label: &'static str| {
        let active = app.inspector_tab == tab;
        button(
            text(label)
                .size(11.5)
                .font(if active { semibold_font() } else { ui_font() })
                .shaping(text::Shaping::Advanced)
                .color(if active { ink1 } else { ink3 }),
        )
        .padding([4, 11])
        .style(flat_button(
            if active { p.bg_paper } else { Color::TRANSPARENT },
            if active { p.bg_paper } else { p.bg_tint_hover },
            ink1,
            7.0.into(),
        ))
        .on_press(Message::SelectInspectorTab(tab))
    };

    // Segmented mode pill (`预览` | `变更`, plus `观察者` ONLY while Observer is switched ON for this session)
    let mut mode_row = row![
        mode_btn(InspectorTab::Preview, "预览"),
        mode_btn(InspectorTab::Changes, "变更"),
    ]
    .spacing(2);
    if app.observer_enabled_for_active() {
        let obs_active = app.inspector_tab == InspectorTab::Observer;
        let has_sug = app
            .observer
            .state
            .as_ref()
            .and_then(|s| {
                s.link.latest_suggestion.as_ref().map(|sug| {
                    !s.link
                        .dismissed_suggestion_ids
                        .iter()
                        .any(|id| id == &sug.id)
                })
            })
            .unwrap_or(false);
        let dot_c = if has_sug {
            rgba(p.ochre)
        } else {
            brand
        };
        mode_row = mode_row.push(
            button(
                row![
                    leaf_dot(5.5, dot_c),
                    text("观察者")
                        .size(11.5)
                        .font(if obs_active { semibold_font() } else { ui_font() })
                        .shaping(text::Shaping::Advanced)
                        .color(if obs_active { ink1 } else { ink3 }),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .padding([4, 10])
            .style(flat_button(
                if obs_active { p.bg_paper } else { Color::TRANSPARENT },
                if obs_active { p.bg_paper } else { p.bg_tint_hover },
                ink1,
                7.0.into(),
            ))
            .on_press(Message::SelectInspectorTab(InspectorTab::Observer)),
        );
    }

    let mode_switch = container(mode_row)
        .padding(3)
        .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into()));

    let header = container(
        row![
            row![
                ui_icon(UiIcon::Folder, 14.5, ink2),
                text(project_name)
                    .size(12.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            ]
            .spacing(7)
            .align_y(Alignment::Center)
            .width(Length::Fill),
            mode_switch,
            button(
                container(ui_icon(UiIcon::Close, 14.0, ink2))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .width(Length::Fixed(26.0))
            .height(Length::Fixed(26.0))
            .padding(0)
            .style(flat_button(
                Color::TRANSPARENT,
                p.bg_tint_hover,
                ink1,
                7.0.into(),
            ))
            .on_press(Message::ToggleRightPanel),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .height(Length::Fixed(52.0))
    .width(Length::Fill)
    .padding(Padding::from([0, 14]))
    .align_y(Alignment::Center);

    let effective_tab = if app.inspector_tab == InspectorTab::Observer
        && !app.observer_enabled_for_active()
    {
        InspectorTab::Preview
    } else {
        app.inspector_tab
    };

    let body: Element<'a, Message> = match effective_tab {
        InspectorTab::Observer => view_observer_body(app, p, cache),
        InspectorTab::Changes => view_changes(app, p),
        InspectorTab::Preview => view_preview(app, p, cache, app.workspace_columns().right.max(MIN_INSPECTOR_WIDTH)),
    };

    let body_wrap = container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding {
            top: 4.0,
            right: 14.0,
            bottom: 14.0,
            left: 14.0,
        });

    container(
        column![header, body_wrap]
            .spacing(0)
            .width(Length::Fill)
            .height(Length::Fill),
    )
        .width(Length::Fixed(app.workspace_columns().right.max(MIN_INSPECTOR_WIDTH)))
        .height(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()))
        .into()
}

fn view_preview<'a>(app: &'a AppRuntime, p: Palette, cache: &MacTextCache, panel_width: f32) -> Element<'a, Message> {
    let (ink1, ink2, ink3) = (rgba(p.ink_1), rgba(p.ink_2), rgba(p.ink_3));
    let (brand, brand_deep, coral) = (rgba(p.brand), rgba(p.brand_deep), rgba(p.coral));
    let active_tab = app.active_preview_tab();
    let mut col = column![].spacing(8).width(Length::Fill).height(Length::Fill);

    // 1. G07 Horizontal scrollable pure-paper multi-tab bar
    if !app.open_preview_tabs.is_empty() {
        let mut tabs_row = row![].spacing(5).align_y(Alignment::Center);
        for (idx, tab) in app.open_preview_tabs.iter().enumerate() {
            let is_active = idx == app.active_preview_idx;
            let base = workspace_basename(&tab.path);
            let label = truncate_tab_label(&base, 14);
            let mut pill_row = row![
                material_file_icon(&tab.path, 16.0),
                text(label)
                    .size(11.5)
                    .font(if is_active {
                        semibold_font()
                    } else {
                        ui_font()
                    })
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if is_active { ink1 } else { ink2 }),
            ]
            .spacing(5)
            .align_y(Alignment::Center);

            if tab.dirty {
                pill_row = pill_row.push(leaf_dot(5.5, rgba(p.ochre)));
            }

            if let Some((start, end)) = tab.highlight_lines {
                let badge_txt = if start == end {
                    format!("L{start}")
                } else {
                    format!("L{start}-{end}")
                };
                pill_row = pill_row.push(
                    container(
                        text(badge_txt)
                            .size(9.5)
                            .font(mono_font())
                            .wrapping(text::Wrapping::None)
                            .color(brand_deep),
                    )
                    .padding([1, 5])
                    .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
                );
            }

            let select_btn = button(pill_row)
                .padding([5, 7])
                .style(flat_button(
                    Color::TRANSPARENT,
                    Color::TRANSPARENT,
                    ink1,
                    8.0.into(),
                ))
                .on_press(Message::SelectPreviewTab(idx));

            let close_btn = button(
                container(ui_icon(UiIcon::Close, 10.5, ink3))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .width(Length::Fixed(18.0))
            .height(Length::Fixed(18.0))
            .padding(0)
            .style(flat_button(
                Color::TRANSPARENT,
                p.bg_tint_hover,
                ink2,
                999.0.into(),
            ))
            .on_press(Message::ClosePreviewTab(idx));

            tabs_row = tabs_row.push(
                container(
                    row![select_btn, close_btn]
                        .spacing(2)
                        .align_y(Alignment::Center),
                )
                .padding(Padding {
                    top: 1.0,
                    right: 5.0,
                    bottom: 1.0,
                    left: 2.0,
                })
                .style(move |_| {
                    flat_surface(
                        if is_active {
                            p.bg_paper
                        } else {
                            p.bg_tint_solid
                        },
                        10.0.into(),
                    )
                }),
            );
        }
        col = col.push(
            paper_scroll_x(
                tabs_row.padding(Padding {
                    bottom: 4.0,
                    ..Padding::ZERO
                }),
                p,
            )
            .width(Length::Fill),
        );
    }

    // 2. Active tab toolbar (文件树切换 | path | #L range | Markdown toggle | Find | Save | Download | Refresh | 编辑器模式)
    let mut toolbar = row![].spacing(5).align_y(Alignment::Center);
    if !app.editor_overview && active_tab.is_some() {
        let tree_on = app.editor.right_show_explorer;
        toolbar = toolbar.push(
            button(
                row![
                    ui_icon(UiIcon::Folder, 12.0, if tree_on { brand_deep } else { ink2 }),
                    text("文件树")
                        .size(10.5)
                        .font(if tree_on { semibold_font() } else { ui_font() })
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(if tree_on { brand_deep } else { ink2 }),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([3, 8])
            .style(flat_button(
                if tree_on { p.brand_soft } else { p.bg_paper },
                p.bg_tint_hover,
                ink1,
                capsule_cut_radius(),
            ))
            .on_press(Message::Editor(EditorMessage::ToggleRightExplorer)),
        );
    }
    if let Some(tab) = active_tab
        && !(app.editor.right_show_explorer && !app.editor_overview)
    {
        let path_display = truncate_tab_label(&tab.path, 20);
        toolbar = toolbar.push(
            container(
                text(path_display)
                    .size(11.0)
                    .font(mono_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .width(Length::Fill)
            .clip(true),
        );
        if let Some((start, end)) = tab.highlight_lines {
            let loc = if start == end {
                format!("L{start}")
            } else {
                format!("L{start}-{end}")
            };
            toolbar = toolbar.push(
                container(
                    text(loc)
                        .size(10.0)
                        .font(mono_font())
                        .wrapping(text::Wrapping::None)
                        .color(brand_deep),
                )
                .padding([2, 6])
                .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
            );
        }

        if !tab.is_image && tab.doc.as_ref().is_some_and(|d| !d.binary) {
            if is_markdown_path(&tab.path) {
                toolbar = toolbar.push(
                    button(
                        text(if tab.markdown_source {
                            "渲染"
                        } else {
                            "编辑源码"
                        })
                        .size(10.5)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    )
                    .padding([3, 8])
                    .style(flat_button(
                        p.bg_paper,
                        p.bg_tint_hover,
                        ink1,
                        capsule_cut_radius(),
                    ))
                    .on_press(Message::TogglePreviewMarkdown),
                );
            }

            toolbar = toolbar.push(
                button(
                    container(ui_icon(UiIcon::Search, 12.0, if app.editor.find_open { brand_deep } else { ink2 }))
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .align_x(Alignment::Center)
                        .align_y(Alignment::Center),
                )
                .width(Length::Fixed(24.0))
                .height(Length::Fixed(24.0))
                .padding(0)
                .style(flat_button(
                    if app.editor.find_open { p.brand_soft } else { p.bg_paper },
                    p.bg_tint_hover,
                    ink1,
                    7.0.into(),
                ))
                .on_press(Message::Editor(EditorMessage::OpenFind { with_replace: false })),
            );

            if tab.dirty || tab.saving {
                toolbar = toolbar.push(
                    button(
                        text(if tab.saving { "保存中…" } else { "保存" })
                            .size(10.5)
                            .font(bold_font())
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(p.brand_ink),
                    )
                    .padding([3, 10])
                    .style(flat_button(
                        brand,
                        brand_deep,
                        p.brand_ink,
                        capsule_cut_radius(),
                    ))
                    .on_press(Message::PreviewSaveActiveFile),
                );
            }
        }

        let tab_dl_source = if let Some(img_path) = tab.image_path.clone() {
            crate::kernel::DownloadAssetSource::LocalFile {
                path: img_path,
                suggested_name: Some(workspace_basename(&tab.path)),
            }
        } else {
            crate::kernel::DownloadAssetSource::WorkspaceFile {
                workspace_root: app.active_session_workspace(),
                task_id: app.active_task_id.clone(),
                path: tab.path.clone(),
                suggested_name: Some(workspace_basename(&tab.path)),
            }
        };

        toolbar = toolbar.push(
            button(
                row![
                    ui_icon(UiIcon::Download, 11.5, brand_deep),
                    text("下载")
                        .size(10.5)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([3, 8])
            .style(flat_button(
                p.brand_soft,
                p.bg_tint_hover,
                brand_deep,
                capsule_cut_radius(),
            ))
            .on_press(Message::DownloadAsset(tab_dl_source)),
        );

        toolbar = toolbar.push(
            button(
                container(ui_icon(UiIcon::Copy, 12.0, ink2))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .width(Length::Fixed(24.0))
            .height(Length::Fixed(24.0))
            .padding(0)
            .style(flat_button(
                p.bg_paper,
                p.bg_tint_hover,
                ink1,
                7.0.into(),
            ))
            .on_press(Message::CopyToClipboard(
                tab.path.clone(),
                "已复制文件路径".into(),
            )),
        );

        toolbar = toolbar.push(
            button(
                text("刷新")
                    .size(10.5)
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([3, 8])
            .style(flat_button(
                p.brand_soft,
                p.bg_tint_hover,
                brand_deep,
                capsule_cut_radius(),
            ))
            .on_press(Message::RefreshActivePreviewTab),
        );
    } else {
        toolbar = toolbar.push(
            text("工作区文件")
                .size(12.0)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        );
        toolbar = toolbar.push(space::horizontal());
    }
    if !app.editor_overview {
        toolbar = toolbar.push(
            button(
                text("编辑器模式")
                    .size(10.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([3, 9])
            .style(flat_button(
                p.brand_soft,
                p.bg_tint_hover,
                brand_deep,
                capsule_cut_radius(),
            ))
            .on_press(Message::ToggleEditorOverview),
        );
    }
    col = col.push(toolbar);

    // 3. Preview body (Multi-level Explorer | Inline Image | Markdown Render | Zed/VSCode Code Editor)
    if let Some(tab) = active_tab
        && !(app.editor.right_show_explorer && !app.editor_overview)
    {
        if tab.is_image {
            let img_stage: Element<'a, Message> = if let Some(img_path) = &tab.image_path {
                let lb_item = LightboxItem {
                    title: workspace_basename(&tab.path),
                    subtitle: tab.path.clone(),
                    path: img_path.clone(),
                    task_id: app.active_task_id.clone(),
                };
                let img_el: Element<'a, Message> = if tab.is_svg {
                    svg(svg::Handle::from_path(img_path))
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .content_fit(ContentFit::Contain)
                        .into()
                } else {
                    image(image::Handle::from_path(img_path))
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .content_fit(ContentFit::Contain)
                        .into()
                };
                let mut action_row = row![
                    text(workspace_basename(&tab.path))
                        .size(11.5)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    space::horizontal(),
                ]
                .spacing(8)
                .align_y(Alignment::Center);
                if tab.is_svg {
                    let design_path = strip_verbatim_prefix(&img_path.to_string_lossy())
                        .replace('\\', "/");
                    action_row = action_row.push(
                        button(
                            text("在绘图工作台打开")
                                .size(11.0)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(brand_deep),
                        )
                        .padding([5, 11])
                        .style(flat_button(
                            p.brand_soft,
                            p.bg_tint_hover,
                            brand_deep,
                            capsule_cut_radius(),
                        ))
                        .on_press(Message::Design(DesignMessage::Enter(Some(design_path)))),
                    );
                }
                action_row = action_row
                    .push(
                        button(
                            row![
                                ui_icon(UiIcon::Download, 12.0, brand_deep),
                                text("下载图片")
                                    .size(11.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(brand_deep),
                            ]
                            .spacing(4)
                            .align_y(Alignment::Center),
                        )
                        .padding([5, 11])
                        .style(flat_button(
                            p.brand_soft,
                            p.bg_tint_hover,
                            brand_deep,
                            capsule_cut_radius(),
                        ))
                        .on_press(Message::DownloadAsset(
                            crate::kernel::DownloadAssetSource::LocalFile {
                                path: img_path.clone(),
                                suggested_name: Some(workspace_basename(&tab.path)),
                            },
                        )),
                    )
                    .push(
                        button(
                            text("在灯箱中放大")
                                .size(11.0)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(p.brand_ink),
                        )
                        .padding([5, 12])
                        .style(flat_button(
                            brand,
                            brand_deep,
                            p.brand_ink,
                            capsule_cut_radius(),
                        ))
                        .on_press(Message::OpenLightbox {
                            items: vec![lb_item],
                            index: 0,
                        }),
                    );
                column![
                    container(img_el)
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .padding(12)
                        .align_x(Alignment::Center)
                        .align_y(Alignment::Center)
                        .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into())),
                    action_row,
                ]
                .spacing(10)
                .height(Length::Fill)
                .into()
            } else {
                container(
                    column![
                        ui_icon(UiIcon::Doc, 22.0, ink3),
                        text("无法定位本地图片文件")
                            .size(12.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    ]
                    .spacing(8)
                    .align_x(Alignment::Center),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .into()
            };
            col = col.push(
                container(img_stage)
                    .padding(12)
                    .width(Length::Fill)
                    .height(Length::FillPortion(7))
                    .style(move |_| flat_surface(p.bg_paper, 14.0.into())),
            );
        } else if tab.loading {
            col = col.push(
                container(
                    text("正在读取文件…")
                        .size(12.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                )
                .width(Length::Fill)
                .height(Length::FillPortion(7))
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| flat_surface(p.bg_paper, 14.0.into())),
            );
        } else if let Some(err) = &tab.error {
            col = col.push(
                container(
                    column![
                        text("预览读取失败")
                            .size(12.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(coral),
                        text(err.clone())
                            .size(11.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    ]
                    .spacing(6)
                    .align_x(Alignment::Center),
                )
                .padding(16)
                .width(Length::Fill)
                .height(Length::FillPortion(7))
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| flat_surface(p.bg_paper, 14.0.into())),
            );
        } else if let Some(doc) = &tab.doc {
            if doc.binary {
                col = col.push(
                    container(
                        column![
                            ui_icon(UiIcon::Doc, 22.0, ink3),
                            text(format!("二进制文件（{} 字节），暂不支持文本预览", doc.bytes))
                                .size(12.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                            button(
                                row![
                                    ui_icon(UiIcon::Download, 13.0, p.brand_ink),
                                    text("下载文件")
                                        .size(11.5)
                                        .font(semibold_font())
                                        .shaping(text::Shaping::Advanced)
                                        .color(p.brand_ink),
                                ]
                                .spacing(5)
                                .align_y(Alignment::Center),
                            )
                            .padding([6, 14])
                            .style(flat_button(
                                brand,
                                brand_deep,
                                p.brand_ink,
                                capsule_cut_radius(),
                            ))
                            .on_press(Message::DownloadAsset(
                                crate::kernel::DownloadAssetSource::WorkspaceFile {
                                    workspace_root: app.active_session_workspace(),
                                    task_id: app.active_task_id.clone(),
                                    path: tab.path.clone(),
                                    suggested_name: Some(workspace_basename(&tab.path)),
                                },
                            )),
                        ]
                        .spacing(8)
                        .align_x(Alignment::Center),
                    )
                    .padding(16)
                    .width(Length::Fill)
                    .height(Length::FillPortion(7))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(move |_| flat_surface(p.bg_paper, 14.0.into())),
                );
            } else if is_markdown_path(&tab.path) && !tab.markdown_source {
                let md_el = render_markdown(
                    &tab.editor.text(),
                    (panel_width - 54.0).max(180.0),
                    p,
                    cache,
                    MarkdownMedia { workspace: &app.active_session_workspace(), document: Some(&tab.path), visual_cache: None, task_id: None },
                    |code| Message::CopyToClipboard(code, "已复制代码".into()),
                    Message::OpenLink,
                );
                col = col.push(
                    container(paper_scroll(md_el, p).width(Length::Fill).height(Length::Fill))
                        .padding(12)
                        .width(Length::Fill)
                        .height(Length::FillPortion(7))
                        .style(move |_| flat_surface(p.bg_paper, 14.0.into())),
                );
        } else {
            let count = tab.editor.line_count().max(1);
            let gutter = preview_editor::gutter_width(count);
            let font_sz = app.editor.font_size.clamp(10.0, 20.0);
            let wrap = app.editor.word_wrap;
            let char_w = font_sz * 0.64;
            let width = if wrap {
                (panel_width - 40.0).max(240.0)
            } else {
                (tab.editor_columns as f32 * char_w + gutter + 2.0 * INSET)
                    .max(panel_width - 40.0)
            };
            let editor = text_editor(&tab.editor)
                .font(mono_font())
                .size(font_sz)
                .line_height(text::LineHeight::Absolute(iced::Pixels(LINE_HEIGHT)))
                .wrapping(if wrap {
                    text::Wrapping::WordOrGlyph
                } else {
                    text::Wrapping::None
                })
                .width(width)
                .height(Length::Fixed(count as f32 * LINE_HEIGHT + 2.0 * INSET))
                .padding(Padding { left: gutter + INSET, ..Padding::new(INSET) })
                .style(preview_code_editor_style(p))
                .key_binding(preview_editor_binding)
                .highlight_with::<Highlighter>(
                    preview_syntax::settings(&tab.path, app.tone.is_dark()),
                    preview_syntax::editor_format,
                );
            let editor = editor.on_action(Message::PreviewEditorAction);
            let numbered = NumberedEditor {
                editor: editor.into(), count, marked: tab.highlight_lines,
                viewport: &tab.editor_viewport, palette: p,
            };
            let scroller = scrollable(numbered.into_element())
                .id(preview_code_scroll_id())
                .direction(scrollable::Direction::Both {
                    vertical: scrollable::Scrollbar::new().width(8).scroller_width(6),
                    horizontal: scrollable::Scrollbar::new().width(8).scroller_width(6),
                })
                .style(paper_scrollbar_style(p))
                .width(Length::Fill)
                .height(Length::Fill);

            let mut editor_pane = column![crate::views::editor::view_breadcrumbs(&tab.path, p)]
                .spacing(5)
                .width(Length::Fill)
                .height(Length::Fill);
            if app.editor.find_open {
                editor_pane = editor_pane.push(crate::views::editor::view_find_replace_bar(app, p));
            }
            if app.editor.goto_line_open {
                editor_pane = editor_pane.push(crate::views::editor::view_goto_line_bar(app, count, p));
            }
            editor_pane = editor_pane
                .push(
                    container(scroller)
                        .clip(true)
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .style(move |_| flat_surface(p.bg_paper, 8.0.into())),
                )
                .push(crate::views::editor::view_status_bar(app, tab, p));
            col = col.push(editor_pane);
        }
        }
    } else if app.editor_overview {
        col = col.push(
            container(
                column![
                    ui_icon(UiIcon::Folder, 24.0, ink3),
                    text("从左侧文件树选择文件，或按 Ctrl+P 快速打开")
                        .size(12.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    row![
                        button(
                            text("快速打开文件 (Ctrl+P)")
                                .size(11.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(p.brand_ink),
                        )
                        .padding([6, 14])
                        .style(flat_button(brand, brand_deep, p.brand_ink, capsule_cut_radius()))
                        .on_press(Message::Editor(EditorMessage::OpenQuickOpen)),
                        inspector_command(
                            "全局搜索 (Ctrl+Shift+F)",
                            Message::Editor(EditorMessage::SetSidebarTab(EditorSidebarTab::Search)),
                            p,
                        ),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                ]
                .spacing(10)
                .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
        );
    } else {
        col = col.push(crate::views::editor::view_explorer_panel(app, p, true));
    }
    col.into()
}

fn view_changes(app: &AppRuntime, p: Palette) -> Element<'_, Message> {
    let ink2 = rgba(p.ink_2);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let total_added: usize = app
        .cached_changes
        .iter()
        .flat_map(|t| t.files.iter())
        .map(|f| f.added)
        .sum();
    let total_deleted: usize = app
        .cached_changes
        .iter()
        .flat_map(|t| t.files.iter())
        .map(|f| f.deleted)
        .sum();

    let mut col = column![
        row![
            text("各轮改动累计")
                .size(12.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink2),
            space::horizontal(),
            container(
                text(format!("+{total_added}"))
                    .size(11.0)
                    .font(mono_font())
                    .color(brand_deep),
            )
            .padding([2, 7])
            .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
            container(
                text(format!("-{total_deleted}"))
                    .size(11.0)
                    .font(mono_font())
                    .color(coral),
            )
            .padding([2, 7])
            .style(move |_| flat_surface(p.coral_soft, 999.0.into())),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    ]
    .spacing(12)
    .height(Length::Fill);

    let content = if let Some(diff) = &app.active_diff {
        vertical_pair(&app.inspector_changes_stack, Message::ResizeInspectorChanges, p,
            || view_file_diff(diff, p), || view_change_list(app, p))
    } else {
        view_change_list(app, p)
    };
    col = col.push(content);
    col.into()
}

fn view_file_diff(diff: &crate::kernel::FileDiff, p: Palette) -> Element<'_, Message> {
    let (ink1, ink2, ink3) = (rgba(p.ink_1), rgba(p.ink_2), rgba(p.ink_3));
    let (brand_deep, coral) = (rgba(p.brand_deep), rgba(p.coral));
    let lines = compute_diff_render_lines(
        &diff.old_text,
        diff.new_text.as_deref().unwrap_or(""),
    );
    let mut dcol = column![].spacing(2);
    for line in lines.iter().take(400) {
        let (prefix, fg, bg) = match line.kind {
            DiffLineKind::Added => ("+", brand_deep, Some(p.brand_mist)),
            DiffLineKind::Deleted => ("-", coral, Some(p.coral_soft)),
            DiffLineKind::Context => (" ", ink2, None),
            DiffLineKind::HunkHeader => ("", ink3, None),
        };
        let row_el = text(format!("{prefix}{}", line.text))
            .size(11.0)
            .font(mono_font())
            .shaping(text::Shaping::Advanced)
            .color(fg);
        if let Some(bg_c) = bg {
            dcol = dcol.push(
                container(row_el)
                    .width(Length::Fill)
                    .padding([1, 5])
                    .style(move |_| flat_surface(bg_c, 4.0.into())),
            );
        } else {
            dcol = dcol.push(row_el);
        }
    }
        container(
            column![
                row![
                    material_file_icon(&diff.path, 16.0),
                    text(diff.path.clone())
                        .size(11.5)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .color(ink1),
                    space::horizontal(),
                    button(
                        text("打开")
                            .size(10.5)
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([2, 8])
                    .style(flat_button(
                        p.brand_soft,
                        p.bg_tint_hover,
                        brand_deep,
                        6.0.into(),
                    ))
                    .on_press(Message::PreviewFile(diff.path.clone())),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                paper_scroll(dcol, p)
                    .width(Length::Fill)
                    .height(Length::Fill),
            ]
            .spacing(8),
        )
        .padding(12)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| flat_surface(p.bg_paper, 14.0.into())).into()
}

fn view_change_list(app: &AppRuntime, p: Palette) -> Element<'_, Message> {
    let brand = rgba(p.brand);
    let (ink1, ink2, ink3) = (rgba(p.ink_1), rgba(p.ink_2), rgba(p.ink_3));
    let coral = rgba(p.coral);
    let tid = app.active_task_id.clone().unwrap_or_default();
    let mut col = column![].height(Length::Fill);
    if app.cached_changes.is_empty() {
        col = col.push(
            container(
                column![
                    ui_icon(UiIcon::Doc, 22.0, ink3),
                    text("尚未记录到文件变更")
                        .size(12.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(8)
                .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(move |_| flat_surface(p.bg_paper, 14.0.into())),
        );
    } else {
        let mut turns_col = column![].spacing(10);
        for tc in app.cached_changes.iter().rev() {
            let turn_num = tc.turn;
            let mut card_rows = column![
                row![
                    text(format!("第 {turn_num} 轮"))
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    text(format!("{} 个文件", tc.files.len()))
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                    space::horizontal(),
                    button(
                        row![
                            text("撤销")
                                .size(10.5)
                                .shaping(text::Shaping::Advanced)
                                .color(coral),
                            ui_icon(UiIcon::Rewind, 10.5, coral),
                        ]
                        .spacing(3)
                        .align_y(Alignment::Center),
                    )
                    .padding([2, 6])
                    .style(flat_button(
                        Color::TRANSPARENT,
                        p.coral_soft,
                        coral,
                        6.0.into(),
                    ))
                    .on_press(Message::RequestConfirm(ConfirmDialogState {
                        title: format!("撤销第 {turn_num} 轮文件改动？"),
                        body: "将恢复该轮次中修改过的工作区文件。".into(),
                        confirm_label: "确认撤销".into(),
                        action: ConfirmAction::UndoTurnChanges(tid.clone(), turn_num),
                    })),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            ]
            .spacing(4);

            for f in &tc.files {
                let active = f.path == app.selected_diff_path;
                let norm = f.path.replace('\\', "/");
                let name = norm.rsplit('/').next().unwrap_or(&norm);
                card_rows = card_rows.push(
                    row![
                        button(
                            row![
                                material_file_icon(&f.path, 16.0),
                                text(name.to_string())
                                    .size(11.5)
                                    .font(if active { semibold_font() } else { mono_font() })
                                    .wrapping(text::Wrapping::None)
                                    .color(if active { ink1 } else { ink2 }),
                                space::horizontal(),
                                text(format!("+{}", f.added))
                                    .size(10.5)
                                    .font(mono_font())
                                    .color(brand),
                                text(format!("-{}", f.deleted))
                                    .size(10.5)
                                    .font(mono_font())
                                    .color(coral),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center)
                            .width(Length::Fill),
                        )
                        .width(Length::Fill)
                        .padding([5, 8])
                        .style(flat_button(
                            if active { p.brand_soft } else { Color::TRANSPARENT },
                            p.bg_tint_hover,
                            ink1,
                            8.0.into(),
                        ))
                        .on_press(Message::SelectDiffFile(turn_num, f.path.clone())),
                        button(
                            text("预览")
                                .size(10.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        )
                        .padding([4, 7])
                        .style(flat_button(
                            Color::TRANSPARENT,
                            p.bg_tint_hover,
                            ink1,
                            6.0.into(),
                        ))
                        .on_press(Message::PreviewFile(f.path.clone())),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                );
            }

            turns_col = turns_col.push(
                container(card_rows)
                    .padding(Padding::from([10, 12]))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 14.0.into())),
            );
        }


        col = col.push(
            paper_scroll(
                turns_col.padding(Padding {
                    right: 6.0,
                    ..Padding::ZERO
                }),
                p,
            )
            .height(Length::Fill),
        );
    }

    col.into()
}

fn vertical_pair<'a>(
    grid: &'a pane_grid::State<bool>,
    on_resize: fn(pane_grid::ResizeEvent) -> Message,
    p: Palette,
    top: impl Fn() -> Element<'a, Message>,
    bottom: impl Fn() -> Element<'a, Message>,
) -> Element<'a, Message> {
    pane_grid(grid, |_, upper, _| pane_grid::Content::new(if *upper { top() } else { bottom() }))
        .width(Length::Fill).height(Length::Fill).spacing(9).min_size(100)
        .on_resize(5, on_resize)
        .style(move |theme| {
            let mut style = <Theme as pane_grid::Catalog>::style(theme, &<Theme as pane_grid::Catalog>::default());
            style.hovered_split = pane_grid::Line { color: rgba(p.brand), width: 2.0 };
            style.picked_split = style.hovered_split;
            style
        }).into()
}

fn inspector_command<'a>(label: &'static str, message: Message, p: Palette) -> Element<'a, Message> {
    button(text(label).size(11.0).shaping(text::Shaping::Advanced).color(rgba(p.ink_2)))
        .padding([4, 8]).style(flat_button(p.bg_paper, p.bg_tint_hover, rgba(p.ink_1), 6.0.into()))
        .on_press(message).into()
}

fn preview_editor_binding(key: text_editor::KeyPress) -> Option<text_editor::Binding<Message>> {
    use iced::keyboard::{Key, key::Named};
    use text_editor::Binding;
    if matches!(key.status, text_editor::Status::Focused { .. }) {
        match key.key.as_ref() {
            Key::Character(c) if c.eq_ignore_ascii_case("s") && key.modifiers.command() => {
                return Some(Binding::Custom(Message::PreviewSaveActiveFile));
            }
            Key::Character(c) if c.eq_ignore_ascii_case("f") && key.modifiers.command() => {
                return Some(Binding::Custom(Message::Editor(EditorMessage::OpenFind {
                    with_replace: false,
                })));
            }
            Key::Character(c) if c.eq_ignore_ascii_case("h") && key.modifiers.command() => {
                return Some(Binding::Custom(Message::Editor(EditorMessage::OpenFind {
                    with_replace: true,
                })));
            }
            Key::Character(c) if c.eq_ignore_ascii_case("g") && key.modifiers.command() => {
                return Some(Binding::Custom(Message::Editor(EditorMessage::OpenGotoLine)));
            }
            Key::Character(c) if c.eq_ignore_ascii_case("p") && key.modifiers.command() => {
                return Some(Binding::Custom(Message::Editor(EditorMessage::OpenQuickOpen)));
            }
            Key::Character(c)
                if c.eq_ignore_ascii_case("z") && key.modifiers.command() && key.modifiers.shift() =>
            {
                return Some(Binding::Custom(Message::Editor(EditorMessage::Redo)));
            }
            Key::Character(c) if c.eq_ignore_ascii_case("z") && key.modifiers.command() => {
                return Some(Binding::Custom(Message::Editor(EditorMessage::Undo)));
            }
            Key::Character(c) if c.eq_ignore_ascii_case("y") && key.modifiers.command() => {
                return Some(Binding::Custom(Message::Editor(EditorMessage::Redo)));
            }
            Key::Named(Named::Tab) if !key.modifiers.command() && !key.modifiers.alt() => {
                return Some(Binding::Custom(Message::Editor(EditorMessage::InsertTabIndent)));
            }
            Key::Named(Named::Enter)
                if !key.modifiers.command() && !key.modifiers.alt() && !key.modifiers.shift() =>
            {
                return Some(Binding::Custom(Message::Editor(EditorMessage::InsertNewlineIndent)));
            }
            Key::Named(Named::PageUp) => return Some(Binding::Custom(Message::EditorPage(-1, key.modifiers.shift()))),
            Key::Named(Named::PageDown) => return Some(Binding::Custom(Message::EditorPage(1, key.modifiers.shift()))),
            _ => {}
        }
    }
    Binding::from_key_press(key)
}

pub fn view_editor_overview<'a>(app: &'a AppRuntime, p: Palette, cache: &MacTextCache) -> Element<'a, Message> {
    let ws = app.active_session_workspace();
    let ws_name = if ws.trim().is_empty() {
        "编辑器".to_string()
    } else {
        format!("编辑器 · {}", workspace_basename(&ws))
    };
    let header = row![
        ui_icon(UiIcon::Doc, 14.0, rgba(p.brand_deep)),
        text(ws_name)
            .size(13.0)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(rgba(p.ink_1)),
        space::horizontal(),
        inspector_command("快速打开 (Ctrl+P)", Message::Editor(EditorMessage::OpenQuickOpen), p),
        inspector_command(if app.editor_changes_open { "隐藏变更" } else { "显示变更" }, Message::ToggleEditorChanges, p),
        inspector_command("返回对话", Message::ToggleEditorOverview, p),
    ].spacing(6).align_y(Alignment::Center);
    let width = app.workspace_columns().center.max(MIN_CENTER_LAYOUT);
    let body = if app.editor_changes_open {
        vertical_pair(&app.editor_stack, Message::ResizeEditorStack, p,
            || view_preview(app, p, cache, width), || view_changes(app, p))
    } else {
        view_preview(app, p, cache, width)
    };
    container(column![header, body].spacing(8).height(Length::Fill))
        .width(Length::Fill).height(Length::Fill).padding(12)
        .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into())).into()
}

pub fn view_editor_explorer(app: &AppRuntime, p: Palette) -> Element<'_, Message> {
    container(crate::views::editor::view_explorer_panel(app, p, true))
        .padding(Padding {
            top: 10.0,
            right: 8.0,
            bottom: 10.0,
            left: 10.0,
        })
        .width(Length::Fixed(app.workspace_columns().left.max(MIN_SIDEBAR_WIDTH)))
        .height(Length::Fill)
        .clip(true)
        .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()))
        .into()
}

// =========================================================================
// G03 (T17) · SHARED COMPANION `CodeChatDock` (Git / SSH / Office / Plugins)
