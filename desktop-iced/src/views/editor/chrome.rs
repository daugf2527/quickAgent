//! Zed / VSCode-style editor chrome: Breadcrumbs, In-File Find & Replace (`Ctrl+F`/`Ctrl+H`),
//! Go to Line (`Ctrl+G`), Bottom Status Bar, and Quick Open File Finder Overlay (`Ctrl+P`).

use super::language_label;
use crate::icons::{UiIcon, material_file_icon, ui_icon};
use crate::kernel::workspace_basename;
use crate::state::{AppRuntime, EditorMessage, Message, OpenPreviewTab};
use crate::theme::{Palette, borderless_input, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::{mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, mouse_area, row, space, text, text_input};
use iced::{Alignment, Border, Color, Element, Length, Shadow, Vector};

/// Clickable Zed/VSCode Breadcrumbs bar (`desktop-iced › src › views › inspector.rs`).
pub fn view_breadcrumbs<'a>(path: &'a str, p: Palette) -> Element<'a, Message> {
    let (ink1, ink2, ink3) = (rgba(p.ink_1), rgba(p.ink_2), rgba(p.ink_3));
    let segs: Vec<&str> = path.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    let mut crumbs = row![].spacing(2).align_y(Alignment::Center);
    let mut accum = String::new();
    for (i, seg) in segs.iter().enumerate() {
        if i > 0 {
            crumbs = crumbs.push(text("›").size(11.0).color(ink3));
        }
        if !accum.is_empty() {
            accum.push('/');
        }
        accum.push_str(seg);
        let is_last = i + 1 == segs.len();
        if is_last {
            crumbs = crumbs.push(
                row![
                    material_file_icon(path, 13.5),
                    text(*seg)
                        .size(11.0)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            );
        } else {
            let dir_target = accum.clone();
            crumbs = crumbs.push(
                button(
                    text(*seg)
                        .size(11.0)
                        .font(ui_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .padding([1, 4])
                .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 4.0.into()))
                .on_press(Message::Editor(EditorMessage::RevealPathInTree(dir_target))),
            );
        }
    }

    container(crumbs)
        .padding([3, 8])
        .width(Length::Fill)
        .clip(true)
        .style(move |_| {
            flat_surface(p.bg_tint_solid, 6.0.into()).border(Border {
                color: rgba(p.ink_4).scale_alpha(0.14),
                width: 1.0,
                radius: 6.0.into(),
            })
        })
        .into()
}

/// Compact in-file Find & Replace bar (`Ctrl+F` / `Ctrl+H`).
pub fn view_find_replace_bar<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ed = &app.editor;
    let (ink1, ink2, ink3) = (rgba(p.ink_1), rgba(p.ink_2), rgba(p.ink_3));
    let (brand, brand_deep) = (rgba(p.brand), rgba(p.brand_deep));

    let counter = if ed.find_query.is_empty() {
        "输入查找".to_string()
    } else if ed.find_matches.is_empty() {
        "0 / 0".to_string()
    } else {
        format!("{} / {}", ed.find_current + 1, ed.find_matches.len())
    };

    let find_row = row![
        button(
            text(if ed.replace_open { "▾" } else { "▸" })
                .size(11.0)
                .color(ink3),
        )
        .padding([3, 5])
        .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 5.0.into()))
        .on_press(Message::Editor(EditorMessage::OpenFind {
            with_replace: !ed.replace_open,
        })),
        text_input("文件内查找…", &ed.find_query)
            .size(11.5)
            .padding([4, 7])
            .font(mono_font())
            .style(borderless_input(p))
            .on_input(|v| Message::Editor(EditorMessage::FindQueryChanged(v)))
            .on_submit(Message::Editor(EditorMessage::FindStep(1))),
        text(counter)
            .size(10.5)
            .font(mono_font())
            .color(if ed.find_matches.is_empty() && !ed.find_query.is_empty() {
                rgba(p.coral)
            } else {
                ink3
            })
            .wrapping(text::Wrapping::None),
        button(
            text("Aa")
                .size(10.5)
                .font(if ed.find_case_sensitive { semibold_font() } else { mono_font() })
                .color(if ed.find_case_sensitive { brand_deep } else { ink3 }),
        )
        .padding([3, 6])
        .style(flat_button(
            if ed.find_case_sensitive { p.brand_soft } else { p.bg_tint_solid },
            p.bg_tint_hover,
            ink1,
            5.0.into(),
        ))
        .on_press(Message::Editor(EditorMessage::ToggleFindCase)),
        button(ui_icon(UiIcon::ArrowUp, 11.5, ink2))
            .padding([4, 6])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 5.0.into()))
            .on_press(Message::Editor(EditorMessage::FindStep(-1))),
        button(ui_icon(UiIcon::ArrowDown, 11.5, ink2))
            .padding([4, 6])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 5.0.into()))
            .on_press(Message::Editor(EditorMessage::FindStep(1))),
        button(ui_icon(UiIcon::Close, 11.5, ink3))
            .padding(4)
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 5.0.into()))
            .on_press(Message::Editor(EditorMessage::CloseFind)),
    ]
    .spacing(4)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let mut stack = column![find_row].spacing(5).width(Length::Fill);
    if ed.replace_open {
        let replace_row = row![
            space().width(Length::Fixed(18.0)),
            text_input("替换为…", &ed.replace_query)
                .size(11.5)
                .padding([4, 7])
                .font(mono_font())
                .style(borderless_input(p))
                .on_input(|v| Message::Editor(EditorMessage::ReplaceQueryChanged(v)))
                .on_submit(Message::Editor(EditorMessage::ReplaceCurrent)),
            button(
                text("替换")
                    .size(10.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([4, 8])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 5.0.into()))
            .on_press(Message::Editor(EditorMessage::ReplaceCurrent)),
            button(
                text("全部替换")
                    .size(10.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            )
            .padding([4, 8])
            .style(flat_button(brand, brand_deep, p.brand_ink, 5.0.into()))
            .on_press(Message::Editor(EditorMessage::ReplaceAll)),
        ]
        .spacing(4)
        .align_y(Alignment::Center)
        .width(Length::Fill);
        stack = stack.push(replace_row);
    }

    container(stack)
        .padding([6, 8])
        .width(Length::Fill)
        .style(move |_| {
            flat_surface(p.bg_paper, 8.0.into()).border(Border {
                color: rgba(p.ink_4).scale_alpha(0.26),
                width: 1.0,
                radius: 8.0.into(),
            })
        })
        .into()
}

