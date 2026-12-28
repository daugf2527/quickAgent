//! Pure Paper embedded in-window Word Studio (`.docx`).

mod floating_menu;
mod paper_view;
mod review_panel;
mod ribbon;

use crate::icons::{UiIcon, material_studio_icon, ui_icon};
use crate::state::{
    ActiveDock, AppRuntime, Message, WordBlockKind, WordMarginPreset, WordMessage, WordPagePreset,
    WordSidebarTab, WordTableBorderStyle, WordTemplate, WordViewMode,
};
use crate::theme::{Palette, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::ui::{paper_input_style, paper_pick_list, truncate_display_units};
use crate::views::{bold_font, mono_font, semibold_font};
use iced::widget::{
    button, column, container, image, row, space, stack, text, text_editor, text_input,
};
use iced::{Alignment, Border, Color, Element, Length};
use rust_docx::ast::Block;
use rust_docx::ops;

fn parse_hex_color(hex: &str) -> Option<Color> {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&clean[0..2], 16).ok()?;
    let g = u8::from_str_radix(&clean[2..4], 16).ok()?;
    let b = u8::from_str_radix(&clean[4..6], 16).ok()?;
    Some(Color::from_rgb8(r, g, b))
}

pub(super) fn chip_btn<'a>(
    label: impl Into<String>,
    active: bool,
    p: Palette,
    msg: Message,
) -> Element<'a, Message> {
    let bg = if active { p.brand_soft } else { p.bg_paper };
    let fg = if active { rgba(p.brand_deep) } else { rgba(p.ink_2) };
    button(
        text(label.into())
            .size(11.0)
            .font(if active { semibold_font() } else { crate::views::ui_font() })
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([4, 8])
    .style(flat_button(bg, p.bg_tint_hover, rgba(p.ink_1), 7.0.into()))
    .on_press(msg)
    .into()
}

fn word_editor_binding(key: text_editor::KeyPress) -> Option<text_editor::Binding<Message>> {
    use iced::keyboard::Key;
    use text_editor::Binding;
    if matches!(key.status, text_editor::Status::Focused { .. }) {
        if let Key::Character(c) = key.key.as_ref() {
            if c.eq_ignore_ascii_case("s") && key.modifiers.command() {
                return Some(Binding::Custom(Message::Word(WordMessage::Save)));
            }
            if c.eq_ignore_ascii_case("z") && key.modifiers.command() && !key.modifiers.shift() {
                return Some(Binding::Custom(Message::Word(WordMessage::Undo)));
            }
            if (c.eq_ignore_ascii_case("y") && key.modifiers.command())
                || (c.eq_ignore_ascii_case("z") && key.modifiers.command() && key.modifiers.shift())
            {
                return Some(Binding::Custom(Message::Word(WordMessage::Redo)));
            }
        }
    }
    Binding::from_key_press(key)
}

