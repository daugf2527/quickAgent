//! Embedded in-window Pure-Paper Markdown Studio (`ActiveDock::Markdown`).

use crate::icons::{UiIcon, material_studio_icon, ui_icon};
use crate::markdown_view::{MarkdownMedia, render_markdown};
use crate::state::{
    ActiveDock, AppRuntime, MarkdownMessage, MarkdownSidebarTab, MarkdownViewMode, Message,
};
use crate::text_cache::MacTextCache;
use crate::theme::{
    Palette, borderless_input, flat_button, flat_surface, ghost_button, paper_scroll, rgba,
};
use crate::views::ui::{paper_input_style, truncate_display_units};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, space, text, text_editor, text_input};
use iced::{Alignment, Border, Color, Element, Length, Padding};

const SIDEBAR_WIDTH: f32 = 256.0;

fn view_sidebar<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use MarkdownMessage::*;
    let md = &app.markdown_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let tab_btn = |tab: MarkdownSidebarTab, label: &'static str| {
        let active = md.sidebar_tab == tab;
        button(
            container(
                text(label)
                    .size(11.5)
                    .font(if active { semibold_font() } else { ui_font() })
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if active { brand_deep } else { ink2 }),
            )
            .width(Length::Fill)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([5, 6])
        .style(flat_button(
            if active { p.bg_paper } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink1,
            7.0.into(),
        ))
        .on_press(Message::Markdown(SetSidebarTab(tab)))
    };

    let tab_switch = container(
        row![
            tab_btn(MarkdownSidebarTab::Files, "文档"),
            tab_btn(MarkdownSidebarTab::Outline, "大纲"),
        ]
        .spacing(2)
        .width(Length::Fill),
    )
    .padding(2)
    .width(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_hover, 9.0.into()));

    let mut body = column![tab_switch].spacing(8).width(Length::Fill);

    match md.sidebar_tab {
        MarkdownSidebarTab::Files => {
            let actions_row = row![
                text(format!("{} 篇文档", md.workspace_files.len()))
                    .size(11.0)
                    .font(mono_font())
                    .color(ink3),
                space::horizontal(),
                button(
                    text(if md.new_doc_open { "收起" } else { "+ 新建" })
                        .size(11.0)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .padding([4, 9])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 7.0.into()))
                .on_press(Message::Markdown(ToggleNewDoc(!md.new_doc_open))),
            ]
            .align_y(Alignment::Center)
            .width(Length::Fill);
            body = body.push(actions_row);

            if md.new_doc_open {
                let creator = container(
                    column![
                        text("新建 Markdown 文档")
                            .size(11.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                        text_input("例如 docs/notes.md", &md.new_doc_name)
                            .size(12.0)
                            .padding([6, 8])
                            .style(paper_input_style(p))
                            .on_input(|s| Message::Markdown(NewDocNameChanged(s)))
                            .on_submit(Message::Markdown(CreateNewDoc)),
                        row![
                            space::horizontal(),
                            button(
                                text("取消")
                                    .size(11.0)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink2),
                            )
                            .padding([4, 9])
                            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 7.0.into()))
                            .on_press(Message::Markdown(ToggleNewDoc(false))),
                            button(
                                text("创建")
                                    .size(11.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(p.brand_ink),
                            )
                            .padding([4, 11])
                            .style(flat_button(brand, brand_deep, p.brand_ink, 7.0.into()))
                            .on_press(Message::Markdown(CreateNewDoc)),
                        ]
                        .spacing(6),
                    ]
                    .spacing(7),
                )
                .padding(10)
                .width(Length::Fill)
                .style(move |_| {
                    flat_surface(p.bg_paper, 10.0.into()).border(Border {
                        color: rgba(p.ink_4).scale_alpha(0.28),
                        width: 1.0,
                        radius: 10.0.into(),
                    })
                });
                body = body.push(creator);
            }

            let search = container(
                row![
                    ui_icon(UiIcon::Search, 12.5, ink3),
                    text_input("搜索 Markdown…", &md.file_search)
                        .style(borderless_input(p))
                        .size(12.0)
                        .padding([4, 2])
                        .width(Length::Fill)
                        .on_input(|s| Message::Markdown(SearchChanged(s))),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([2, 9])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_paper, 8.0.into()));
            body = body.push(search);

            let needle = md.file_search.trim().to_lowercase();
            let mut list = column![].spacing(3).width(Length::Fill);
            let mut shown = 0usize;
            for rel in &md.workspace_files {
                if !needle.is_empty() && !rel.to_lowercase().contains(&needle) {
                    continue;
                }
                shown += 1;
                let active = md
                    .file_path
                    .as_deref()
                    .is_some_and(|fp| fp.ends_with(rel.as_str()));
                let fname = crate::kernel::workspace_basename(rel);
                let dir_hint = rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
                let mut item_col = column![
                    container(
                        text(truncate_display_units(&fname, 24))
                            .size(12.0)
                            .font(if active { semibold_font() } else { ui_font() })
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(if active { brand_deep } else { ink1 }),
                    )
                    .width(Length::Fill)
                    .clip(true),
                ]
                .spacing(1)
                .width(Length::Fill);
                if !dir_hint.is_empty() {
                    item_col = item_col.push(
                        container(
                            text(truncate_display_units(dir_hint, 28))
                                .size(10.0)
                                .font(mono_font())
                                .wrapping(text::Wrapping::None)
                                .color(ink3),
                        )
                        .width(Length::Fill)
                        .clip(true),
                    );
                }
                list = list.push(
                    button(
                        row![
                            ui_icon(UiIcon::Doc, 13.0, if active { brand } else { ink3 }),
                            item_col,
                        ]
                        .spacing(7)
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                    )
                    .width(Length::Fill)
                    .padding([6, 8])
                    .style(flat_button(
                        if active {
                            p.brand_soft
                        } else {
                            Color::TRANSPARENT
                        },
                        if active {
                            p.brand_soft
                        } else {
                            p.bg_tint_hover
                        },
                        ink1,
                        8.0.into(),
                    ))
                    .on_press(Message::Markdown(OpenFile(rel.clone()))),
                );
            }
            if shown == 0 {
                list = list.push(
                    container(
                        text("暂无匹配的 Markdown 文件")
                            .size(11.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    )
                    .padding([12, 8]),
                );
            }
            body = body.push(list);
        }
        MarkdownSidebarTab::Outline => {
            if md.headings.is_empty() {
                body = body.push(
                    container(
                        text("当前文档暂无标题大纲（使用 # / ## 创建标题）")
                            .size(11.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    )
                    .padding([12, 8]),
                );
            } else {
                let mut outline = column![].spacing(3).width(Length::Fill);
                for h in &md.headings {
                    let indent = ((h.level.saturating_sub(1)) as f32) * 12.0;
                    outline = outline.push(
                        button(
                            row![
                                space().width(Length::Fixed(indent)),
                                container(
                                    text(truncate_display_units(&h.title, 22))
                                        .size(if h.level == 1 { 12.2 } else { 11.5 })
                                        .font(if h.level <= 2 {
                                            semibold_font()
                                        } else {
                                            ui_font()
                                        })
                                        .wrapping(text::Wrapping::None)
                                        .shaping(text::Shaping::Advanced)
                                        .color(if h.level == 1 { ink1 } else { ink2 }),
                                )
                                .width(Length::Fill)
                                .clip(true),
                                text(format!("L{}", h.line))
                                    .size(9.5)
                                    .font(mono_font())
                                    .color(ink3),
                            ]
                            .spacing(4)
                            .align_y(Alignment::Center)
                            .width(Length::Fill),
                        )
                        .width(Length::Fill)
                        .padding([5, 8])
                        .style(flat_button(
                            Color::TRANSPARENT,
                            p.bg_tint_hover,
                            ink1,
                            7.0.into(),
                        ))
                        .on_press(Message::Markdown(JumpHeading(h.line))),
                    );
                }
                body = body.push(outline);
            }
        }
    }

    let panel = container(
        paper_scroll(body.padding(Padding::from([12, 12])), p)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fixed(SIDEBAR_WIDTH))
    .height(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_solid, 0.0.into()));

    let divider = container(space())
        .width(Length::Fixed(1.0))
        .height(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_hover, 0.0.into()));

    row![panel, divider].height(Length::Fill).into()
}