/// Compact Go-to-Line bar (`Ctrl+G`).
pub fn view_goto_line_bar<'a>(app: &'a AppRuntime, total_lines: usize, p: Palette) -> Element<'a, Message> {
    let (ink1, ink3, brand, brand_deep) =
        (rgba(p.ink_1), rgba(p.ink_3), rgba(p.brand), rgba(p.brand_deep));
    container(
        row![
            text(format!("跳转到行号 (1..{total_lines})"))
                .size(11.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            text_input("输入行号后按 Enter…", &app.editor.goto_line_draft)
                .size(11.5)
                .padding([4, 8])
                .font(mono_font())
                .width(Length::Fixed(140.0))
                .style(borderless_input(p))
                .on_input(|v| Message::Editor(EditorMessage::GotoLineDraftChanged(v)))
                .on_submit(Message::Editor(EditorMessage::GotoLineConfirm)),
            button(
                text("跳转")
                    .size(10.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            )
            .padding([4, 9])
            .style(flat_button(brand, brand_deep, p.brand_ink, 6.0.into()))
            .on_press(Message::Editor(EditorMessage::GotoLineConfirm)),
            space::horizontal(),
            button(ui_icon(UiIcon::Close, 11.5, ink3))
                .padding(4)
                .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 5.0.into()))
                .on_press(Message::Editor(EditorMessage::CloseGotoLine)),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding([5, 8])
    .width(Length::Fill)
    .style(move |_| {
        flat_surface(p.bg_paper, 8.0.into()).border(Border {
            color: brand.scale_alpha(0.35),
            width: 1.0,
            radius: 8.0.into(),
        })
    })
    .into()
}

/// Zed / VSCode-style bottom editor status bar with cursor line/col, language, wrap, font zoom & AI bridge.
pub fn view_status_bar<'a>(
    app: &'a AppRuntime,
    tab: &'a OpenPreviewTab,
    p: Palette,
) -> Element<'a, Message> {
    let (ink1, ink2, ink3) = (rgba(p.ink_1), rgba(p.ink_2), rgba(p.ink_3));
    let (brand, brand_deep) = (rgba(p.brand), rgba(p.brand_deep));
    let pos = tab.editor.cursor().position;
    let total_lines = tab.editor.line_count().max(1);
    let lang = language_label(&tab.path);
    let eol = tab
        .doc
        .as_ref()
        .map(|d| if d.line_ending == "\r\n" { "CRLF" } else { "LF" })
        .unwrap_or("LF");

    let pill = |label: String, active: bool, msg: Message| {
        button(
            text(label)
                .size(10.0)
                .font(mono_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { brand_deep } else { ink2 }),
        )
        .padding([2, 6])
        .style(flat_button(
            if active { p.brand_soft } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink1,
            5.0.into(),
        ))
        .on_press(msg)
    };

    container(
        row![
            pill(
                format!("行 {}, 列 {}", pos.line + 1, pos.column + 1),
                false,
                Message::Editor(EditorMessage::OpenGotoLine),
            ),
            text(format!("共 {total_lines} 行"))
                .size(10.0)
                .font(mono_font())
                .color(ink3)
                .wrapping(text::Wrapping::None),
            text("·").size(10.0).color(ink3),
            text(lang)
                .size(10.0)
                .font(semibold_font())
                .color(ink2)
                .wrapping(text::Wrapping::None),
            text(format!("UTF-8 · {eol}"))
                .size(10.0)
                .font(mono_font())
                .color(ink3)
                .wrapping(text::Wrapping::None),
            space::horizontal(),
            pill(
                if app.editor.word_wrap { "折行: 开".into() } else { "折行: 关".into() },
                app.editor.word_wrap,
                Message::Editor(EditorMessage::ToggleWordWrap),
            ),
            pill("A-".into(), false, Message::Editor(EditorMessage::StepFontSize(-1))),
            pill("A+".into(), false, Message::Editor(EditorMessage::StepFontSize(1))),
            button(
                row![
                    ui_icon(UiIcon::Bolt, 11.0, brand_deep),
                    text("引用给 AI")
                        .size(10.0)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                ]
                .spacing(3)
                .align_y(Alignment::Center),
            )
            .padding([2, 7])
            .style(move |_, status| {
                let mut st = flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 5.0.into())(
                    &iced::Theme::Light,
                    status,
                );
                st.border = Border {
                    color: brand.scale_alpha(0.28),
                    width: 1.0,
                    radius: 5.0.into(),
                };
                st
            })
            .on_press(Message::Editor(EditorMessage::AskAiAboutActiveFile)),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding([3, 8])
    .width(Length::Fill)
    .style(move |_| {
        flat_surface(p.bg_tint_solid, 6.0.into()).border(Border {
            color: rgba(p.ink_4).scale_alpha(0.16),
            width: 1.0,
            radius: 6.0.into(),
        })
    })
    .into()
}