fn view_sidebar<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use WordMessage::*;
    let wd = &app.word_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let tab_btn = |tab: WordSidebarTab, label: &'static str| {
        let active = wd.sidebar_tab == tab;
        button(
            text(label)
                .size(11.5)
                .font(if active { semibold_font() } else { crate::views::ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { ink1 } else { ink3 }),
        )
        .width(Length::Fill)
        .padding([6, 10])
        .style(flat_button(
            if active { p.bg_paper } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink1,
            8.0.into(),
        ))
        .on_press(Message::Word(SetSidebarTab(tab)))
    };

    let tabs = container(
        row![
            tab_btn(WordSidebarTab::Files, "文档"),
            tab_btn(WordSidebarTab::Outline, "大纲"),
        ]
        .spacing(4),
    )
    .padding(3)
    .width(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into()));

    let mut col = column![tabs].spacing(10).padding(12).width(Length::Fill);

    match wd.sidebar_tab {
        WordSidebarTab::Files => {
            col = col.push(
                row![
                    text(format!("{} 篇文档", wd.files.len()))
                        .size(11.0)
                        .color(ink3)
                        .shaping(text::Shaping::Advanced),
                    space::horizontal(),
                    button(
                        text("+ 新建")
                            .size(11.0)
                            .font(semibold_font())
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([3, 9])
                    .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 999.0.into()))
                    .on_press(Message::Word(ToggleNewDoc)),
                ]
                .align_y(Alignment::Center)
                .width(Length::Fill),
            );

            if wd.creating_new {
                let mut tpl_row = row![].spacing(4).width(Length::Fill);
                for tpl in WordTemplate::ALL {
                    let selected = wd.new_doc_template == tpl;
                    tpl_row = tpl_row.push(
                        button(
                            text(match tpl {
                                WordTemplate::Blank => "空白",
                                WordTemplate::TechSpec => "技术方案",
                                WordTemplate::MeetingNotes => "会议纪要",
                            })
                            .size(10.5)
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(if selected { brand_deep } else { ink2 }),
                        )
                        .padding([3, 7])
                        .style(flat_button(
                            if selected { p.brand_soft } else { p.bg_tint_solid },
                            p.bg_tint_hover,
                            ink1,
                            6.0.into(),
                        ))
                        .on_press(Message::Word(SetNewDocTemplate(tpl))),
                    );
                }
                col = col.push(
                    container(
                        column![
                            text_input("例如 docs/方案.docx", &wd.new_doc_name)
                                .size(11.5)
                                .padding([6, 8])
                                .style(paper_input_style(p))
                                .on_input(|s| Message::Word(NewDocNameChanged(s)))
                                .on_submit(Message::Word(CreateNewDoc)),
                            tpl_row,
                            row![
                                space::horizontal(),
                                button(
                                    text("取消")
                                        .size(11.0)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink3),
                                )
                                .padding([4, 8])
                                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 7.0.into()))
                                .on_press(Message::Word(ToggleNewDoc)),
                                button(
                                    text("创建 .docx")
                                        .size(11.0)
                                        .font(semibold_font())
                                        .shaping(text::Shaping::Advanced)
                                        .color(p.brand_ink),
                                )
                                .padding([4, 10])
                                .style(flat_button(
                                    rgba(p.brand),
                                    brand_deep,
                                    p.brand_ink,
                                    7.0.into(),
                                ))
                                .on_press(Message::Word(CreateNewDoc)),
                            ]
                            .spacing(6),
                        ]
                        .spacing(8),
                    )
                    .padding(10)
                    .width(Length::Fill)
                    .style(move |_| {
                        flat_surface(p.bg_paper, 10.0.into()).border(Border {
                            color: rgba(p.ink_4).scale_alpha(0.32),
                            width: 1.0,
                            radius: 10.0.into(),
                        })
                    }),
                );
            }

            col = col.push(
                text_input("搜索 .docx 文档…", &wd.search)
                    .size(11.5)
                    .padding([6, 9])
                    .style(paper_input_style(p))
                    .on_input(|s| Message::Word(SearchChanged(s))),
            );

            let q = wd.search.trim().to_ascii_lowercase();
            let mut list = column![].spacing(4).width(Length::Fill);
            let mut shown = 0usize;
            for f in &wd.files {
                if !q.is_empty()
                    && !f.name.to_ascii_lowercase().contains(&q)
                    && !f.rel_path.to_ascii_lowercase().contains(&q)
                {
                    continue;
                }
                shown += 1;
                let active = wd.file_path.as_deref() == Some(f.abs_path.as_str());
                let folder = f
                    .rel_path
                    .rsplit_once('/')
                    .map(|(d, _)| d)
                    .unwrap_or("");
                let mut item_col = column![
                    text(truncate_display_units(&f.name, 26))
                        .size(12.0)
                        .font(if active { semibold_font() } else { crate::views::ui_font() })
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(if active { brand_deep } else { ink1 }),
                ]
                .spacing(2);
                if !folder.is_empty() {
                    item_col = item_col.push(
                        text(truncate_display_units(folder, 28))
                            .size(10.0)
                            .font(mono_font())
                            .wrapping(text::Wrapping::None)
                            .color(ink3),
                    );
                }
                list = list.push(
                    button(
                        row![ui_icon(UiIcon::Doc, 13.0, if active { brand_deep } else { ink3 }), item_col]
                            .spacing(8)
                            .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([7, 9])
                    .style(flat_button(
                        if active { p.brand_soft } else { Color::TRANSPARENT },
                        p.bg_tint_hover,
                        ink1,
                        9.0.into(),
                    ))
                    .on_press(Message::Word(OpenFile(f.abs_path.clone()))),
                );
            }
            if shown == 0 {
                list = list.push(
                    container(
                        text("工作区暂无 .docx 文档，点击上方「+ 新建」或从创作台导入本地文档")
                            .size(11.5)
                            .color(ink3)
                            .shaping(text::Shaping::Advanced),
                    )
                    .padding([16, 8]),
                );
            }
            col = col.push(paper_scroll(list, p).height(Length::Fill));
        }
        WordSidebarTab::Outline => {
            let mut list = column![].spacing(4).width(Length::Fill);
            if wd.outline.is_empty() {
                list = list.push(
                    container(
                        text("文档中暂无标题（使用 H1–H4 自动生成大纲）")
                            .size(11.5)
                            .color(ink3)
                            .shaping(text::Shaping::Advanced),
                    )
                    .padding([16, 8]),
                );
            } else {
                for item in &wd.outline {
                    let indent = (item.level.saturating_sub(1) as f32) * 12.0;
                    let active = wd.selected_block == Some(item.block_index);
                    list = list.push(
                        button(
                            row![
                                space().width(Length::Fixed(indent)),
                                container(
                                    text(format!("H{}", item.level))
                                        .size(9.5)
                                        .font(mono_font())
                                        .color(if active { brand_deep } else { ink3 }),
                                )
                                .padding([1, 5])
                                .style(move |_| {
                                    flat_surface(
                                        if active { p.brand_soft } else { p.bg_tint_solid },
                                        5.0.into(),
                                    )
                                }),
                                text(truncate_display_units(&item.title, 22))
                                    .size(if item.level == 1 { 12.5 } else { 11.5 })
                                    .font(if item.level == 1 || active {
                                        semibold_font()
                                    } else {
                                        crate::views::ui_font()
                                    })
                                    .wrapping(text::Wrapping::None)
                                    .shaping(text::Shaping::Advanced)
                                    .color(if active { brand_deep } else { ink2 }),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center),
                        )
                        .width(Length::Fill)
                        .padding([6, 8])
                        .style(flat_button(
                            if active { p.brand_soft } else { Color::TRANSPARENT },
                            p.bg_tint_hover,
                            ink1,
                            8.0.into(),
                        ))
                        .on_press(Message::Word(SelectBlock(item.block_index))),
                    );
                }
            }
            col = col.push(paper_scroll(list, p).height(Length::Fill));
        }
    }

    container(col)
        .width(Length::Fixed(248.0))
        .height(Length::Fill)
        .style(move |_| {
            flat_surface(p.bg_tint_panel, 0.0.into()).border(Border {
                color: rgba(p.ink_4).scale_alpha(0.20),
                width: 1.0,
                radius: 0.0.into(),
            })
        })
        .into()
}

