//! Right Tonal Inspector (`预览 | 变更` — exact React `CodexRightPanel.tsx`),
//! interactive `FlowView` canvas, and detachable `BlueprintObserver` drawer —
//! all in Pure Paper Flat style.

use crate::icons::{UiIcon, brand_mark, material_file_icon, tool_icon_badge, ui_icon};
use crate::kernel::{
    DiffLineKind, FileOpenKind, classify_file_open_kind, compact_relative_time,
    compute_diff_render_lines, workspace_basename,
};
use crate::markdown_view::{MarkdownMedia, render_markdown};
use crate::preview_syntax;
use crate::views::preview_editor::{self, INSET, LINE_HEIGHT, NumberedEditor};
use crate::state::*;
use crate::text_cache::MacTextCache;
use crate::theme::*;
use crate::views::{
    bold_font, leaf_primary_btn, mono_font, panel_resizer, semibold_font, ui_font,
};
use crate::widgets::leaf_dot;
use crate::workspace_columns::{MIN_CENTER_LAYOUT, MIN_COMPANION_WIDTH, MIN_INSPECTOR_WIDTH, MIN_SIDEBAR_WIDTH};
use iced::widget::{
    Id, button, column, container, image, pane_grid, row, scrollable, space, svg, text,
    text_editor, text_input, tooltip,
};
use iced::{Alignment, Background, Border, Color, ContentFit, Element, Length, Padding, Theme};
use iced_highlighter::Highlighter;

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

    let ws = app.active_workspace();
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

    // 2. Active tab toolbar (path + #L range pill + Markdown toggle / Lightbox zoom / Copy / Refresh)
    let mut toolbar = row![].spacing(6).align_y(Alignment::Center);
    if let Some(tab) = active_tab {
        let path_display = truncate_tab_label(&tab.path, 22);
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
            text("工作区文件预览")
                .size(12.0)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        );
        toolbar = toolbar.push(space::horizontal());
        toolbar = toolbar.push(
            button(
                text("刷新列表")
                    .size(10.5)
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
            .on_press(Message::LoadWorkspaceFiles),
        );
    }
    if !app.editor_overview {
        toolbar = toolbar.push(inspector_command("全览", Message::ToggleEditorOverview, p));
    }
    col = col.push(toolbar);

    // 3. Preview body (Inline Image | Markdown Render | Line-Numbered Code with #L highlight)
    if let Some(tab) = active_tab {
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
                column![
                    container(img_el)
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .padding(12)
                        .align_x(Alignment::Center)
                        .align_y(Alignment::Center)
                        .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into())),
                    row![
                        text(workspace_basename(&tab.path))
                            .size(11.5)
                            .font(semibold_font())
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                        space::horizontal(),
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
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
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
                    MarkdownMedia { workspace: &app.active_workspace(), document: Some(&tab.path) },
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
            let width = (tab.editor_columns as f32 * 8.0 + gutter + 2.0 * INSET)
                .max(panel_width - 40.0);
            let editor = text_editor(&tab.editor)
                .font(mono_font())
                .size(12.0)
                .line_height(text::LineHeight::Absolute(iced::Pixels(LINE_HEIGHT)))
                .wrapping(text::Wrapping::None)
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
            col = col.push(
                container(scroller).clip(true).width(Length::Fill).height(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 6.0.into())),
            );
        }
        }
    } else if app.editor_overview {
        col = col.push(
            container(text("未打开文件").size(12).shaping(text::Shaping::Advanced).color(ink3))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        );
    } else {
        col = col.push(view_preview_catalog(app, p));
    }
    col.into()
}

fn view_preview_catalog(app: &AppRuntime, p: Palette) -> Element<'_, Message> {
    let (ink1, ink2, ink3) = (rgba(p.ink_1), rgba(p.ink_2), rgba(p.ink_3));
    let mut files = column![].spacing(2).width(Length::Fill);
    if app.workspace_files.is_empty() {
        files = files.push(container(
            text("没有可预览的工作区文件").size(12).shaping(text::Shaping::Advanced).color(ink3),
        ).padding([6, 8]));
    }
    for path in &app.workspace_files {
        let mut entry = row![
            material_file_icon(path, 16.0),
            text(path.as_str())
                .size(11.5)
                .font(mono_font())
                .shaping(text::Shaping::Advanced)
                .wrapping(text::Wrapping::WordOrGlyph)
                .width(Length::Fill)
                .color(ink2),
        ]
        .spacing(7)
        .align_y(Alignment::Center)
        .width(Length::Fill);
        let badge = match classify_file_open_kind(path) {
            FileOpenKind::Plugin { .. } => Some("插件 ↗"),
            FileOpenKind::Image { .. } => Some("图片"),
            FileOpenKind::Code { .. } => None,
        };
        if let Some(badge) = badge {
            entry = entry.push(text(badge).size(10).font(semibold_font()).color(ink3));
        }
        files = files.push(
            button(entry)
                .width(Length::Fill)
                .padding([4, 8])
                .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 8.0.into()))
                .on_press(Message::PreviewFile(path.clone())),
        );
    }
    container(paper_scroll(files, p).width(Length::Fill).height(Length::Fill))
        .id(Id::new("preview-workspace-files"))
        .padding(Padding::from([8, 6]))
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .style(move |_| flat_surface(p.bg_paper, 14.0.into()))
        .into()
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
            Key::Named(Named::PageUp) => return Some(Binding::Custom(Message::EditorPage(-1, key.modifiers.shift()))),
            Key::Named(Named::PageDown) => return Some(Binding::Custom(Message::EditorPage(1, key.modifiers.shift()))),
            _ => {}
        }
    }
    Binding::from_key_press(key)
}

pub fn view_editor_overview<'a>(app: &'a AppRuntime, p: Palette, cache: &MacTextCache) -> Element<'a, Message> {
    let header = row![
        text("编辑器").size(13.0).font(semibold_font()).shaping(text::Shaping::Advanced).color(rgba(p.ink_1)),
        space::horizontal(),
        inspector_command(if app.editor_changes_open { "隐藏变更" } else { "显示变更" }, Message::ToggleEditorChanges, p),
        inspector_command("退出全览", Message::ToggleEditorOverview, p),
    ].spacing(6).align_y(Alignment::Center);
    let width = app.workspace_columns().center.max(MIN_CENTER_LAYOUT);
    let body = if app.editor_changes_open {
        vertical_pair(&app.editor_stack, Message::ResizeEditorStack, p,
            || view_preview(app, p, cache, width), || view_changes(app, p))
    } else {
        view_preview(app, p, cache, width)
    };
    container(column![header, body].spacing(10).height(Length::Fill))
        .width(Length::Fill).height(Length::Fill).padding(12)
        .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into())).into()
}

#[derive(Default)]
struct ExplorerNode {
    dirs: std::collections::BTreeMap<String, ExplorerNode>,
    files: std::collections::BTreeMap<String, String>,
}

impl ExplorerNode {
    fn add(&mut self, path: &str) {
        let parts: Vec<_> = path.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
        let Some((file, folders)) = parts.split_last() else { return; };
        let mut node = self;
        for folder in folders {
            node = node.dirs.entry((*folder).to_owned()).or_default();
        }
        node.files.insert((*file).into(), path.into());
    }

    fn rows<'a>(&self, mut rows: iced::widget::Column<'a, Message>, prefix: &str, depth: usize,
        app: &AppRuntime, p: Palette) -> iced::widget::Column<'a, Message> {
        let active = app.active_preview_tab().map(|t| t.path.as_str());
        let indent = (depth.min(12) * 13 + 7) as f32;
        let label = |name: String| text(name).size(12.0).wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced).color(rgba(p.ink_1));
        for (name, child) in &self.dirs {
            let key = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            let collapsed = app.editor_collapsed_folders.contains(&key);
            rows = rows.push(button(row![
                text(if collapsed { "▸" } else { "▾" }).size(13.0),
                ui_icon(UiIcon::Folder, 15.0, rgba(p.ink_2)), label(name.clone()),
            ].spacing(5).align_y(Alignment::Center))
                .padding(Padding { left: indent, ..Padding::from([4, 7]) }).width(Length::Fill)
                .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, rgba(p.ink_2), 4.0.into()))
                .on_press(Message::ToggleEditorFolder(key.clone())));
            if !collapsed {
                rows = child.rows(rows, &key, depth + 1, app, p);
            }
        }
        for (name, path) in &self.files {
            let bg = if active == Some(path.as_str()) { p.brand_soft } else { Color::TRANSPARENT };
            rows = rows.push(button(row![material_file_icon(path, 15.0), label(name.clone())]
                .spacing(5).align_y(Alignment::Center))
                .padding(Padding { left: indent + 14.0, ..Padding::from([4, 7]) }).width(Length::Fill)
                .style(flat_button(bg, p.bg_tint_hover, rgba(p.ink_1), 4.0.into()))
                .on_press(Message::PreviewFile(path.clone())));
        }
        rows
    }
}