/// Zed-style centered Quick Open File Finder modal (`Ctrl+P`).
pub fn view_quick_open_overlay<'a>(app: &'a AppRuntime, p: Palette) -> Option<Element<'a, Message>> {
    let ed = &app.editor;
    if !ed.quick_open_visible {
        return None;
    }
    let (ink1, ink2, ink3) = (rgba(p.ink_1), rgba(p.ink_2), rgba(p.ink_3));
    let brand_deep = rgba(p.brand_deep);

    let mut list = column![].spacing(2).width(Length::Fill);
    if ed.quick_open_results.is_empty() {
        list = list.push(
            container(
                text("未找到匹配的工作区文件")
                    .size(12.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([16, 12]),
        );
    } else {
        for (idx, path) in ed.quick_open_results.iter().enumerate() {
            let selected = idx == ed.quick_open_selected;
            let base = workspace_basename(path);
            let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
            list = list.push(
                button(
                    row![
                        material_file_icon(path, 16.0),
                        text(base)
                            .size(12.0)
                            .font(if selected { semibold_font() } else { ui_font() })
                            .wrapping(text::Wrapping::None)
                            .color(if selected { brand_deep } else { ink1 }),
                        text(dir)
                            .size(10.5)
                            .font(mono_font())
                            .wrapping(text::Wrapping::None)
                            .color(ink3),
                        space::horizontal(),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
                )
                .width(Length::Fill)
                .padding([6, 10])
                .style(flat_button(
                    if selected { p.brand_soft } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink1,
                    7.0.into(),
                ))
                .on_press(Message::Editor(EditorMessage::QuickOpenConfirm(Some(
                    path.clone(),
                )))),
            );
        }
    }

    let card = container(
        column![
            row![
                ui_icon(UiIcon::Search, 14.0, brand_deep),
                text_input("快速打开工作区文件（支持模糊路径匹配）…", &ed.quick_open_query)
                    .size(13.0)
                    .padding([6, 8])
                    .style(borderless_input(p))
                    .on_input(|v| Message::Editor(EditorMessage::QuickOpenQueryChanged(v)))
                    .on_submit(Message::Editor(EditorMessage::QuickOpenConfirm(None))),
                button(ui_icon(UiIcon::Close, 12.5, ink3))
                    .padding(5)
                    .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
                    .on_press(Message::Editor(EditorMessage::CloseQuickOpen)),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            container(paper_scroll(list, p).width(Length::Fill).height(Length::Fixed(320.0)))
                .width(Length::Fill),
            row![
                text("Ctrl+P 快速打开 · Enter 打开首项 · Esc 关闭")
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
                space::horizontal(),
                text(format!("{} 个候选", ed.quick_open_results.len()))
                    .size(10.5)
                    .font(mono_font())
                    .color(ink3),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(10),
    )
    .padding(14)
    .width(Length::Fixed(560.0))
    .style(move |_| {
        flat_surface(p.bg_paper, 14.0.into())
            .border(Border {
                color: rgba(p.ink_4).scale_alpha(0.28),
                width: 1.0,
                radius: 14.0.into(),
            })
            .shadow(Shadow {
                color: Color::BLACK.scale_alpha(0.20),
                offset: Vector::new(0.0, 14.0),
                blur_radius: 36.0,
            })
    });

    let backdrop = mouse_area(
        container(
            container(card)
                .padding(iced::Padding {
                    top: 64.0,
                    right: 0.0,
                    bottom: 0.0,
                    left: 0.0,
                })
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(|_| flat_surface(Color::BLACK.scale_alpha(0.24), 0.0.into())),
    )
    .on_press(Message::Editor(EditorMessage::CloseQuickOpen));

    Some(backdrop.into())
}