fn render_object<'a>(app: &'a AppRuntime, idx: usize, block: &'a Block, p: Palette) -> Option<Element<'a, Message>> {
    use WordMessage::*;
    let wd = &app.word_studio;
    let ink = rgba(p.ink_1);
    match block {
        Block::Table { rows, .. } => {
            let border_style = wd.table_border_style(idx);
            let mut table = column![].width(Length::Fill);
            let row_count = rows.len();
            if border_style == WordTableBorderStyle::ThreeLine {
                table = table.push(
                    container(space().width(Length::Fill).height(Length::Fixed(1.8)))
                        .style(move |_| flat_surface(ink.scale_alpha(0.82), 0.0.into())),
                );
            }
            for (ri, data) in rows.iter().enumerate() {
                let mut line = row![].width(Length::Fill);
                let mut grid = row![].width(Length::Fill).height(Length::Fill);
                for (ci, cell) in data.cells.iter().enumerate() {
                    let selected = wd.selected_block == Some(idx) && wd.selected_cell == Some((ri, ci));
                    let value = cell.blocks.iter().filter_map(|b| b.runs().map(ops::text)).collect::<Vec<_>>().join("\n");
                    let cell_body: Element<'a, Message> = if selected {
                        text_editor(&wd.cell_editor)
                            .size(13)
                            .padding([5, 8])
                            .key_binding(word_editor_binding)
                            .style(move |_, _| text_editor::Style {
                                background: Color::TRANSPARENT.into(), border: Border::default(),
                                placeholder: rgba(p.ink_3), value: ink,
                                selection: rgba(p.brand).scale_alpha(0.3),
                            })
                            .on_action(|action| Message::Word(CellEditorAction(action)))
                            .into()
                    } else {
                        button(text(if value.is_empty() { " ".into() } else { value })
                            .size(13).font(if ri == 0 { semibold_font() } else { crate::views::ui_font() })
                            .shaping(text::Shaping::Advanced).color(ink))
                            .width(Length::Fill).padding([5, 8])
                            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink, 0.0.into()))
                            .on_press(Message::Word(SelectTableCell(idx, ri, ci))).into()
                    };
                    let span = cell.col_span.unwrap_or(1).max(1) as u16;
                    let cell_bg = if selected {
                        p.brand_soft
                    } else if border_style == WordTableBorderStyle::ThreeLine {
                        Color::TRANSPARENT
                    } else if let Some(sh) = cell.shading.as_deref().and_then(parse_hex_color) {
                        sh
                    } else {
                        Color::TRANSPARENT
                    };
                    let valign = match cell.valign {
                        rust_docx::ast::VAlign::Top => Alignment::Start,
                        rust_docx::ast::VAlign::Center => Alignment::Center,
                        rust_docx::ast::VAlign::Bottom => Alignment::End,
                    };
                    line = line.push(
                        container(cell_body)
                            .width(Length::FillPortion(span))
                            .align_y(valign)
                            .style(move |_| flat_surface(cell_bg, 0.0.into())),
                    );
                    let grid_w = match border_style {
                        WordTableBorderStyle::FullGrid => 0.65,
                        WordTableBorderStyle::ThreeLine | WordTableBorderStyle::Borderless => 0.0,
                    };
                    grid = grid.push(container(space())
                        .width(Length::FillPortion(span)).height(Length::Fill)
                        .style(move |_| container::Style::default().border(Border {
                            color: rgba(p.ink_4).scale_alpha(0.44), width: grid_w, radius: 0.0.into(),
                        })));
                }
                let background = if border_style == WordTableBorderStyle::ThreeLine {
                    Color::TRANSPARENT
                } else if ri == 0 {
                    p.bg_tint_solid
                } else {
                    p.bg_paper
                };
                table = table.push(stack![
                    container(line).width(Length::Fill).style(move |_| flat_surface(background, 0.0.into())),
                    grid,
                ].width(Length::Fill));
                if border_style == WordTableBorderStyle::ThreeLine && ri == 0 {
                    table = table.push(
                        container(space().width(Length::Fill).height(Length::Fixed(1.0)))
                            .style(move |_| flat_surface(ink.scale_alpha(0.65), 0.0.into())),
                    );
                }
                if border_style == WordTableBorderStyle::ThreeLine && ri + 1 == row_count {
                    table = table.push(
                        container(space().width(Length::Fill).height(Length::Fixed(1.8)))
                            .style(move |_| flat_surface(ink.scale_alpha(0.82), 0.0.into())),
                    );
                }
            }
            Some(table.into())
        }
        Block::Image { media_id, width_px, alt, align, .. } => {
            let selected = wd.selected_block == Some(idx);
            let cur_align = align.unwrap_or(rust_docx::ast::Align::Center);
            let h_align = match cur_align {
                rust_docx::ast::Align::Left => Alignment::Start,
                rust_docx::ast::Align::Right => Alignment::End,
                rust_docx::ast::Align::Center | rust_docx::ast::Align::Justify => Alignment::Center,
            };
            let body: Element<'a, Message> = if let Some(handle) = wd.media_handles.get(media_id) {
                image(handle.clone()).width(Length::Fixed((*width_px as f32).clamp(10., 610.))).into()
            } else {
                text(if alt.is_empty() { "图片不可用".into() } else { alt.clone() })
                    .color(rgba(p.ink_3)).shaping(text::Shaping::Advanced).into()
            };
            let img_btn = button(body)
                .padding(4)
                .style(flat_button(
                    if selected { p.brand_soft } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink,
                    6.0.into(),
                ))
                .on_press(Message::Word(SelectBlock(idx)));
            let mut col = column![img_btn].spacing(6).align_x(h_align);
            if selected {
                let w = *width_px;
                col = col.push(
                    container(
                        row![
                            chip_btn("左", cur_align == rust_docx::ast::Align::Left, p, Message::Word(SetImageAlign(idx, rust_docx::ast::Align::Left))),
                            chip_btn("中", cur_align == rust_docx::ast::Align::Center, p, Message::Word(SetImageAlign(idx, rust_docx::ast::Align::Center))),
                            chip_btn("右", cur_align == rust_docx::ast::Align::Right, p, Message::Word(SetImageAlign(idx, rust_docx::ast::Align::Right))),
                            chip_btn("小 240px", (w - 240.0).abs() < 25.0, p, Message::Word(SetImageWidth(idx, 240.0))),
                            chip_btn("中 420px", (w - 420.0).abs() < 25.0, p, Message::Word(SetImageWidth(idx, 420.0))),
                            chip_btn("全宽 580px", w >= 540.0, p, Message::Word(SetImageWidth(idx, 580.0))),
                            button(
                                text("删除图片")
                                    .size(11.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(rgba(p.coral)),
                            )
                            .padding([4, 8])
                            .style(flat_button(p.coral_soft, p.bg_tint_hover, rgba(p.coral), 7.0.into()))
                            .on_press(Message::Word(DeleteImage(idx))),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center),
                    )
                    .padding([4, 8])
                    .style(move |_| {
                        flat_surface(p.bg_paper, 8.0.into()).border(Border {
                            color: rgba(p.ink_4).scale_alpha(0.30),
                            width: 1.0,
                            radius: 8.0.into(),
                        })
                    }),
                );
            }
            Some(container(col).width(Length::Fill).align_x(h_align).into())
        }
        Block::Toc { title, depth, .. } => {
            let selected = wd.selected_block == Some(idx);
            let max_depth = depth.unwrap_or(3);
            let toc_title = title.as_deref().unwrap_or("目录");
            let mut entries = column![
                row![
                    text(toc_title)
                        .size(14.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink),
                    space::horizontal(),
                    text(format!("动态目录块 · 1–{max_depth} 级（导出 PDF 自动生成页码）"))
                        .size(10.0)
                        .shaping(text::Shaping::Advanced)
                        .color(rgba(p.brand_deep)),
                ]
                .align_y(Alignment::Center)
                .width(Length::Fill),
            ]
            .spacing(4)
            .width(Length::Fill);
            let mut count = 0usize;
            for item in &wd.outline {
                if item.level <= max_depth {
                    let indent = (item.level.saturating_sub(1) as f32) * 14.0;
                    entries = entries.push(
                        row![
                            space().width(Length::Fixed(indent)),
                            text(&item.title)
                                .size(11.5)
                                .shaping(text::Shaping::Advanced)
                                .color(rgba(p.ink_2)),
                        ]
                        .width(Length::Fill),
                    );
                    count += 1;
                    if count >= 12 {
                        break;
                    }
                }
            }
            if count == 0 {
                entries = entries.push(
                    text("（添加 H1–H3 标题后此处自动汇总目录）")
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(rgba(p.ink_3)),
                );
            }
            Some(
                button(entries)
                    .width(Length::Fill)
                    .padding([10, 14])
                    .style(move |_, status| {
                        let mut st = flat_button(
                            if selected { p.brand_soft } else { p.bg_tint_solid },
                            p.bg_tint_hover,
                            ink,
                            8.0.into(),
                        )(&iced::Theme::Light, status);
                        st.border = Border {
                            color: if selected {
                                rgba(p.brand)
                            } else {
                                rgba(p.ink_4).scale_alpha(0.28)
                            },
                            width: if selected { 1.5 } else { 1.0 },
                            radius: 8.0.into(),
                        };
                        st
                    })
                    .on_press(Message::Word(SelectBlock(idx)))
                    .into(),
            )
        }
        _ => None,
    }
}

