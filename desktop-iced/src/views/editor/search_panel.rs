//! VS Code-style Global Workspace Search & Replace sidebar panel (`Ctrl+Shift+F` / `Ctrl+Shift+H`).

use crate::icons::material_file_icon;
use crate::state::{AppRuntime, EditorMessage, Message};
use crate::theme::{Palette, borderless_input, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::{mono_font, semibold_font};
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Color, Element, Length};

pub fn view_global_search_tab<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let (ink1, ink2, ink3) = (rgba(p.ink_1), rgba(p.ink_2), rgba(p.ink_3));
    let (brand, brand_deep) = (rgba(p.brand), rgba(p.brand_deep));
    let ed = &app.editor;

    let opt_toggle = |label: &'static str, active: bool, msg: Message| {
        button(
            text(label)
                .size(10.5)
                .font(if active { semibold_font() } else { mono_font() })
                .color(if active { brand_deep } else { ink3 }),
        )
        .padding([3, 5])
        .style(flat_button(
            if active { p.brand_soft } else { p.bg_tint_solid },
            p.bg_tint_hover,
            ink1,
            5.0.into(),
        ))
        .on_press(msg)
    };

    let search_bar = row![
        button(
            text(if ed.global_replace_open { "▾" } else { "▸" })
                .size(11.0)
                .color(ink3),
        )
        .padding([4, 4])
        .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 4.0.into()))
        .on_press(Message::Editor(EditorMessage::ToggleGlobalReplaceOpen)),
        text_input("全局搜索代码内容（Enter 执行）…", &ed.global_query)
            .size(11.5)
            .padding([5, 7])
            .font(mono_font())
            .style(borderless_input(p))
            .on_input(|v| Message::Editor(EditorMessage::GlobalQueryChanged(v)))
            .on_submit(Message::Editor(EditorMessage::RunGlobalSearch)),
        button(
            text("搜索")
                .size(10.8)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(p.brand_ink),
        )
        .padding([4, 8])
        .style(flat_button(brand, brand_deep, p.brand_ink, 6.0.into()))
        .on_press(Message::Editor(EditorMessage::RunGlobalSearch)),
    ]
    .spacing(4)
    .align_y(Alignment::Center);

    let options_row = row![
        opt_toggle(
            "Aa",
            ed.global_case_sensitive,
            Message::Editor(EditorMessage::ToggleGlobalCase),
        ),
        opt_toggle(
            "Ab",
            ed.global_whole_word,
            Message::Editor(EditorMessage::ToggleGlobalWholeWord),
        ),
        opt_toggle(
            ".*",
            ed.global_regex,
            Message::Editor(EditorMessage::ToggleGlobalRegex),
        ),
        space::horizontal(),
        text("区分大小写 / 全词 / 正则")
            .size(9.5)
            .shaping(text::Shaping::Advanced)
            .color(ink3),
    ]
    .spacing(4)
    .align_y(Alignment::Center);

    let filters_row = row![
        text_input("包含 (*.rs, src/*)", &ed.global_include)
            .size(10.5)
            .padding([3, 6])
            .font(mono_font())
            .style(borderless_input(p))
            .on_input(|v| Message::Editor(EditorMessage::GlobalIncludeChanged(v)))
            .on_submit(Message::Editor(EditorMessage::RunGlobalSearch)),
        text_input("排除 (*.lock, dist/*)", &ed.global_exclude)
            .size(10.5)
            .padding([3, 6])
            .font(mono_font())
            .style(borderless_input(p))
            .on_input(|v| Message::Editor(EditorMessage::GlobalExcludeChanged(v)))
            .on_submit(Message::Editor(EditorMessage::RunGlobalSearch)),
    ]
    .spacing(4)
    .align_y(Alignment::Center);

    let total_hits: usize = ed.global_results.iter().map(|g| g.hits.len()).sum();
    let status_line = if let Some(err) = &ed.global_error {
        err.clone()
    } else if ed.global_searching {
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
        let mut grp_hdr = row![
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
        .align_y(Alignment::Center);

        if ed.global_replace_open {
            grp_hdr = grp_hdr.push(
                button(
                    text("替换")
                        .size(9.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .padding([1, 5])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, ink1, 4.0.into()))
                .on_press(Message::Editor(EditorMessage::GlobalReplaceInFile(
                    group.path.clone(),
                ))),
            );
        }

        let mut grp_col = column![grp_hdr].spacing(2);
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

    let mut col = column![search_bar].spacing(5).width(Length::Fill).height(Length::Fill);
    if ed.global_replace_open {
        col = col.push(
            row![
                text_input("替换为…", &ed.global_replace_query)
                    .size(11.5)
                    .padding([4, 7])
                    .font(mono_font())
                    .style(borderless_input(p))
                    .on_input(|v| Message::Editor(EditorMessage::GlobalReplaceQueryChanged(v)))
                    .on_submit(Message::Editor(EditorMessage::GlobalReplaceAll)),
                button(
                    text("全部替换")
                        .size(10.2)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .padding([4, 7])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, ink1, 6.0.into()))
                .on_press(Message::Editor(EditorMessage::GlobalReplaceAll)),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        );
    }
    col = col
        .push(options_row)
        .push(filters_row)
        .push(
            text(status_line)
                .size(10.2)
                .shaping(text::Shaping::Advanced)
                .color(if ed.global_error.is_some() {
                    rgba(p.coral)
                } else {
                    ink3
                }),
        )
        .push(paper_scroll(list, p).width(Length::Fill).height(Length::Fill));

    col.into()
}
