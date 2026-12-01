//! Right Tonal Inspector (`预览 | 变更` — exact React `CodexRightPanel.tsx`),
//! interactive `FlowView` canvas, and detachable `BlueprintObserver` drawer —
//! all in Pure Paper Flat style.

use crate::icons::{UiIcon, brand_mark, material_file_icon, tool_icon_badge, ui_icon};
use crate::kernel::{
    DiffLineKind, FileOpenKind, classify_file_open_kind, compact_relative_time,
    compute_diff_render_lines, workspace_basename,
};
use crate::markdown_view::render_markdown;
use crate::preview_syntax::{self, MAX_RENDER_LINES};
use crate::state::*;
use crate::text_cache::MacTextCache;
use crate::theme::*;
use crate::views::{
    bold_font, leaf_primary_btn, mono_font, panel_resizer, semibold_font, ui_font,
};
use crate::widgets::leaf_dot;
use iced::widget::{
    Id, button, column, container, image, rich_text, row, scrollable, space, span, svg, text,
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
        background: Background::Color(p.bg_paper),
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

pub const PREVIEW_CODE_LINE_HEIGHT: f32 = 19.0;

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
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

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
        InspectorTab::Changes => {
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
            let tid = app.active_task_id.clone().unwrap_or_default();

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

            if let Some(diff) = &app.active_diff {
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
                        DiffLineKind::HunkHeader => ("@", ink3, None),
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
                col = col.push(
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
                    .height(Length::FillPortion(5))
                    .style(move |_| flat_surface(p.bg_paper, 14.0.into())),
                );
            }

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

                let list_h = if app.active_diff.is_some() {
                    Length::FillPortion(4)
                } else {
                    Length::Fill
                };
                col = col.push(
                    paper_scroll(
                        turns_col.padding(Padding {
                            right: 6.0,
                            ..Padding::ZERO
                        }),
                        p,
                    )
                    .height(list_h),
                );
            }

            col.into()
        }
        InspectorTab::Preview => {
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
                    } else {
                        toolbar = toolbar.push(
                            button(
                                text(if tab.edit_mode { "行号视图" } else { "编辑代码" })
                                    .size(10.5)
                                    .font(semibold_font())
                                    .wrapping(text::Wrapping::None)
                                    .shaping(text::Shaping::Advanced)
                                    .color(if tab.edit_mode { ink2 } else { brand_deep }),
                            )
                            .padding([3, 8])
                            .style(flat_button(
                                if tab.edit_mode { p.bg_paper } else { p.brand_soft },
                                p.bg_tint_hover,
                                ink1,
                                capsule_cut_radius(),
                            ))
                            .on_press(Message::PreviewToggleEditMode),
                        );
                    }

                    if tab.edit_mode && (tab.dirty || tab.saving) {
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
                    } else if is_markdown_path(&tab.path) && !tab.markdown_source && !tab.edit_mode {
                        let md_el = render_markdown(
                            &doc.text,
                            (app.right_panel_width - 54.0).max(180.0),
                            p,
                            cache,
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
                    } else if tab.edit_mode {
                        // Direct editable code editor (`CodeFileEditor` parity)
                        let editor = text_editor(&tab.editor)
                            .on_action(Message::PreviewEditorAction)
                            .font(mono_font())
                            .size(12.0)
                            .padding(10)
                            .height(Length::Fill)
                            .style(preview_code_editor_style(p))
                            .highlight_with::<Highlighter>(
                                preview_syntax::settings(&tab.path, app.tone.is_dark()),
                                preview_syntax::editor_format,
                            );
                        col = col.push(
                            container(editor)
                                .padding(4)
                                .width(Length::Fill)
                                .height(Length::FillPortion(7))
                                .style(move |_| flat_surface(p.bg_paper, 14.0.into())),
                        );
                    } else {
                        // Line-numbered monospace code view with `#L` / `#Lstart-Lend` highlight
                        let mut syntax = tab.syntax.borrow_mut();
                        let colors = syntax.lines(
                            preview_syntax::settings(&tab.path, app.tone.is_dark()),
                            &doc.text,
                        );
                        let total_lines = doc.text.lines().count();
                        let gutter_w = if total_lines >= 1000 { 42.0 } else { 34.0 };
                        let mut code_col = column![].spacing(0);

                        for (idx, (raw_line, colors)) in doc.text.lines().zip(colors).enumerate() {
                            let line_no = idx + 1;
                            let highlighted = tab
                                .highlight_lines
                                .is_some_and(|(s, e)| line_no >= s && line_no <= e);
                            let accent: Element<'a, Message> = if highlighted {
                                container(space())
                                    .width(Length::Fixed(3.0))
                                    .height(Length::Fixed(PREVIEW_CODE_LINE_HEIGHT - 2.0))
                                    .style(move |_| flat_surface(brand, 2.0.into()))
                                    .into()
                            } else {
                                space().width(Length::Fixed(3.0)).into()
                            };

                            let gutter = container(
                                text(format!("{line_no}"))
                                    .size(10.5)
                                    .font(mono_font())
                                    .wrapping(text::Wrapping::None)
                                    .color(if highlighted { brand_deep } else { ink3 }),
                            )
                            .width(Length::Fixed(gutter_w))
                            .align_x(Alignment::End)
                            .padding(Padding {
                                right: 8.0,
                                ..Padding::ZERO
                            });

                            let code_span: Element<'a, Message> = if colors.is_empty() {
                                let line = if raw_line.is_empty() { " " } else { raw_line };
                                text(line.replace('\t', "    "))
                                    .size(11.2)
                                    .font(mono_font())
                                    .wrapping(text::Wrapping::None)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink1)
                                    .into()
                            } else {
                                let mut spans = Vec::<text::Span<'_, (), _>>::new();
                                let mut end = 0;
                                for (range, color) in colors {
                                    if range.start > end {
                                        spans.push(span(
                                            raw_line[end..range.start].replace('\t', "    "),
                                        ));
                                    }
                                    spans.push(
                                        span(raw_line[range.clone()].replace('\t', "    ")).color(*color),
                                    );
                                    end = range.end;
                                }
                                if end < raw_line.len() {
                                    spans.push(span(raw_line[end..].replace('\t', "    ")));
                                }
                                rich_text(spans)
                                    .size(11.2)
                                    .font(mono_font())
                                    .wrapping(text::Wrapping::None)
                                    .color(ink1)
                                    .into()
                            };

                            let line_row = row![accent, gutter, code_span]
                                .spacing(4)
                                .align_y(Alignment::Center);

                            let row_box = container(line_row)
                                .height(Length::Fixed(PREVIEW_CODE_LINE_HEIGHT))
                                .padding(Padding {
                                    right: 12.0,
                                    ..Padding::ZERO
                                })
                                .align_y(Alignment::Center)
                                .style(move |_| {
                                    if highlighted {
                                        flat_surface(p.brand_soft, 4.0.into())
                                    } else {
                                        container::Style::default()
                                    }
                                });

                            code_col = code_col.push(row_box);
                        }

                        if total_lines > MAX_RENDER_LINES {
                            code_col = code_col.push(
                                container(
                                    text(format!(
                                        "… 仅展示前 {MAX_RENDER_LINES} 行（共 {total_lines} 行）"
                                    ))
                                    .size(11.0)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                                )
                                .padding([6, 12]),
                            );
                        }

                        let scroller = scrollable(code_col)
                            .id(preview_code_scroll_id())
                            .direction(scrollable::Direction::Both {
                                vertical: scrollable::Scrollbar::new()
                                    .width(6)
                                    .scroller_width(5)
                                    .margin(2),
                                horizontal: scrollable::Scrollbar::new()
                                    .width(5)
                                    .scroller_width(4)
                                    .margin(2),
                            })
                            .style(paper_scrollbar_style(p))
                            .width(Length::Fill)
                            .height(Length::Fill);

                        col = col.push(
                            container(scroller)
                                .padding(Padding::from([8, 6]))
                                .width(Length::Fill)
                                .height(Length::FillPortion(7))
                                .style(move |_| flat_surface(p.bg_paper, 14.0.into())),
                        );
                    }
                }
            } else {
                col = col.push(
                    container(
                        column![
                            ui_icon(UiIcon::Doc, 22.0, ink3),
                            text("选择下方工作区文件或点击对话中的文件链接预览")
                                .size(12.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        ]
                        .spacing(8)
                        .align_x(Alignment::Center),
                    )
                    .padding(16)
                    .width(Length::Fill)
                    .height(Length::FillPortion(5))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(move |_| flat_surface(p.bg_paper, 14.0.into())),
                );
            }

            // 4. Compact workspace file picker list below preview (Material icons + kind hint)
            let mut flist = column![].spacing(2);
            for path in app.workspace_files.iter().take(60) {
                let active = active_tab.is_some_and(|t| t.path == *path);
                let kind_badge: Option<&'static str> = match classify_file_open_kind(path) {
                    FileOpenKind::Plugin { .. } => Some("插件 ↗"),
                    FileOpenKind::Image { .. } => Some("图片"),
                    FileOpenKind::Code { .. } => None,
                };
                let mut frow = row![
                    material_file_icon(path, 16.0),
                    text(path.clone())
                        .size(11.5)
                        .font(if active { semibold_font() } else { mono_font() })
                        .wrapping(text::Wrapping::None)
                        .color(if active { ink1 } else { ink2 }),
                    space::horizontal(),
                ]
                .spacing(7)
                .align_y(Alignment::Center)
                .width(Length::Fill);

                if let Some(badge) = kind_badge {
                    frow = frow.push(
                        text(badge)
                            .size(10.0)
                            .font(semibold_font())
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    );
                }

                flist = flist.push(
                    button(frow)
                    .width(Length::Fill)
                    .padding([4, 8])
                    .style(flat_button(
                        if active {
                            p.brand_soft
                        } else {
                            Color::TRANSPARENT
                        },
                        p.bg_tint_hover,
                        ink1,
                        8.0.into(),
                    ))
                    .on_press(Message::PreviewFile(path.clone())),
                );
            }
            let list_portion = if active_tab.is_some() { 3 } else { 5 };
            col = col.push(
                container(
                    paper_scroll(
                        flist.padding(Padding {
                            right: 6.0,
                            ..Padding::ZERO
                        }),
                        p,
                    )
                    .width(Length::Fill)
                    .height(Length::Fill),
                )
                .padding(Padding::from([8, 6]))
                .width(Length::Fill)
                .height(Length::FillPortion(list_portion))
                .style(move |_| flat_surface(p.bg_paper, 14.0.into())),
            );
            col.into()
        }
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
        .width(Length::Fixed(app.right_panel_width))
        .height(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()))
        .into()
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

    let panel_w = app.right_panel_width.clamp(320.0, 680.0);
    let content_w = (panel_w - 44.0).max(240.0);
    let mode = app.code_chat.mode.unwrap_or(SidebarMode::Code);
    let running = app.code_chat_is_running();
    let dock_task = app
        .code_chat
        .task_id
        .as_deref()
        .and_then(|tid| app.tasks.iter().find(|t| t.task_id == tid));
    let ws = app.active_workspace();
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

    let active_label: String = if let Some(t) = dock_task {
        let raw = t
            .title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(t.prompt.as_str());
        let cleaned: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if cleaned.chars().count() > 18 {
            format!("{}…", cleaned.chars().take(17).collect::<String>())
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

    let sub_bar = container(
        row![mode_switch, session_pill, space::horizontal()]
            .spacing(8)
            .align_y(Alignment::Center),
    )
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
                let clean: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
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
    } else if app.code_chat.blocks.is_empty() && !running {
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
                TranscriptBlock::User { text: body, .. } => {
                    stream = stream.push(
                        container(
                            text(body.clone())
                                .size(12.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                        )
                        .padding([9, 12])
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_user, 14.0.into())),
                    );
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
                TranscriptBlock::Assistant { text: body, .. } if !body.trim().is_empty() => {
                    stream = stream.push(render_markdown(
                        body,
                        content_w,
                        p,
                        cache,
                        |code| Message::CopyToClipboard(code, "已复制代码".into()),
                        Message::OpenLink,
                    ));
                }
                _ => {}
            }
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
        container(paper_scroll(stream, p).height(Length::Fill).width(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding::from([8, 14]))
            .into()
    };

    // 4. Footer: Full Main-Composer Capabilities (Permission, Model+Effort, Attachments, Context+Billing, Queue/Interject)
    let mut footer_col = column![].spacing(7).width(Length::Fill);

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
            let active = app.permission_mode == id;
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
                .on_press(Message::SelectPermissionMode(id.into()))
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
                    perm_opt("read_only", "只读模式", "仅查阅文件，不修改代码也不执行命令", UiIcon::ShieldCheck, ink2),
                    perm_opt("ask", "执行前询问", "写入与命令需逐条确认", UiIcon::ShieldAsk, brand),
                    perm_opt("full_access", "完全权限", "自动执行命令与文件修改", UiIcon::Bolt, coral),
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

    // Compact Row 1: Attach + Permission + Context/Cache/Billing pill
    let (perm_label, perm_icon, perm_bg, perm_fg) = match app.permission_mode.as_str() {
        "read_only" => ("只读", UiIcon::ShieldCheck, p.bg_tint_solid, ink2),
        "full_access" => ("完全权限", UiIcon::Bolt, p.coral_soft, coral),
        _ => ("执行前询问", UiIcon::ShieldAsk, p.brand_soft, brand_deep),
    };
    let mut row1 = row![
        button(ui_icon(UiIcon::Plus, 13.5, ink2))
            .padding([4, 6])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 8.0.into()))
            .on_press(Message::CodeChatPickAttachment),
        button(
            row![
                ui_icon(perm_icon, 12.0, perm_fg),
                text(perm_label)
                    .size(10.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(perm_fg),
                ui_icon(UiIcon::ChevronDown, 9.5, perm_fg),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding([3, 7])
        .style(flat_button(perm_bg, p.bg_tint_hover, perm_fg, capsule_cut_radius()))
        .on_press(Message::CodeChatTogglePermMenu),
        space::horizontal(),
    ]
    .spacing(5)
    .align_y(Alignment::Center);

    if app.code_chat.task_id.is_some()
        && let Some(ctx) = &app.code_chat.cached_context
    {
        row1 = row1.push(crate::views::chat::view_context_usage_pill(
            ctx,
            p,
            app.tone.ring_track(),
            true,
        ));
    }
    comp_inner = comp_inner.push(row1);

    // Compact Row 2: Clickable Model + Resolved Per-Model Effort selector | Mid-turn Queue/Interject + Send/Stop
    let model_label = app
        .settings_summary
        .as_ref()
        .map(|s| s.orchestrator_model.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("选择模型");
    let resolved_eff = app.resolved_main_effort();
    let mut m_row = row![
        leaf_dot(5.5, brand),
        text(truncate_tab_label(model_label, 18))
            .size(11.0)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(ink1),
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    if !resolved_eff.is_empty() {
        m_row = m_row.push(
            text(crate::kernel::effort_word_zh(&resolved_eff).to_string())
                .size(10.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
    }
    if app.fast_mode
        && app
            .settings_summary
            .as_ref()
            .and_then(|s| s.active_model())
            .is_some_and(|m| m.fast_mode)
    {
        m_row = m_row.push(
            text("⚡")
                .size(10.0)
                .shaping(text::Shaping::Advanced)
                .color(rgba(p.ochre)),
        );
    }
    m_row = m_row.push(ui_icon(UiIcon::ChevronDown, 10.0, ink3));

    let model_btn = button(m_row)
        .padding([4, 8])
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
    let mut row2 = row![model_btn, space::horizontal()]
        .spacing(6)
        .align_y(Alignment::Center);

    if running && has_content {
        row2 = row2
            .push(
                button(
                    text("排队")
                        .size(10.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                )
                .padding([4, 8])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
                .on_press(Message::CodeChatQueuePrompt),
            )
            .push(
                button(
                    text("插话")
                        .size(10.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(p.brand_ink),
                )
                .padding([4, 9])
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
    row2 = row2.push(action_btn);
    comp_inner = comp_inner.push(row2);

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
    let content_w = (app.right_panel_width - 56.0).max(220.0);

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