fn view_inspector<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use WordMessage::*;
    let wd = &app.word_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);

    let words = wd.word_count();
    let blocks = wd.document.blocks.len();
    let tables = wd.table_count();
    let images = wd.image_count();

    let stat_tile = |label: &'static str, value: String| {
        container(
            column![
                text(value)
                    .size(16.0)
                    .font(bold_font())
                    .color(ink1),
                text(label)
                    .size(10.5)
                    .color(ink3)
                    .shaping(text::Shaping::Advanced),
            ]
            .spacing(2),
        )
        .padding([8, 10])
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into()))
    };

    let page_preset = WordPagePreset::from_page(&wd.document.page);
    let margin_preset = WordMarginPreset::from_margins(&wd.document.page.margins_mm);

    let card = |title: &'static str, body: Element<'a, Message>| {
        container(
            column![
                text(title)
                    .size(11.5)
                    .font(semibold_font())
                    .color(ink2)
                    .shaping(text::Shaping::Advanced),
                body,
            ]
            .spacing(8)
            .width(Length::Fill),
        )
        .padding(12)
        .width(Length::Fill)
        .style(move |_| {
            flat_surface(p.bg_paper, 12.0.into()).border(Border {
                color: rgba(p.ink_4).scale_alpha(0.22),
                width: 1.0,
                radius: 12.0.into(),
            })
        })
    };

    let doc_info_card = card(
        "文档信息",
        column![
            text("文档标题")
                .size(10.5)
                .color(ink3)
                .shaping(text::Shaping::Advanced),
            text_input("输入标题…", &wd.document.title)
                .size(12.0)
                .padding([6, 9])
                .style(paper_input_style(p))
                .on_input(|s| Message::Word(TitleChanged(s))),
            row![
                stat_tile("字数", words.to_string()),
                stat_tile("内容块", blocks.to_string()),
            ]
            .spacing(6),
            row![
                stat_tile("表格", tables.to_string()),
                stat_tile("图片", images.to_string()),
            ]
            .spacing(6),
        ]
        .spacing(8)
        .into(),
    );

    let page_card = card(
        "页面设置",
        column![
            text("纸张规格")
                .size(10.5)
                .color(ink3)
                .shaping(text::Shaping::Advanced),
            paper_pick_list(
                &WordPagePreset::ALL[..],
                Some(page_preset),
                |preset| Message::Word(SetPagePreset(preset)),
                p,
            )
            .width(Length::Fill),
            text("页边距")
                .size(10.5)
                .color(ink3)
                .shaping(text::Shaping::Advanced),
            paper_pick_list(
                &WordMarginPreset::ALL[..],
                Some(margin_preset),
                |preset| Message::Word(SetMarginPreset(preset)),
                p,
            )
            .width(Length::Fill),
            text("页眉文字")
                .size(10.5)
                .color(ink3)
                .shaping(text::Shaping::Advanced),
            text_input(
                "例如：公司机密 · 技术白皮书",
                wd.document.page.header_text.as_deref().unwrap_or(""),
            )
            .size(11.5)
            .padding([5, 8])
            .style(paper_input_style(p))
            .on_input(|s| Message::Word(SetHeaderText(s))),
            text("页脚文字")
                .size(10.5)
                .color(ink3)
                .shaping(text::Shaping::Advanced),
            text_input(
                "例如：QuickAgent 文档中心",
                wd.document.page.footer_text.as_deref().unwrap_or(""),
            )
            .size(11.5)
            .padding([5, 8])
            .style(paper_input_style(p))
            .on_input(|s| Message::Word(SetFooterText(s))),
            chip_btn(
                if wd.document.page.show_page_numbers {
                    "✓ 页脚显示页码"
                } else {
                    "页脚显示页码"
                },
                wd.document.page.show_page_numbers,
                p,
                Message::Word(TogglePageNumbers),
            ),
            text("画布缩放")
                .size(10.5)
                .color(ink3)
                .shaping(text::Shaping::Advanced),
            row![
                chip_btn("85%", wd.zoom_pct == 85, p, Message::Word(SetZoom(85))),
                chip_btn("100%", wd.zoom_pct == 100, p, Message::Word(SetZoom(100))),
                chip_btn("115%", wd.zoom_pct == 115, p, Message::Word(SetZoom(115))),
            ]
            .spacing(6),
            text(format!(
                "当前尺寸：{:.0} × {:.0} mm",
                wd.document.page.width_mm, wd.document.page.height_mm
            ))
            .size(10.5)
            .font(mono_font())
            .color(ink3),
        ]
        .spacing(7)
        .into(),
    );

    let quick_insert_card = card(
        "快捷插入",
        column![
            row![
                chip_btn("+ 段落", false, p, Message::Word(InsertBlock(WordBlockKind::Paragraph))),
                chip_btn("+ 二级标题", false, p, Message::Word(InsertBlock(WordBlockKind::Heading2))),
            ]
            .spacing(6),
            row![
                chip_btn("+ 列表项", false, p, Message::Word(InsertBlock(WordBlockKind::BulletList))),
                chip_btn("+ 编号项", false, p, Message::Word(InsertBlock(WordBlockKind::OrderedList))),
            ]
            .spacing(6),
            row![
                chip_btn("+ 表格", false, p, Message::Word(InsertBlock(WordBlockKind::Table))),
                chip_btn("+ 图片", false, p, Message::Word(PickInsertImage)),
                chip_btn("+ 分页符", false, p, Message::Word(InsertBlock(WordBlockKind::PageBreak))),
            ]
            .spacing(6),
        ]
        .spacing(6)
        .into(),
    );

    let body = paper_scroll(
        column![doc_info_card, page_card, quick_insert_card]
            .spacing(10)
            .padding(12)
            .width(Length::Fill),
        p,
    )
    .height(Length::Fill);

    container(body)
        .width(Length::Fixed(256.0))
        .height(Length::Fill)
        .style(move |_| {
            flat_surface(p.bg_tint_panel, 0.0.into()).border(Border {
                color: rgba(p.ink_4).scale_alpha(0.20),
                width: 1.0,
                radius: 0.0.into(),
            })
        })
        .into()
}