pub fn view_editor_explorer(app: &AppRuntime, p: Palette) -> Element<'_, Message> {
    let mut tree = ExplorerNode::default();
    for path in &app.workspace_files {
        tree.add(path);
    }
    let heading = row![
        text("文件树").size(13.0).font(semibold_font()).shaping(text::Shaping::Advanced).color(rgba(p.ink_1)),
        space::horizontal(), inspector_command("刷新", Message::LoadWorkspaceFiles, p),
    ].align_y(Alignment::Center);
    let mut rows = tree.rows(column![].spacing(1), "", 0, app, p);
    if app.workspace_files.is_empty() {
        rows = rows.push(container(text("没有工作区文件").size(11.5).shaping(text::Shaping::Advanced)).padding(10));
    }
    container(column![container(heading).padding([8, 10]), paper_scroll(rows, p).height(Length::Fill)].height(Length::Fill))
        .width(Length::Fixed(app.workspace_columns().left.max(MIN_SIDEBAR_WIDTH))).height(Length::Fill).clip(true)
        .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into())).into()
}

// =========================================================================
// G03 (T17) · SHARED COMPANION `CodeChatDock` (Git / SSH / Office / Plugins)
// =========================================================================

/// Floating bottom-right emerald launcher button shown when `CodeChatDock` is collapsed
/// on Git / SSH / Office / Plugins pages (matches React `CodeChatDock.tsx:482`).
pub fn view_code_chat_launcher<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let brand = rgba(p.brand);
    let ink1 = rgba(p.ink_1);
    let hover = Color::from_rgb8(
        p.brand_deep[0],
        p.brand_deep[1],
        p.brand_deep[2],
    );
    let tip_text = if let Some(ctx) = app.active_studio_context() {
        format!("代码问答：问 AI（{}）", ctx.badge)
    } else {
        "代码问答：问 AI 当前页面".into()
    };

    let btn = tooltip(
        button(
            container(ui_icon(UiIcon::Chat, 19.0, p.brand_ink))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .width(Length::Fixed(44.0))
        .height(Length::Fixed(44.0))
        .padding(0)
        .style(flat_button(brand, hover, p.brand_ink, leaf_stamp_radius()))
        .on_press(Message::OpenCodeChatDock),
        container(
            text(tip_text)
                .size(11.5)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        )
        .padding([6, 10])
        .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
        tooltip::Position::Left,
    )
    .gap(8);

    container(btn)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::End)
        .align_y(Alignment::End)
        .padding(Padding {
            top: 0.0,
            right: 22.0,
            bottom: 22.0,
            left: 0.0,
        })
        .into()
}