pub fn view_markdown_studio<'a>(
    app: &'a AppRuntime,
    p: Palette,
    cache: &MacTextCache,
) -> Element<'a, Message> {
    use MarkdownMessage::*;
    let md = &app.markdown_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let dark = app.tone.is_dark();

    let (lines, chars) = md.word_stats();

    let mode_btn = |mode: MarkdownViewMode, label: &'static str| {
        let active = md.view_mode == mode;
        button(
            text(label)
                .size(11.5)
                .font(if active { semibold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { brand_deep } else { ink2 }),
        )
        .padding([4, 10])
        .style(flat_button(
            if active { p.bg_paper } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink1,
            6.0.into(),
        ))
        .on_press(Message::Markdown(SetViewMode(mode)))
    };

    let mode_seg = container(
        row![
            mode_btn(MarkdownViewMode::Edit, "编辑"),
            mode_btn(MarkdownViewMode::Split, "分屏"),
            mode_btn(MarkdownViewMode::Preview, "预览"),
        ]
        .spacing(2),
    )
    .padding(2)
    .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into()));

    let title_str = format!("{}{}", md.doc_title, if md.dirty { " ●" } else { "" });
    let header = row![
        button(
            text("← 返回创作台")
                .size(12.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        )
        .padding([6, 10])
        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 8.0.into()))
        .on_press(Message::SelectDock(ActiveDock::Office)),
        button(ui_icon(UiIcon::SidebarToggle, 14.0, if md.sidebar_open { brand } else { ink3 }))
            .padding([6, 8])
            .style(flat_button(
                if md.sidebar_open { p.brand_soft } else { p.bg_tint_solid },
                p.bg_tint_hover,
                ink1,
                8.0.into(),
            ))
            .on_press(Message::Markdown(ToggleSidebar)),
        material_studio_icon("markdown", 20.0),
        text(truncate_display_units(&title_str, 34))
            .size(15.5)
            .font(bold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        container(
            text(format!("{lines} 行 · {chars} 字"))
                .size(10.5)
                .font(mono_font())
                .color(ink3),
        )
        .padding([2, 8])
        .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into())),
        space::horizontal(),
        mode_seg,
        button(
            text("定位目录")
                .size(11.5)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        )
        .padding([6, 10])
        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 8.0.into()))
        .on_press_maybe(md.file_path.is_some().then_some(Message::Markdown(RevealFile))),
        crate::views::ui::view_studio_download_button(
            md.file_path.as_deref(),
            app.active_workspace(),
            app.active_task_id.clone(),
            p,
        ),
        button(
            text(if md.saving { "保存中…" } else { "保存" })
                .size(12.0)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(p.brand_ink),
        )
        .padding([6, 14])
        .style(flat_button(brand, brand_deep, p.brand_ink, 8.0.into()))
        .on_press_maybe((!md.saving).then_some(Message::Markdown(Save))),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    // Formatting ribbon
    let mut ribbon = row![].spacing(4).align_y(Alignment::Center);
    for (key, label) in [
        ("h1", "H1"),
        ("h2", "H2"),
        ("h3", "H3"),
        ("bold", "粗体"),
        ("italic", "斜体"),
        ("code", "代码"),
        ("fence", "代码块"),
        ("quote", "引用"),
        ("task", "任务项"),
        ("table", "表格"),
    ] {
        ribbon = ribbon.push(
            button(
                text(label)
                    .size(11.0)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([4, 9])
            .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 7.0.into()))
            .on_press(Message::Markdown(InsertSnippet(key))),
        );
    }
    let ribbon_bar = container(ribbon)
        .padding([5, 8])
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into()));

    let editor_widget = container(
        text_editor(&md.editor)
            .font(mono_font())
            .size(13.0)
            .padding(14)
            .height(Length::Fill)
            .placeholder("开始编写 Markdown…")
            .highlight_with::<iced_highlighter::Highlighter>(
                crate::preview_syntax::settings("document.md", dark),
                crate::preview_syntax::editor_format,
            )
            .key_binding(markdown_editor_binding)
            .on_action(|a| Message::Markdown(EditorAction(a))),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| {
        flat_surface(p.bg_paper, 12.0.into()).border(Border {
            color: rgba(p.ink_4).scale_alpha(0.24),
            width: 1.0,
            radius: 12.0.into(),
        })
    });

    let ws = app.active_workspace();
    let preview_width = match md.view_mode {
        MarkdownViewMode::Preview => 820.0,
        _ => 520.0,
    };
    let preview_content = render_markdown(
        &md.raw_text,
        preview_width,
        p,
        cache,
        MarkdownMedia {
            workspace: &ws,
            document: md.file_path.as_deref(),
            visual_cache: None,
            task_id: None,
        },
        |code| Message::CopyToClipboard(code, "已复制代码".into()),
        Message::OpenLink,
    );
    let preview_widget = container(
        paper_scroll(
            container(preview_content)
                .padding([18, 24])
                .max_width(860.0)
                .width(Length::Fill),
            p,
        )
        .height(Length::Fill)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| {
        flat_surface(p.bg_paper, 12.0.into()).border(Border {
            color: rgba(p.ink_4).scale_alpha(0.24),
            width: 1.0,
            radius: 12.0.into(),
        })
    });

    let workspace_area: Element<'_, Message> = match md.view_mode {
        MarkdownViewMode::Edit => editor_widget.into(),
        MarkdownViewMode::Preview => container(preview_widget)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .into(),
        MarkdownViewMode::Split => row![editor_widget, preview_widget]
            .spacing(12)
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
    };

    let mut center = column![header, ribbon_bar]
        .spacing(10)
        .padding([12, 16])
        .width(Length::Fill)
        .height(Length::Fill);

    if let Some(err) = &md.error {
        center = center.push(
            container(
                text(err)
                    .size(12.0)
                    .color(rgba(p.coral))
                    .shaping(text::Shaping::Advanced),
            )
            .padding([6, 10])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.coral_soft, 8.0.into())),
        );
    } else if let Some(notice) = &md.notice {
        center = center.push(
            container(
                text(notice)
                    .size(12.0)
                    .color(brand_deep)
                    .shaping(text::Shaping::Advanced),
            )
            .padding([6, 10])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.brand_soft, 8.0.into())),
        );
    }
    center = center.push(workspace_area);

    let mut shell = row![].height(Length::Fill).width(Length::Fill);
    if md.sidebar_open {
        shell = shell.push(view_sidebar(app, p));
    }
    shell = shell.push(center);
    let _ = ghost_button;
    shell.into()
}

fn markdown_editor_binding(key: text_editor::KeyPress) -> Option<text_editor::Binding<Message>> {
    use iced::keyboard::Key;
    use text_editor::Binding;
    if matches!(key.status, text_editor::Status::Focused { .. }) {
        if let Key::Character(c) = key.key.as_ref() {
            if c.eq_ignore_ascii_case("s") && key.modifiers.command() {
                return Some(Binding::Custom(Message::Markdown(MarkdownMessage::Save)));
            }
        }
    }
    Binding::from_key_press(key)
}