pub fn view_word_studio<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use WordMessage::*;
    let wd = &app.word_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    // Compact document tabs embedded right into the unified top header bar
    let mut tabs_row = row![].spacing(4).align_y(Alignment::Center);
    for (idx, tab) in wd.open_tabs.iter().enumerate() {
        let active = idx == wd.active_tab;
        let is_dirty = if active { wd.dirty } else { tab.dirty };
        let label = format!(
            "{}{}",
            truncate_display_units(&tab.title, 18),
            if is_dirty { " ●" } else { "" }
        );
        let mut inner = row![
            ui_icon(UiIcon::Doc, 11.5, if active { brand_deep } else { ink3 }),
            text(label)
                .size(11.5)
                .font(if active { semibold_font() } else { crate::views::ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { ink1 } else { ink2 }),
        ]
        .spacing(5)
        .align_y(Alignment::Center);

        if wd.open_tabs.len() > 1 {
            inner = inner.push(
                button(text("×").size(11.0).color(ink3))
                    .padding([0, 3])
                    .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 4.0.into()))
                    .on_press(Message::Word(CloseDocTab(idx))),
            );
        }

        tabs_row = tabs_row.push(
            button(inner)
                .padding([5, 10])
                .style(move |_, status| {
                    let mut st = flat_button(
                        if active { p.bg_paper } else { Color::TRANSPARENT },
                        p.bg_tint_hover,
                        ink1,
                        8.0.into(),
                    )(&iced::Theme::Light, status);
                    if active {
                        st.border = Border {
                            color: rgba(p.ink_4).scale_alpha(0.28),
                            width: 1.0,
                            radius: 8.0.into(),
                        };
                    }
                    st
                })
                .on_press(Message::Word(SwitchDocTab(idx))),
        );
    }
    tabs_row = tabs_row.push(
        button(
            text("+")
                .size(13.0)
                .font(semibold_font())
                .color(ink2),
        )
        .padding([3, 7])
        .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 7.0.into()))
        .on_press(Message::Word(ToggleNewDoc)),
    );

    let header = row![
        super::studio_back_button(p, Message::SelectDock(ActiveDock::Office)),
        button(ui_icon(
            UiIcon::SidebarToggle,
            14.0,
            if wd.sidebar_open { brand } else { ink3 },
        ))
        .padding([5, 8])
        .style(flat_button(
            if wd.sidebar_open { p.brand_soft } else { p.bg_tint_solid },
            p.bg_tint_hover,
            ink1,
            8.0.into(),
        ))
        .on_press(Message::Word(ToggleSidebar)),
        material_studio_icon("word", 18.0),
        tabs_row,
        space::horizontal(),
        chip_btn("查找", wd.find_open, p, Message::Word(ToggleFindBar)),
        chip_btn(
            {
                let total_rev = wd.pending_ai_revisions.len()
                    + wd.document.comments.iter().filter(|c| !c.resolved).count();
                if total_rev > 0 {
                    format!("审阅 ({total_rev})")
                } else {
                    "审阅".into()
                }
            },
            wd.review_panel_open,
            p,
            Message::Word(ToggleReviewPanel),
        ),
        chip_btn("属性", wd.inspector_open, p, Message::Word(ToggleInspector)),
        chip_btn("导出 PDF", false, p, Message::Word(ExportTypesetPdf)),
        crate::views::ui::view_studio_download_button(
            wd.file_path.as_deref(),
            app.active_workspace(),
            app.active_task_id.clone(),
            p,
        ),
        button(
            text(if wd.saving { "保存中…" } else { "保存" })
                .size(11.5)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(p.brand_ink),
        )
        .padding([5, 14])
        .style(flat_button(brand, brand_deep, p.brand_ink, 8.0.into()))
        .on_press_maybe((!wd.saving).then_some(Message::Word(Save))),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let objects = wd.document.blocks.iter().enumerate().filter_map(|(i, block)| {
        render_object(app, i, block, p).map(|el| (i, el))
    }).collect();
    let scroll = paper_scroll(paper_view::view(wd, p, objects), p)
        .id(paper_view::scroll_id())
        .width(Length::Fill)
        .height(Length::Fill);
    let canvas_body: Element<'a, Message> = if let Some(menu) = wd.floating_menu {
        stack![scroll, floating_menu::view_floating_overlay(app, menu, p)]
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    } else {
        scroll.into()
    };
    let canvas_area = container(canvas_body)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| {
            flat_surface(p.bg_tint_panel, 10.0.into()).border(Border {
                color: rgba(p.ink_4).scale_alpha(0.16),
                width: 1.0,
                radius: 10.0.into(),
            })
        });

    let reading = wd.view_mode == WordViewMode::Reading;
    let mut center = if reading {
        let reading_bar = row![
            material_studio_icon("word", 16.0),
            text(format!(
                "阅读模式 · {}",
                truncate_display_units(&wd.document.title, 28)
            ))
            .size(12.5)
            .font(semibold_font())
            .color(ink1)
            .shaping(text::Shaping::Advanced),
            space::horizontal(),
            chip_btn("查找", wd.find_open, p, Message::Word(ToggleFindBar)),
            button(
                text("退出阅读模式")
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([4, 11])
            .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 8.0.into()))
            .on_press(Message::Word(SetViewMode(WordViewMode::Page))),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill);
        column![reading_bar]
            .spacing(7)
            .padding([8, 16])
            .width(Length::Fill)
            .height(Length::Fill)
    } else {
        column![header, ribbon::view_ribbon(app, p)]
            .spacing(7)
            .padding([8, 12])
            .width(Length::Fill)
            .height(Length::Fill)
    };

    if wd.find_open {
        center = center.push(ribbon::view_find_bar(app, p));
    }
    if let Some(err) = &wd.error {
        center = center.push(
            container(
                row![
                    container(space().width(Length::Fixed(6.0)).height(Length::Fixed(6.0)))
                        .style(move |_| flat_surface(rgba(p.coral), 999.0.into())),
                    text(err)
                        .size(11.5)
                        .color(rgba(p.coral))
                        .shaping(text::Shaping::Advanced),
                    space::horizontal(),
                    button(ui_icon(UiIcon::Close, 11.0, rgba(p.coral)))
                        .padding(2)
                        .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 5.0.into()))
                        .on_press(Message::Word(DismissNotice)),
                ]
                .spacing(7)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .padding([4, 10])
            .width(Length::Fill)
            .style(move |_| {
                flat_surface(p.coral_soft, 8.0.into()).border(Border {
                    color: rgba(p.coral).scale_alpha(0.25),
                    width: 1.0,
                    radius: 8.0.into(),
                })
            }),
        );
    } else if let Some(notice) = &wd.notice {
        center = center.push(
            container(
                row![
                    container(space().width(Length::Fixed(6.0)).height(Length::Fixed(6.0)))
                        .style(move |_| flat_surface(brand, 999.0.into())),
                    text(notice)
                        .size(11.0)
                        .color(ink2)
                        .shaping(text::Shaping::Advanced),
                    space::horizontal(),
                    button(ui_icon(UiIcon::Close, 11.0, ink3))
                        .padding(2)
                        .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 5.0.into()))
                        .on_press(Message::Word(DismissNotice)),
                ]
                .spacing(7)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .padding([4, 10])
            .width(Length::Fill)
            .style(move |_| {
                flat_surface(p.bg_paper, 8.0.into()).border(Border {
                    color: brand.scale_alpha(0.28),
                    width: 1.0,
                    radius: 8.0.into(),
                })
            }),
        );
    }
    center = center.push(canvas_area).push(ribbon::view_status_bar(app, p));

    let mut shell = row![].width(Length::Fill).height(Length::Fill);
    if !reading && wd.sidebar_open {
        shell = shell.push(view_sidebar(app, p));
    }
    shell = shell.push(center);
    if !reading && wd.review_panel_open {
        shell = shell.push(review_panel::view_review_panel(app, p));
    }
    if !reading && wd.inspector_open {
        shell = shell.push(view_inspector(app, p));
    }
    shell.into()
}