/// Full-height collapsible, drag-resizable companion AI chat dock for non-chat workbenches
/// (matches React `CodeChatDock.tsx`: session switcher, Code/Chat mode toggle, live
/// `StudioViewContext` badge, jump to main chat, compact transcript & composer).
fn view_companion_user<'a>(
    app: &AppRuntime,
    body: &str,
    studio_badge: Option<&str>,
    attachments: &[crate::kernel::UserAttachmentInfo],
    content_w: f32,
    p: Palette,
    cache: &MacTextCache,
) -> Element<'a, Message> {
    let (parsed_ctx, parsed_body) = if studio_badge.is_none() {
        crate::kernel::split_studio_view_context(body)
    } else {
        (None, body.to_owned())
    };
    let effective_badge: Option<String> = studio_badge
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| parsed_ctx.map(|c| c.label));
    let clean_body = parsed_body;

    let mut bubble = column![].spacing(6);
    let width = (content_w - 24.0).max(160.0);
    let ws = app
        .composer_task(PermissionTarget::CodeChat)
        .and_then(|task| task.workspace.clone())
        .unwrap_or_else(|| app.active_workspace());
    if !attachments.is_empty() {
        bubble = bubble.push(super::chat::view_user_attachments(
            app,
            app.code_chat.task_id.as_deref(),
            attachments,
            width,
            p,
        ));
    }
    if !clean_body.trim().is_empty() || attachments.is_empty() {
        bubble = bubble.push(super::chat::view_user_text(&clean_body, width, p, cache, &ws));
    }
    let user_card = container(bubble)
        .padding([9, 12])
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_user, 14.0.into()));

    if let Some(badge) = effective_badge {
        let brand = rgba(p.brand);
        let ink3 = rgba(p.ink_3);
        let ctx_chip = container(
            row![
                leaf_dot(5.0, brand),
                text(format!("已附带上下文 · {badge}"))
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([2, 8])
        .style(move |_| flat_surface(p.bg_tint_solid, capsule_cut_radius()));
        column![ctx_chip, user_card]
            .spacing(4)
            .width(Length::Fill)
            .into()
    } else {
        user_card.into()
    }
}

pub fn view_code_chat_dock<'a>(
    app: &'a AppRuntime,
    p: Palette,
    cache: &MacTextCache,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let panel_w = app.workspace_columns().right.max(MIN_COMPANION_WIDTH);
    let content_w = (panel_w - 44.0).max(240.0);
    let mode = app.code_chat.mode.unwrap_or(SidebarMode::Code);
    let running = app.code_chat_is_running();
    let dock_task = app
        .code_chat
        .task_id
        .as_deref()
        .and_then(|tid| app.tasks.iter().find(|t| t.task_id == tid));
    let ws = app.composer_task(PermissionTarget::CodeChat).and_then(|task| task.workspace.clone())
        .unwrap_or_else(|| app.active_workspace());
    let ws_name = workspace_basename(&ws);

    // 1. 52px Header: [Session Switcher] [Logo] [代码问答 / AI 聊天]  ...  [主界面打开] [×]
    let mut header_row = row![
        button(
            container(ui_icon(
                UiIcon::SidebarToggle,
                14.5,
                if app.code_chat.sessions_open { brand_deep } else { ink2 },
            ))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        )
        .width(Length::Fixed(28.0))
        .height(Length::Fixed(28.0))
        .padding(0)
        .style(flat_button(
            if app.code_chat.sessions_open {
                p.brand_soft
            } else {
                Color::TRANSPARENT
            },
            p.bg_tint_hover,
            ink1,
            8.0.into(),
        ))
        .on_press(Message::CodeChatToggleSessions),
        brand_mark(16.0, app.tone.is_dark()),
        text(if mode == SidebarMode::Chat {
            "AI 聊天"
        } else {
            "代码问答"
        })
        .size(13.5)
        .font(bold_font())
        .shaping(text::Shaping::Advanced)
        .color(ink1),
        space::horizontal(),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if let Some(tid) = app.code_chat.task_id.clone() {
        header_row = header_row.push(
            button(
                text("主界面打开 ↗")
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([4, 9])
            .style(flat_button(
                p.brand_soft,
                p.bg_tint_hover,
                brand_deep,
                999.0.into(),
            ))
            .on_press(Message::CodeChatOpenInMain(tid)),
        );
    }

    header_row = header_row.push(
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
            8.0.into(),
        ))
        .on_press(Message::ToggleCodeChatDock),
    );

    let header = container(header_row)
        .height(Length::Fixed(52.0))
        .width(Length::Fill)
        .padding(Padding::from([0, 14]))
        .align_y(Alignment::Center);

    // 2. Mode Switcher (`代码 | 聊天`) + Active Session / Repo Pill
    let mode_btn = |label: &'static str, target: SidebarMode| {
        let active = mode == target;
        button(
            text(label)
                .size(11.5)
                .font(if active { bold_font() } else { semibold_font() })
                .shaping(text::Shaping::Advanced)
                .color(if active { ink1 } else { ink3 }),
        )
        .padding([4, 10])
        .style(flat_button(
            if active { p.bg_paper } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink1,
            999.0.into(),
        ))
        .on_press(Message::CodeChatSetMode(target))
    };

    let mode_switch = container(
        row![
            mode_btn("代码", SidebarMode::Code),
            mode_btn("聊天", SidebarMode::Chat),
        ]
        .spacing(2),
    )
    .padding(2)
    .style(move |_| flat_surface(p.bg_tint_hover, 999.0.into()));

    let has_usage_pill =
        app.code_chat.task_id.is_some() && app.code_chat.cached_context.is_some();
    let max_pill_chars = if has_usage_pill { 13 } else { 18 };
    let active_label: String = if let Some(t) = dock_task {
        let raw = t
            .title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(t.prompt.as_str());
        let stripped = crate::kernel::strip_studio_view_context(raw);
        let cleaned: String = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
        if cleaned.chars().count() > max_pill_chars {
            format!(
                "{}…",
                cleaned.chars().take(max_pill_chars.saturating_sub(1)).collect::<String>()
            )
        } else if cleaned.is_empty() {
            "未命名会话".into()
        } else {
            cleaned
        }
    } else if mode == SidebarMode::Code {
        ws_name.clone()
    } else {
        "新聊天".into()
    };

    let session_pill = button(
        row![
            ui_icon(
                if mode == SidebarMode::Chat {
                    UiIcon::Chat
                } else {
                    UiIcon::Folder
                },
                12.5,
                brand_deep,
            ),
            text(active_label)
                .size(11.5)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
            crate::icons::chevron_icon(app.code_chat.sessions_open, app.tone.is_dark()),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .padding([4, 10])
    .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 999.0.into()))
    .on_press(Message::CodeChatToggleSessions);

    let mut sub_row = row![mode_switch, session_pill, space::horizontal()]
        .spacing(6)
        .align_y(Alignment::Center);
    if app.code_chat.task_id.is_some()
        && let Some(ctx) = &app.code_chat.cached_context
    {
        sub_row = sub_row.push(crate::views::chat::view_context_usage_pill(
            ctx,
            p,
            app.tone.ring_track(),
            true,
        ));
    }
    let sub_bar = container(sub_row)
        .width(Length::Fill)
        .padding(Padding::from([0, 14]));

    // 3. Body: Either Inline Session Switcher Drawer OR Live Compact Transcript / Greeting
    let center_body: Element<'a, Message> = if app.code_chat.sessions_open {
        let q = app.code_chat.session_query.trim().to_lowercase();
        let scope = app.code_chat.session_scope;

        let scope_btn = |label: &'static str, target: CodeChatScope| {
            let active = scope == target;
            button(
                text(label)
                    .size(11.0)
                    .font(if active { bold_font() } else { semibold_font() })
                    .shaping(text::Shaping::Advanced)
                    .color(if active { brand_deep } else { ink3 }),
            )
            .padding([3, 9])
            .style(flat_button(
                if active { p.brand_soft } else { Color::TRANSPARENT },
                p.bg_tint_hover,
                ink1,
                999.0.into(),
            ))
            .on_press(Message::CodeChatSessionScopeChanged(target))
        };

        let mut list = column![].spacing(4).width(Length::Fill);
        let filtered: Vec<&crate::kernel::TaskItem> = app
            .tasks
            .iter()
            .filter(|t| !t.archived)
            .filter(|t| match scope {
                CodeChatScope::All => true,
                CodeChatScope::Workspace => t.workspace.as_deref() == Some(ws.as_str()),
                CodeChatScope::Chat => t
                    .workspace
                    .as_deref()
                    .map(|w| w.trim().is_empty())
                    .unwrap_or(true),
            })
            .filter(|t| {
                if q.is_empty() {
                    return true;
                }
                t.title
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&q)
                    || t.prompt.to_lowercase().contains(&q)
            })
            .take(40)
            .collect();

        if filtered.is_empty() {
            list = list.push(
                container(
                    text("没有找到匹配的历史会话")
                        .size(12.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                )
                .padding([16, 8]),
            );
        } else {
            for t in filtered {
                let is_cur = app.code_chat.task_id.as_deref() == Some(t.task_id.as_str());
                let raw = t
                    .title
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(t.prompt.as_str());
                let stripped = crate::kernel::strip_studio_view_context(raw);
                let clean: String = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
                let short: String = if clean.chars().count() > 26 {
                    format!("{}…", clean.chars().take(25).collect::<String>())
                } else if clean.is_empty() {
                    "未命名会话".into()
                } else {
                    clean
                };
                let rel = compact_relative_time(t.updated_at.max(t.created_at));
                let is_chat_item = t
                    .workspace
                    .as_deref()
                    .map(|w| w.trim().is_empty())
                    .unwrap_or(true);
                let ws_tag = if is_chat_item {
                    "聊天".to_string()
                } else {
                    t.workspace
                        .as_deref()
                        .map(workspace_basename)
                        .unwrap_or_else(|| "代码".into())
                };
                list = list.push(
                    button(
                        column![
                            row![
                                leaf_dot(5.5, if is_cur { brand } else { ink4 }),
                                text(short)
                                    .size(12.0)
                                    .font(if is_cur { bold_font() } else { ui_font() })
                                    .shaping(text::Shaping::Advanced)
                                    .color(if is_cur { ink1 } else { ink2 }),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center),
                            text(format!("{rel} · {ws_tag}"))
                                .size(10.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink4),
                        ]
                        .spacing(2),
                    )
                    .width(Length::Fill)
                    .padding([7, 10])
                    .style(flat_button(
                        if is_cur { p.brand_mist } else { p.bg_paper },
                        p.bg_tint_hover,
                        ink1,
                        10.0.into(),
                    ))
                    .on_press(Message::CodeChatSelectTask(t.task_id.clone())),
                );
            }
        }

        container(
            column![
                row![
                    container(
                        text_input("搜索会话…", &app.code_chat.session_query)
                            .on_input(Message::CodeChatSessionQueryChanged)
                            .size(12.0)
                            .padding([6, 10])
                            .style(borderless_input(p)),
                    )
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
                    button(
                        text("+ 新建")
                            .size(11.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([6, 10])
                    .style(flat_button(
                        p.brand_soft,
                        p.bg_tint_hover,
                        brand_deep,
                        10.0.into(),
                    ))
                    .on_press(Message::CodeChatNewSession),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                row![
                    scope_btn("全部", CodeChatScope::All),
                    scope_btn("当前项目", CodeChatScope::Workspace),
                    scope_btn("聊天", CodeChatScope::Chat),
                ]
                .spacing(4),
                paper_scroll(list, p).height(Length::Fill).width(Length::Fill),
            ]
            .spacing(8)
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::from([8, 14]))
        .into()
    } else if app.code_chat.blocks.is_empty() && !running
        && app.visible_pending(PermissionTarget::CodeChat).next().is_none()
    {
        let (title, desc) = if mode == SidebarMode::Chat {
            (
                "你好！我是 QuickAgent 助手",
                "当前为通用聊天模式，不绑定代码仓库。可以直接围绕左侧工作台（日报、文档、插件等）提问，或自由交流。",
            )
        } else {
            (
                "你好！我是 QuickAgent 代码助手",
                "我可以阅读并解释当前工作台与仓库代码，自动附带右侧上下文标签，回答开发、Git 差异与运维问题。",
            )
        };
        container(
            container(
                column![
                    brand_mark(26.0, app.tone.is_dark()),
                    text(title)
                        .size(14.0)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    text(desc)
                        .size(12.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(8),
            )
            .width(Length::Fill)
            .padding(16)
            .style(move |_| flat_surface(p.bg_paper, 16.0.into())),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::from([12, 14]))
        .into()
    } else {
        let mut stream = column![].spacing(10).width(Length::Fill);
        let start = app.code_chat.blocks.len().saturating_sub(36);
        for blk in &app.code_chat.blocks[start..] {
            match blk {
                TranscriptBlock::User {
                    text: body,
                    studio_badge,
                    attachments,
                    ..
                } => {
                    stream = stream.push(view_companion_user(
                        app,
                        body,
                        studio_badge.as_deref(),
                        attachments,
                        content_w,
                        p,
                        cache,
                    ));
                }
                TranscriptBlock::Tool {
                    meta,
                    status,
                    ..
                } => {
                    let is_err = status == "error";
                    let short_sum: String = if meta.summary.chars().count() > 28 {
                        format!("{}…", meta.summary.chars().take(27).collect::<String>())
                    } else {
                        meta.summary.clone()
                    };
                    stream = stream.push(
                        container(
                            row![
                                tool_icon_badge(meta.icon, app.tone.is_dark(), is_err),
                                text(meta.title.clone())
                                    .size(11.5)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(if is_err { coral } else { ink1 }),
                                text(short_sum)
                                    .size(11.0)
                                    .font(mono_font())
                                    .color(ink3),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center),
                        )
                        .padding([5, 8])
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
                    );
                }
                TranscriptBlock::Assistant { seq, question: Some(question), .. } => {
                    stream = stream.push(super::chat::view_user_question(app, PermissionTarget::CodeChat, *seq, question, p));
                }
                TranscriptBlock::Assistant { text: body, .. } if !body.trim().is_empty() => {
                    stream = stream.push(render_markdown(
                        body,
                        content_w,
                        p,
                        cache,
                        MarkdownMedia { workspace: &ws, document: None },
                        |code| Message::CopyToClipboard(code, "已复制代码".into()),
                        Message::OpenLink,
                    ));
                }
                _ => {}
            }
        }
        for pending in app.visible_pending(PermissionTarget::CodeChat) {
            stream = stream.push(view_companion_user(
                app,
                &pending.body,
                pending.badge.as_deref(),
                &pending.attachments,
                content_w,
                p,
                cache,
            ));
        }
        if running {
            stream = stream.push(
                row![
                    leaf_dot(6.0, brand),
                    text("AI 正在思考并执行…")
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }
        container(paper_scroll(stream, p).anchor_bottom().height(Length::Fill).width(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding::from([8, 14]))
            .into()
    };

    // 4. Footer: Full Main-Composer Capabilities (Permission, Model+Effort, Attachments, Context+Billing, Queue/Interject)
    let mut footer_col = column![].spacing(7).width(Length::Fill);
    if let Some(queue) = super::chat::view_prompt_queue(app, PermissionTarget::CodeChat, content_w, p, cache) {
        footer_col = footer_col.push(queue);
    }

    if let Some(ctx) = app.active_studio_context() {
        let ctx_id = ctx.id.clone();
        let detail_short: String = if ctx.detail.chars().count() > 26 {
            format!("{}…", ctx.detail.chars().take(25).collect::<String>())
        } else {
            ctx.detail.clone()
        };
        footer_col = footer_col.push(
            container(
                row![
                    leaf_dot(5.5, brand),
                    text(format!("{} · {}", ctx.badge, detail_short))
                        .size(11.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                    space::horizontal(),
                    button(ui_icon(UiIcon::Close, 11.5, brand_deep))
                        .padding([2, 4])
                        .style(ghost_button(brand_deep, ink1))
                        .on_press(Message::CodeChatDismissContext(ctx_id)),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([5, 10])
            .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
        );
    }

    // Popover A: Permission Mode Picker (exact parity with Main Composer)
    if app.code_chat.perm_menu_open {
        let perm_opt = |id: &'static str, title: &'static str, desc: &'static str, icon: UiIcon, accent: Color| {
            let active = app.permission_mode(PermissionTarget::CodeChat) == id;
            let mut r = row![
                ui_icon(icon, 14.0, accent),
                column![
                    text(title)
                        .size(12.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    text(desc)
                        .size(10.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(1)
                .width(Length::Fill),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            if active {
                r = r.push(ui_icon(UiIcon::Check, 13.0, brand));
            }
            button(r)
                .width(Length::Fill)
                .padding([6, 9])
                .style(flat_button(
                    if active { p.bg_tint_solid } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink1,
                    9.0.into(),
                ))
                .on_press(Message::SelectPermissionMode(PermissionTarget::CodeChat, id.into()))
        };
        footer_col = footer_col.push(
            container(
                column![
                    row![
                        text("权限模式")
                            .size(11.5)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                        space::horizontal(),
                        button(ui_icon(UiIcon::Close, 12.0, ink3))
                            .padding(2)
                            .style(ghost_button(ink3, ink1))
                            .on_press(Message::CodeChatTogglePermMenu),
                    ]
                    .align_y(Alignment::Center),
                    perm_opt(
                        "ask",
                        "执行前询问",
                        "运行命令或修改文件前先征求你的同意",
                        UiIcon::ShieldAsk,
                        brand,
                    ),
                    perm_opt(
                        "auto_review",
                        "自动审批",
                        "低风险命令自动通过，高风险操作仍需确认",
                        UiIcon::ShieldCheck,
                        brand_deep,
                    ),
                    perm_opt(
                        "full_access",
                        "完全权限",
                        "自动批准所有命令与工具，包含敏感操作",
                        UiIcon::Bolt,
                        coral,
                    ),
                ]
                .spacing(4),
            )
            .width(Length::Fill)
            .padding(Padding::from([9, 10]))
            .style(move |_| flat_surface(p.bg_paper, 14.0.into())),
        );
    }

    // Popover B: Model & Per-Model Reasoning Effort now renders as floating top-level popover (`view_model_picker_overlay`)!

    // Composer card inner column
    let mut comp_inner = column![].spacing(7);

    // Rich attachments strip (clickable image thumbnails -> ImageLightbox + file chips)
    if !app.code_chat.attachments.is_empty() {
        let ws_root = app.active_workspace();
        let img_gallery: Vec<LightboxItem> = app
            .code_chat
            .attachments
            .iter()
            .filter_map(|ap| {
                if matches!(classify_file_open_kind(ap), FileOpenKind::Image { .. }) {
                    let pbuf = {
                        let raw = std::path::PathBuf::from(ap);
                        if raw.is_file() {
                            raw
                        } else {
                            std::path::PathBuf::from(&ws_root).join(ap)
                        }
                    };
                    if pbuf.is_file() {
                        Some(LightboxItem {
                            title: workspace_basename(ap),
                            subtitle: ap.clone(),
                            path: pbuf,
                            task_id: None,
                        })
                    } else {
                        None
                    }
                } else {
                    None
                }
            })
            .collect();

        let mut arow = row![].spacing(6).align_y(Alignment::Center);
        for (idx, path) in app.code_chat.attachments.iter().enumerate() {
            if let Some(chip) = super::chat::view_copied_file_link(path, Some(Message::CodeChatRemoveAttachment(idx)), p) {
                arow = arow.push(chip);
                continue;
            }
            let name = workspace_basename(path);
            let chip: Element<'a, Message> = match classify_file_open_kind(path) {
                FileOpenKind::Image { is_svg } => {
                    let pbuf = {
                        let raw = std::path::PathBuf::from(path);
                        if raw.is_file() {
                            Some(raw)
                        } else {
                            let j = std::path::PathBuf::from(&ws_root).join(path);
                            j.is_file().then_some(j)
                        }
                    };
                    let thumb: Element<'a, Message> = match &pbuf {
                        Some(pb) if is_svg => svg(svg::Handle::from_path(pb))
                            .width(Length::Fixed(40.0))
                            .height(Length::Fixed(40.0))
                            .content_fit(ContentFit::Contain)
                            .into(),
                        Some(pb) => image(image::Handle::from_path(pb))
                            .width(Length::Fixed(42.0))
                            .height(Length::Fixed(42.0))
                            .content_fit(ContentFit::Contain)
                            .into(),
                        None => material_file_icon(path, 22.0),
                    };
                    let lb_idx = pbuf
                        .as_ref()
                        .and_then(|pb| img_gallery.iter().position(|g| &g.path == pb))
                        .unwrap_or(0);
                    let mut img_btn = button(
                        container(thumb)
                            .width(Length::Fixed(44.0))
                            .height(Length::Fixed(44.0))
                            .align_x(Alignment::Center)
                            .align_y(Alignment::Center),
                    )
                    .padding(0)
                    .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 8.0.into()));
                    if !img_gallery.is_empty() {
                        img_btn = img_btn.on_press(Message::OpenLightbox {
                            items: img_gallery.clone(),
                            index: lb_idx,
                        });
                    }
                    row![
                        img_btn,
                        button(ui_icon(UiIcon::Close, 10.0, ink3))
                            .padding(2)
                            .style(ghost_button(ink3, coral))
                            .on_press(Message::CodeChatRemoveAttachment(idx)),
                    ]
                    .spacing(2)
                    .align_y(Alignment::Start)
                    .into()
                }
                _ => container(
                    row![
                        material_file_icon(path, 16.0),
                        text(truncate_tab_label(&name, 16))
                            .size(11.0)
                            .font(semibold_font())
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        button(ui_icon(UiIcon::Close, 10.0, ink3))
                            .padding(2)
                            .style(ghost_button(ink3, coral))
                            .on_press(Message::CodeChatRemoveAttachment(idx)),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding([5, 8])
                .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into()))
                .into(),
            };
            arow = arow.push(chip);
        }
        comp_inner = comp_inner.push(
            scrollable(arow)
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new().width(3.0).scroller_width(3.0),
                ))
                .width(Length::Fill),
        );
    }

    // Multi-line `text_editor` (Enter = Send, Shift+Enter = Newline, Ctrl+V = Paste images/files/text)
    let line_count = app.code_chat.draft.lines().count().max(1);
    let editor_h = (22.0 + (line_count as f32).min(4.5) * 19.0).clamp(42.0, 108.0);
    let has_content =
        !app.code_chat.draft.trim().is_empty() || !app.code_chat.attachments.is_empty();
    let placeholder = if app.active_studio_context().is_some() {
        "围绕当前视图上下文提问，Shift+Enter 换行，Enter 发送…"
    } else {
        "输入需求或粘贴图片/文件，Shift+Enter 换行，Enter 发送…"
    };

    let side_editor = text_editor(&app.code_chat.draft_editor)
        .placeholder(placeholder)
        .on_action(Message::CodeChatEditorAction)
        .key_binding(move |kp| {
            if matches!(
                kp.key.as_ref(),
                iced::keyboard::Key::Named(iced::keyboard::key::Named::Enter)
            ) && !kp.modifiers.shift()
                && !kp.modifiers.control()
                && !kp.modifiers.alt()
                && !kp.modifiers.logo()
            {
                return Some(text_editor::Binding::Custom(if running && has_content {
                    Message::CodeChatInterjectPrompt
                } else {
                    Message::CodeChatSend
                }));
            }
            if matches!(
                kp.key.as_ref(),
                iced::keyboard::Key::Character("v" | "V")
            ) && (kp.modifiers.control() || kp.modifiers.logo())
                && !kp.modifiers.alt()
            {
                return Some(text_editor::Binding::Custom(Message::ComposerPaste));
            }
            text_editor::Binding::from_key_press(kp)
        })
        .height(Length::Fixed(editor_h))
        .size(12.5)
        .font(ui_font())
        .padding([4, 2])
        .style(move |_theme, _status| text_editor::Style {
            background: Background::Color(Color::TRANSPARENT),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: 0.0.into(),
            },
            placeholder: ink3,
            value: ink1,
            selection: p.brand_soft,
        });
    comp_inner = comp_inner.push(side_editor);

    // Single-Row Footer Toolbar: [+] [Permission ⌄] [● Model Effort ⌄] <space> [Queue/Interject] [Send/Stop]
    let (perm_label, perm_icon, perm_bg, perm_fg) = match app.permission_mode(PermissionTarget::CodeChat) {
        "read_only" => ("只读", UiIcon::ShieldCheck, p.bg_tint_solid, ink2),
        "workspace_write" => ("工作区内修改", UiIcon::ShieldCheck, p.bg_tint_solid, ink2),
        "auto_review" => ("自动审批", UiIcon::ShieldCheck, p.bg_tint_solid, ink2),
        "full_access" => ("完全权限", UiIcon::Bolt, p.coral_soft, coral),
        _ => ("执行前询问", UiIcon::ShieldAsk, p.brand_soft, brand_deep),
    };
    let attach_btn = button(ui_icon(UiIcon::Plus, 13.5, ink2))
        .padding([4, 6])
        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 8.0.into()))
        .on_press(Message::CodeChatPickAttachment);

    let perm_btn = button(
        row![
            ui_icon(perm_icon, 12.0, perm_fg),
            text(perm_label)
                .size(10.5)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(perm_fg),
            ui_icon(UiIcon::ChevronDown, 9.5, perm_fg),
        ]
        .spacing(4)
        .align_y(Alignment::Center),
    )
    .padding([4, 7])
    .style(flat_button(perm_bg, p.bg_tint_hover, perm_fg, capsule_cut_radius()))
    .on_press(Message::CodeChatTogglePermMenu);

    let active = app.composer_generation(PermissionTarget::CodeChat);
    let model_label = if active.model.is_empty() { "选择模型" } else { &active.model };
    let resolved_eff = &active.effort;
    let model_max_chars = if running && has_content {
        9
    } else if panel_w < 400.0 {
        11
    } else {
        15
    };
    let mut m_row = row![
        leaf_dot(5.5, brand),
        text(truncate_tab_label(model_label, model_max_chars))
            .size(11.0)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(ink1),
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    if !resolved_eff.is_empty() && !(running && has_content) {
        m_row = m_row.push(
            text(crate::kernel::effort_word_zh(resolved_eff).to_string())
                .size(10.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
    }
    if active.fast && app.generation_capability(&active).is_some_and(|m| m.fast_mode) {
        m_row = m_row.push(
            text("⚡")
                .size(10.0)
                .shaping(text::Shaping::Advanced)
                .color(rgba(p.ochre)),
        );
    }
    m_row = m_row.push(ui_icon(UiIcon::ChevronDown, 10.0, ink3));

    let model_btn = button(m_row)
        .padding([4, 7])
        .style(flat_button(
            if app.model_picker.target == Some(ModelPickerTarget::CodeChat) {
                p.bg_tint_solid
            } else {
                Color::TRANSPARENT
            },
            p.bg_tint_hover,
            ink1,
            capsule_cut_radius(),
        ))
        .on_press(Message::OpenModelPicker(ModelPickerTarget::CodeChat));

    let send_enabled = has_content && !app.code_chat.sending;
    let mut toolbar_row = row![attach_btn, perm_btn, model_btn, space::horizontal()]
        .spacing(5)
        .align_y(Alignment::Center);

    if running && has_content {
        toolbar_row = toolbar_row
            .push(
                button(
                    text("排队")
                        .size(10.5)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                )
                .padding([4, 7])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
                .on_press(Message::CodeChatQueuePrompt),
            )
            .push(
                button(
                    text("插话")
                        .size(10.5)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(p.brand_ink),
                )
                .padding([4, 8])
                .style(flat_button(brand, brand_deep, p.brand_ink, capsule_cut_radius()))
                .on_press(Message::CodeChatInterjectPrompt),
            );
    }

    let action_btn: Element<'a, Message> = if running {
        button(
            container(ui_icon(UiIcon::StopSquare, 12.0, p.brand_ink))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .width(Length::Fixed(28.0))
        .height(Length::Fixed(28.0))
        .padding(0)
        .style(flat_button(coral, coral, p.brand_ink, 999.0.into()))
        .on_press(Message::CodeChatStop)
        .into()
    } else if send_enabled {
        button(
            container(ui_icon(UiIcon::ArrowUp, 13.5, p.brand_ink))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .width(Length::Fixed(28.0))
        .height(Length::Fixed(28.0))
        .padding(0)
        .style(flat_button(brand, brand_deep, p.brand_ink, leaf_stamp_radius()))
        .on_press(Message::CodeChatSend)
        .into()
    } else {
        container(ui_icon(UiIcon::ArrowUp, 13.5, ink3))
            .width(Length::Fixed(28.0))
            .height(Length::Fixed(28.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(move |_| flat_surface(p.bg_tint_hover, leaf_stamp_radius()))
            .into()
    };
    toolbar_row = toolbar_row.push(action_btn);
    comp_inner = comp_inner.push(toolbar_row);

    let composer_card = container(comp_inner)
        .width(Length::Fill)
        .padding(Padding::from([10, 12]))
        .style(move |_| flat_surface(p.bg_paper, composer_radius()));

    footer_col = footer_col.push(composer_card);

    let footer = container(footer_col)
        .width(Length::Fill)
        .padding(Padding {
            top: 4.0,
            right: 14.0,
            bottom: 14.0,
            left: 14.0,
        });

    container(
        column![header, sub_bar, center_body, footer]
            .spacing(4)
            .height(Length::Fill),
    )
    .width(Length::Fixed(panel_w))
    .height(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()))
    .into()
}

// =========================================================================
// T15 · REACT-ALIGNED `FlowView` (Turn Flow Graph Built Directly from Conversation Events)
// =========================================================================

#[derive(Clone)]
struct FlowCardNode {
    id: String,
    kind: &'static str,
    kind_label: &'static str,
    title: String,
    summary: String,
    status: &'static str,
    tools: Vec<(String, String, String)>,
    full_detail: String,
}

struct FlowTurnGroup {
    turn: usize,
    status: &'static str,
    steps_count: usize,
    tools_count: usize,
    nodes: Vec<FlowCardNode>,
}

fn plain_snippet(s: &str, max_chars: usize) -> String {
    let cleaned = s
        .lines()
        .map(|l| {
            l.trim()
                .trim_start_matches('#')
                .trim_start_matches('-')
                .trim_start_matches('*')
                .trim()
        })
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .replace('`', "")
        .replace("**", "");
    let cnt = cleaned.chars().count();
    if cnt > max_chars {
        format!("{}…", cleaned.chars().take(max_chars).collect::<String>())
    } else {
        cleaned
    }
}

fn build_flow_turns(app: &AppRuntime) -> Vec<FlowTurnGroup> {
    let mut turns: Vec<FlowTurnGroup> = Vec::new();
    let mut cur_turn: usize = 0;
    let mut nodes: Vec<FlowCardNode> = Vec::new();
    let mut pending_tools: Vec<(String, String, String)> = Vec::new();
    let mut step_idx: usize = 0;
    let mut total_tools: usize = 0;
    let mut turn_status: &'static str = "done";

    let flush_tools_as_step = |nodes: &mut Vec<FlowCardNode>,
                               pending_tools: &mut Vec<(String, String, String)>,
                               cur_turn: usize,
                               step_idx: &mut usize| {
        if pending_tools.is_empty() {
            return;
        }
        *step_idx += 1;
        let count = pending_tools.len();
        let has_err = pending_tools.iter().any(|(_, _, st)| st == "error");
        let has_run = pending_tools.iter().any(|(_, _, st)| st == "running");
        let st = if has_run {
            "running"
        } else if has_err {
            "failed"
        } else {
            "done"
        };
        let first_title = pending_tools
            .first()
            .map(|(t, _, _)| t.clone())
            .unwrap_or_else(|| "工具调用".into());
        let title = if count == 1 {
            first_title
        } else {
            format!("{first_title} 等 {count} 项操作")
        };
        let summary = pending_tools
            .iter()
            .take(3)
            .map(|(t, s, _)| {
                if s.is_empty() {
                    t.clone()
                } else {
                    format!("{t} · {}", plain_snippet(s, 28))
                }
            })
            .collect::<Vec<_>>()
            .join(" / ");
        let detail = pending_tools
            .iter()
            .enumerate()
            .map(|(i, (t, s, st))| format!("{}. [{}] {} — {}", i + 1, st, t, s))
            .collect::<Vec<_>>()
            .join("\n");
        let tools_owned = std::mem::take(pending_tools);
        nodes.push(FlowCardNode {
            id: format!("t{cur_turn}-step-{}", *step_idx),
            kind: "step",
            kind_label: "AI 步骤",
            title,
            summary,
            status: st,
            tools: tools_owned,
            full_detail: detail,
        });
    };

    let finish_turn = |turns: &mut Vec<FlowTurnGroup>,
                       cur_turn: usize,
                       nodes: &mut Vec<FlowCardNode>,
                       pending_tools: &mut Vec<(String, String, String)>,
                       step_idx: &mut usize,
                       total_tools: &mut usize,
                       turn_status: &'static str| {
        flush_tools_as_step(nodes, pending_tools, cur_turn, step_idx);
        if nodes.is_empty() {
            return;
        }
        nodes.push(FlowCardNode {
            id: format!("t{cur_turn}-end"),
            kind: "end",
            kind_label: "结束",
            title: match turn_status {
                "running" => "进行中".into(),
                "failed" => "执行失败".into(),
                "interrupted" => "已中断".into(),
                _ => "本轮完成".into(),
            },
            summary: format!("{} 步 · {} 次工具", *step_idx, *total_tools),
            status: turn_status,
            tools: Vec::new(),
            full_detail: String::new(),
        });
        turns.push(FlowTurnGroup {
            turn: cur_turn,
            status: turn_status,
            steps_count: *step_idx,
            tools_count: *total_tools,
            nodes: std::mem::take(nodes),
        });
        *step_idx = 0;
        *total_tools = 0;
    };

    for blk in &app.transcript_blocks {
        match blk {
            TranscriptBlock::User {
                turn,
                text,
                interjection: false,
                ..
            } => {
                if cur_turn > 0 && !nodes.is_empty() {
                    finish_turn(
                        &mut turns,
                        cur_turn,
                        &mut nodes,
                        &mut pending_tools,
                        &mut step_idx,
                        &mut total_tools,
                        turn_status,
                    );
                }
                cur_turn = if *turn > 0 { *turn } else { turns.len() + 1 };
                turn_status = "done";
                nodes.push(FlowCardNode {
                    id: format!("t{cur_turn}-req"),
                    kind: "request",
                    kind_label: "用户请求",
                    title: plain_snippet(text, 44),
                    summary: plain_snippet(text, 90),
                    status: "done",
                    tools: Vec::new(),
                    full_detail: text.clone(),
                });
            }
            TranscriptBlock::Tool {
                meta, status, ..
            } => {
                if cur_turn == 0 {
                    cur_turn = 1;
                }
                total_tools += 1;
                pending_tools.push((
                    meta.title.clone(),
                    meta.summary.clone(),
                    status.clone(),
                ));
                if status == "running" {
                    turn_status = "running";
                }
            }
            TranscriptBlock::Subagent {
                title,
                status,
                summary,
                ..
            } => {
                if cur_turn == 0 {
                    cur_turn = 1;
                }
                total_tools += 1;
                pending_tools.push((
                    format!("子代理 · {title}"),
                    summary.clone(),
                    status.clone(),
                ));
            }
            TranscriptBlock::Assistant {
                seq,
                text,
                reasoning,
                streaming,
                ..
            } => {
                if cur_turn == 0 {
                    cur_turn = 1;
                }
                flush_tools_as_step(&mut nodes, &mut pending_tools, cur_turn, &mut step_idx);
                if *streaming {
                    turn_status = "running";
                }
                if !text.trim().is_empty() {
                    step_idx += 1;
                    nodes.push(FlowCardNode {
                        id: format!("t{cur_turn}-reply-{seq}"),
                        kind: "reply",
                        kind_label: "回复",
                        title: plain_snippet(text, 48),
                        summary: if !reasoning.trim().is_empty() {
                            format!("含思考过程 · {}", plain_snippet(text, 76))
                        } else {
                            plain_snippet(text, 92)
                        },
                        status: if *streaming { "running" } else { "done" },
                        tools: Vec::new(),
                        full_detail: text.clone(),
                    });
                }
            }
            TranscriptBlock::TurnError {
                message,
                interrupted,
                ..
            } => {
                turn_status = if *interrupted { "interrupted" } else { "failed" };
                flush_tools_as_step(&mut nodes, &mut pending_tools, cur_turn, &mut step_idx);
                nodes.push(FlowCardNode {
                    id: format!("t{cur_turn}-err"),
                    kind: "step",
                    kind_label: if *interrupted { "已中断" } else { "错误" },
                    title: plain_snippet(message, 46),
                    summary: plain_snippet(message, 90),
                    status: turn_status,
                    tools: Vec::new(),
                    full_detail: message.clone(),
                });
            }
            _ => {}
        }
    }

    if app.is_active_running() {
        turn_status = "running";
    }
    if cur_turn > 0 || !nodes.is_empty() || !pending_tools.is_empty() {
        if cur_turn == 0 {
            cur_turn = 1;
        }
        finish_turn(
            &mut turns,
            cur_turn,
            &mut nodes,
            &mut pending_tools,
            &mut step_idx,
            &mut total_tools,
            turn_status,
        );
    }

    turns
}

pub fn view_flow_canvas<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let ochre = rgba(p.ochre);

    let turns = build_flow_turns(app);
    let shown = app
        .flow
        .selected_turn
        .and_then(|t| turns.iter().find(|g| g.turn == t))
        .or_else(|| turns.last());

    // Top bar matching React `FlowView.tsx`
    let mut top_bar = row![
        text("流程图")
            .size(14.5)
            .font(bold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    if !turns.is_empty() {
        let mut picker = row![].spacing(4).align_y(Alignment::Center);
        for g in &turns {
            let active = shown.is_some_and(|s| s.turn == g.turn);
            picker = picker.push(
                button(
                    text(format!("第 {} 轮", g.turn))
                        .size(11.5)
                        .font(if active { semibold_font() } else { ui_font() })
                        .shaping(text::Shaping::Advanced)
                        .color(if active { p.brand_ink } else { ink2 }),
                )
                .padding([4, 10])
                .style(flat_button(
                    if active { brand } else { p.bg_tint_solid },
                    p.bg_tint_hover,
                    ink1,
                    capsule_cut_radius(),
                ))
                .on_press(Message::SelectFlowTurn(Some(g.turn))),
            );
        }
        top_bar = top_bar.push(picker);
    }

    if let Some(g) = shown {
        let state_lbl = match g.status {
            "running" => "进行中",
            "failed" => "失败",
            "interrupted" => "已中断",
            _ => "完成",
        };
        let sum = if g.tools_count > 0 {
            format!("{state_lbl} · {} 步 · {} 次工具", g.steps_count, g.tools_count)
        } else {
            format!("{state_lbl} · {} 步", g.steps_count)
        };
        top_bar = top_bar.push(
            text(sum)
                .size(11.5)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
    }

    top_bar = top_bar.push(space::horizontal());

    if app.is_active_running() {
        top_bar = top_bar.push(
            container(
                row![
                    leaf_dot(6.0, brand),
                    text("运行中")
                        .size(11.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .padding([3, 9])
            .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
        );
    }

    let Some(turn_group) = shown else {
        return container(
            column![
                top_bar,
                container(
                    column![
                        ui_icon(UiIcon::Doc, 26.0, ink3),
                        text("当前会话暂无可展示的执行流程")
                            .size(13.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    ]
                    .spacing(10)
                    .align_x(Alignment::Center),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| flat_surface(p.bg_tint_panel, 20.0.into())),
            ]
            .spacing(12)
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::from([10, 22]))
        .into();
    };

    // Vertical Pure-Paper Flow Cards with clean vertical connectors
    let mut flow_col = column![]
        .spacing(0)
        .align_x(Alignment::Center)
        .width(Length::Fixed(520.0))
        .padding(Padding::from([20, 0]));

    let total_nodes = turn_group.nodes.len();
    for (idx, node) in turn_group.nodes.iter().enumerate() {
        let is_sel = app.flow.selected_frame_id.as_deref() == Some(node.id.as_str());
        let dot_c = match node.status {
            "running" => ochre,
            "failed" => coral,
            "interrupted" => ochre,
            _ => brand,
        };

        let card: Element<'a, Message> = if node.kind == "end" {
            let (bg, fg) = match node.status {
                "failed" => (p.coral_soft, coral),
                "running" | "interrupted" => (p.ochre_soft, ink1),
                _ => (p.brand_soft, brand_deep),
            };
            container(
                row![
                    leaf_dot(6.5, dot_c),
                    text(node.title.clone())
                        .size(12.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(fg),
                    text(format!("· {}", node.summary))
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(7)
                .align_y(Alignment::Center),
            )
            .padding([6, 16])
            .style(move |_| flat_surface(bg, 999.0.into()))
            .into()
        } else {
            let base_bg = if is_sel {
                p.brand_soft
            } else if node.kind == "request" {
                p.bg_user
            } else {
                p.bg_paper
            };
            let eyebrow_c = match node.kind {
                "request" => brand_deep,
                "reply" => brand_deep,
                _ => ink3,
            };
            let mut inner = column![
                row![
                    leaf_dot(6.5, dot_c),
                    text(node.kind_label)
                        .size(10.5)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(eyebrow_c),
                    space::horizontal(),
                    if !node.tools.is_empty() {
                        Element::from(
                            container(
                                text(format!("{} 次工具", node.tools.len()))
                                    .size(10.0)
                                    .font(mono_font())
                                    .color(brand_deep),
                            )
                            .padding([2, 7])
                            .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
                        )
                    } else {
                        space().into()
                    },
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                text(node.title.clone())
                    .size(13.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            ]
            .spacing(5)
            .width(Length::Fill);

            if !node.summary.is_empty()
                && node.summary != node.title
                && !node.summary.starts_with(node.title.trim_end_matches('…'))
            {
                inner = inner.push(
                    text(node.summary.clone())
                        .size(11.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                );
            }

            button(inner)
                .width(Length::Fill)
                .padding(Padding::from([12, 16]))
                .style(flat_button(base_bg, p.bg_tint_hover, ink1, 16.0.into()))
                .on_press(Message::SelectFlowFrame(Some(node.id.clone())))
                .into()
        };

        flow_col = flow_col.push(card);

        // Crisp vertical connector stem between cards
        if idx + 1 < total_nodes {
            flow_col = flow_col.push(
                column![
                    container(space())
                        .width(Length::Fixed(1.8))
                        .height(Length::Fixed(18.0))
                        .style(move |_| flat_surface(ink4, 999.0.into())),
                    ui_icon(UiIcon::ChevronDown, 11.0, ink4),
                ]
                .spacing(0)
                .align_x(Alignment::Center),
            );
        }
    }

    let stage = container(
        paper_scroll(
            container(flow_col)
                .width(Length::Fill)
                .align_x(Alignment::Center),
            p,
        )
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_panel, 18.0.into()));

    let selected_node = app
        .flow
        .selected_frame_id
        .as_deref()
        .and_then(|id| turn_group.nodes.iter().find(|n| n.id == id));

    let body_area: Element<'a, Message> = if let Some(sel) = selected_node {
        let mut dcol = column![
            row![
                text(sel.kind_label)
                    .size(11.5)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
                space::horizontal(),
                button(ui_icon(UiIcon::Close, 14.0, ink3))
                    .padding(3)
                    .style(ghost_button(ink3, ink1))
                    .on_press(Message::SelectFlowFrame(None)),
            ]
            .align_y(Alignment::Center),
            text(sel.title.clone())
                .size(14.0)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        ]
        .spacing(10);

        if !sel.tools.is_empty() {
            let mut tcol = column![].spacing(6);
            for (title, summary, st) in &sel.tools {
                let st_c = if st == "error" {
                    coral
                } else if st == "running" {
                    ochre
                } else {
                    brand
                };
                tcol = tcol.push(
                    container(
                        column![
                            row![
                                leaf_dot(6.0, st_c),
                                text(title.clone())
                                    .size(12.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink1),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center),
                            if !summary.is_empty() {
                                Element::from(
                                    text(summary.clone())
                                        .size(11.0)
                                        .font(mono_font())
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink3),
                                )
                            } else {
                                space().into()
                            },
                        ]
                        .spacing(3),
                    )
                    .padding(Padding::from([8, 10]))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into())),
                );
            }
            dcol = dcol.push(paper_scroll(tcol, p).height(Length::Fill));
        } else if !sel.full_detail.is_empty() {
            dcol = dcol.push(
                container(
                    paper_scroll(
                        text(sel.full_detail.chars().take(4000).collect::<String>())
                            .size(12.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                        p,
                    )
                    .height(Length::Fill),
                )
                .padding(12)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(move |_| flat_surface(p.bg_tint_solid, 12.0.into())),
            );
        }

        let drawer = container(dcol)
            .width(Length::Fixed(app.splits.flow_right_width))
            .height(Length::Fill)
            .padding(14)
            .style(move |_| flat_surface(p.bg_paper, 18.0.into()));

        row![
            stage,
            panel_resizer(app, ResizeSide::FlowRight, p),
            drawer,
        ]
        .spacing(2)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    } else {
        stage.into()
    };

    container(
        column![top_bar, body_area]
            .spacing(10)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(Padding {
        top: 6.0,
        right: 18.0,
        bottom: 14.0,
        left: 18.0,
    })
    .into()
}

// =========================================================================
// T16 · SESSION-BOUND BLUEPRINT OBSERVER TAB (`BlueprintObserverHost`)
// =========================================================================

fn view_observer_body<'a>(
    app: &'a AppRuntime,
    p: Palette,
    cache: &MacTextCache,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let content_w = (app.workspace_columns().right.max(MIN_INSPECTOR_WIDTH) - 56.0).max(220.0);

    let cfg = app.observer.state.as_ref().map(|s| &s.config);
    let auto_on = cfg.map(|c| c.auto_inspect).unwrap_or(true);
    let obs_running = app.observer_is_running();

    // Bound session title (explicitly tied to watched_task_id)
    let bound_title = app
        .active_task()
        .and_then(|t| {
            t.title
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| (!t.prompt.trim().is_empty()).then_some(t.prompt.as_str()))
        })
        .map(|s| truncate_tab_label(s.lines().next().unwrap_or(s), 26))
        .unwrap_or_else(|| "当前会话".to_string());

    // Resolve Observer's active model (dedicated observer model, or fallback to main orchestrator model)
    // and its valid per-model reasoning effort strictly against declared capabilities.
    let (_obs_prov, obs_model, obs_follow_main, obs_effort) =
        app.resolved_observer_model_and_effort();
    let active_model_text = if obs_model.is_empty() {
        "选择模型".to_string()
    } else if obs_follow_main {
        format!("{} (主)", truncate_tab_label(&obs_model, 16))
    } else {
        truncate_tab_label(&obs_model, 20)
    };

    let mut top_col = column![].spacing(8);

    // 1. Bound session + Auto-Inspect + Inspect Now controls
    let bound_banner = container(
        row![
            leaf_dot(6.5, if obs_running { rgba(p.ochre) } else { brand }),
            column![
                text("蓝图观察者 · 绑定当前会话")
                    .size(11.5)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text(bound_title)
                    .size(10.5)
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(1)
            .width(Length::Fill),
            button(
                text(if auto_on { "自动巡检: 开" } else { "自动巡检: 关" })
                    .size(10.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(if auto_on { p.brand_ink } else { ink2 }),
            )
            .padding([4, 9])
            .style(flat_button(
                if auto_on { brand } else { p.bg_tint_solid },
                p.bg_tint_hover,
                if auto_on { p.brand_ink } else { ink1 },
                capsule_cut_radius(),
            ))
            .on_press(Message::ObserverToggleAutoInspect),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([8, 11])
    .style(move |_| flat_surface(p.bg_paper, 12.0.into()));
    top_col = top_col.push(bound_banner);

    // 2. Active Model Picker trigger + Action buttons + Context/Cost badge
    let mut obs_m_row = row![
        leaf_dot(5.5, brand),
        text(active_model_text)
            .size(11.0)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(ink1),
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    if !obs_effort.is_empty() {
        obs_m_row = obs_m_row.push(
            text(crate::kernel::effort_word_zh(&obs_effort).to_string())
                .size(10.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
    }
    obs_m_row = obs_m_row.push(ui_icon(UiIcon::ChevronDown, 10.0, ink3));

    let model_btn = button(obs_m_row)
        .padding([5, 9])
        .style(flat_button(
            if app.model_picker.target == Some(ModelPickerTarget::Observer) {
                p.brand_soft
            } else {
                p.bg_paper
            },
            p.bg_tint_hover,
            ink1,
            capsule_cut_radius(),
        ))
        .on_press(Message::OpenModelPicker(ModelPickerTarget::Observer));

    let mut action_row = row![
        model_btn,
        space::horizontal(),
        leaf_primary_btn("立即巡检", p, Message::ObserverInspectNow),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    if app.is_active_running() {
        action_row = action_row.push(
            button(
                text("停主任务")
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(coral),
            )
            .padding([6, 9])
            .style(flat_button(
                p.coral_soft,
                p.bg_tint_hover,
                coral,
                capsule_cut_radius(),
            ))
            .on_press(Message::CancelRunningTask),
        );
    }
    top_col = top_col.push(action_row);

    if let Some(ctx) = &app.observer.cached_context {
        top_col = top_col.push(
            row![
                text("观察者消耗")
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
                crate::views::chat::view_context_usage_pill(ctx, p, app.tone.ring_track(), true),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
    }

    // 3. Observer Model & Per-Model Thinking Level selector now renders via floating `view_model_picker_overlay`!

    // 4. Suggestion card (if unhandled suggestion exists)
    if let Some(obs) = &app.observer.state
        && let Some(sug) = &obs.link.latest_suggestion
        && !obs.link.dismissed_suggestion_ids.iter().any(|id| id == &sug.id)
    {
        top_col = top_col.push(
            container(
                column![
                    row![
                        leaf_dot(
                            6.5,
                            if sug.severity == "high" || sug.severity == "blocker" {
                                coral
                            } else {
                                brand
                            },
                        ),
                        text(format!("{} · {}", sug.title, sug.severity))
                            .size(12.5)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center),
                    text(sug.reason.clone())
                        .size(12.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    row![
                        leaf_primary_btn(
                            "注入主会话纠偏",
                            p,
                            Message::ObserverInterjectSuggestion(if sug.interject.is_empty() {
                                sug.reason.clone()
                            } else {
                                sug.interject.clone()
                            }),
                        ),
                        button(
                            text("忽略")
                                .size(11.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        )
                        .padding([6, 8])
                        .style(ghost_button(ink3, ink1))
                        .on_press(Message::ObserverDismissSuggestion(sug.id.clone())),
                    ]
                    .spacing(8),
                ]
                .spacing(8),
            )
            .padding(Padding::from([12, 14]))
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_paper, 14.0.into())),
        );
    }

    // 5. Live Observer Conversation Transcript (`link.observer_task_id`)
    let transcript_area: Element<'a, Message> = if app.observer.blocks.is_empty() && !obs_running {
        container(
            container(
                column![
                    ui_icon(UiIcon::Doc, 22.0, ink3),
                    text("观察者已绑定当前会话")
                        .size(12.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    text("点击「立即巡检」对照蓝图审查主会话，或在下方直接向观察者提问")
                        .size(11.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(6)
                .align_x(Alignment::Center),
            )
            .padding(20)
            .width(Length::Fill)
            .align_x(Alignment::Center)
            .style(move |_| flat_surface(p.bg_paper, 14.0.into())),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    } else {
        let mut stream = column![].spacing(9).width(Length::Fill);
        let start = app.observer.blocks.len().saturating_sub(36);
        for blk in &app.observer.blocks[start..] {
            match blk {
                TranscriptBlock::User { text: body, .. } if !body.trim().is_empty() => {
                    stream = stream.push(
                        container(
                            text(body.clone())
                                .size(12.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                        )
                        .padding([8, 11])
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_user, 12.0.into())),
                    );
                }
                TranscriptBlock::Tool { meta, status, .. } => {
                    let is_err = status == "error";
                    let short_sum = truncate_tab_label(&meta.summary, 28);
                    stream = stream.push(
                        container(
                            row![
                                tool_icon_badge(meta.icon, app.tone.is_dark(), is_err),
                                text(meta.title.clone())
                                    .size(11.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(if is_err { coral } else { ink1 }),
                                text(short_sum)
                                    .size(10.5)
                                    .font(mono_font())
                                    .color(ink3),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center),
                        )
                        .padding([4, 8])
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_paper, 9.0.into())),
                    );
                }
                TranscriptBlock::Assistant { text: body, .. } if !body.trim().is_empty() => {
                    stream = stream.push(render_markdown(
                        body,
                        content_w,
                        p,
                        cache,
                        MarkdownMedia { workspace: &app.active_workspace(), document: None },
                        |code| Message::CopyToClipboard(code, "已复制代码".into()),
                        Message::OpenLink,
                    ));
                }
                _ => {}
            }
        }
        if obs_running {
            stream = stream.push(
                row![
                    leaf_dot(6.0, brand),
                    text("观察者正在巡检并分析…")
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }
        paper_scroll(stream, p)
            .height(Length::Fill)
            .width(Length::Fill)
            .into()
    };

    // 6. Observer Chat Input
    let input_box = container(
        row![
            text_input("向观察者提问或下达巡检指示…", &app.observer.draft)
                .on_input(Message::ObserverDraftChanged)
                .on_submit(Message::ObserverSendChat)
                .size(12.5)
                .padding([4, 0])
                .style(borderless_input(p)),
            leaf_primary_btn("发送", p, Message::ObserverSendChat),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([9, 12]))
    .style(move |_| flat_surface(p.bg_paper, composer_radius()));

    container(
        column![top_col, transcript_area, input_box]
            .spacing(10)
            .height(Length::Fill)
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(Padding {
        top: 2.0,
        right: 14.0,
        bottom: 14.0,
        left: 14.0,
    })
    .into()
}

