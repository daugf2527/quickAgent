//! Pure Paper embedded in-window Word Studio (`.docx`).

mod paper_view;
mod review;

use crate::icons::{UiIcon, material_studio_icon, ui_icon};
use crate::state::{
    ActiveDock, AppRuntime, Message, WordBlockKind, WordFontSizeOption, WordMarginPreset,
    WordMessage, WordPagePreset, WordSidebarTab, WordTemplate,
};
use crate::theme::{Palette, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::ui::{paper_input_style, paper_pick_list, truncate_display_units};
use crate::views::{bold_font, mono_font, semibold_font};
use iced::widget::{
    button, column, container, image, row, space, stack, text, text_editor, text_input,
};
use iced::{Alignment, Border, Color, Element, Length};
use rust_docx::ast::{Align, Block};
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

fn chip_btn<'a>(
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
                        text("文档中暂无标题（使用 H1–H3 自动生成大纲）")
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

fn view_ribbon<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use WordMessage::*;
    let wd = &app.word_studio;
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);

    let sel_block = wd.selected_block.and_then(|i| wd.document.blocks.get(i));
    let is_para = matches!(sel_block, Some(Block::Paragraph { .. }));
    let is_h1 = matches!(sel_block, Some(Block::Heading { level: 1, .. }));
    let is_h2 = matches!(sel_block, Some(Block::Heading { level: 2, .. }));
    let is_h3 = matches!(sel_block, Some(Block::Heading { level: 3, .. }));
    let is_ul = matches!(sel_block, Some(Block::ListItem { ordered: false, .. }));
    let is_ol = matches!(sel_block, Some(Block::ListItem { ordered: true, .. }));

    let run = wd.selected_primary_run();
    let is_bold = run.and_then(|r| r.bold).unwrap_or(false);
    let is_italic = run.and_then(|r| r.italic).unwrap_or(false);
    let is_under = run.and_then(|r| r.underline).unwrap_or(false);
    let is_strike = run.and_then(|r| r.strike).unwrap_or(false);
    let cur_pt = run.and_then(|r| r.font_size_pt).unwrap_or(11.0);
    let cur_size_opt = WordFontSizeOption::nearest(cur_pt);
    let cur_align = wd.selected_align();

    let sep = || {
        container(space().width(Length::Fixed(1.0)).height(Length::Fixed(16.0)))
            .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.32), 1.0.into()))
    };

    let color_swatch = |hex: Option<&'static str>, swatch_color: Color| {
        let active = run.and_then(|r| r.color.as_deref()) == hex;
        button(
            container(space().width(Length::Fixed(12.0)).height(Length::Fixed(12.0)))
                .style(move |_| {
                    flat_surface(swatch_color, 999.0.into()).border(Border {
                        color: if active { rgba(p.brand) } else { rgba(p.ink_4).scale_alpha(0.45) },
                        width: if active { 2.0 } else { 1.0 },
                        radius: 999.0.into(),
                    })
                }),
        )
        .padding(3)
        .style(flat_button(
            if active { p.brand_soft } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink2,
            999.0.into(),
        ))
        .on_press(Message::Word(SetTextColor(hex.map(str::to_owned))))
    };

    let mut row1 = row![
        button(
            text("撤销")
                .size(11.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if wd.undo_stack.is_empty() { ink3 } else { ink2 }),
        )
        .padding([4, 8])
        .style(flat_button(p.bg_paper, p.bg_tint_hover, rgba(p.ink_1), 7.0.into()))
        .on_press_maybe((!wd.undo_stack.is_empty()).then_some(Message::Word(Undo))),
        button(
            text("重做")
                .size(11.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if wd.redo_stack.is_empty() { ink3 } else { ink2 }),
        )
        .padding([4, 8])
        .style(flat_button(p.bg_paper, p.bg_tint_hover, rgba(p.ink_1), 7.0.into()))
        .on_press_maybe((!wd.redo_stack.is_empty()).then_some(Message::Word(Redo))),
        sep(),
        chip_btn("正文", is_para, p, Message::Word(ConvertBlock(WordBlockKind::Paragraph))),
        chip_btn("H1", is_h1, p, Message::Word(ConvertBlock(WordBlockKind::Heading1))),
        chip_btn("H2", is_h2, p, Message::Word(ConvertBlock(WordBlockKind::Heading2))),
        chip_btn("H3", is_h3, p, Message::Word(ConvertBlock(WordBlockKind::Heading3))),
        chip_btn("• 列表", is_ul, p, Message::Word(ConvertBlock(WordBlockKind::BulletList))),
        chip_btn("1. 编号", is_ol, p, Message::Word(ConvertBlock(WordBlockKind::OrderedList))),
        sep(),
        chip_btn("B", is_bold, p, Message::Word(ToggleBold)),
        chip_btn("I", is_italic, p, Message::Word(ToggleItalic)),
        chip_btn("U", is_under, p, Message::Word(ToggleUnderline)),
        chip_btn("S", is_strike, p, Message::Word(ToggleStrike)),
        paper_pick_list(
            &WordFontSizeOption::ALL[..],
            Some(cur_size_opt),
            |opt| Message::Word(SetFontSize(opt)),
            p,
        )
        .width(Length::Fixed(72.0)),
        color_swatch(None, rgba(p.ink_1)),
        color_swatch(Some("#0F766E"), Color::from_rgb8(15, 118, 110)),
        color_swatch(Some("#1D4ED8"), Color::from_rgb8(29, 78, 216)),
        color_swatch(Some("#DC2626"), Color::from_rgb8(220, 38, 38)),
        color_swatch(Some("#B45309"), Color::from_rgb8(180, 83, 9)),
        sep(),
        chip_btn("左", cur_align == Align::Left, p, Message::Word(SetAlign(Align::Left))),
        chip_btn("中", cur_align == Align::Center, p, Message::Word(SetAlign(Align::Center))),
        chip_btn("右", cur_align == Align::Right, p, Message::Word(SetAlign(Align::Right))),
        chip_btn("+ 表格", false, p, Message::Word(InsertBlock(WordBlockKind::Table))),
    ]
    .spacing(4)
    .align_y(Alignment::Center)
    .width(Length::Fill);
    if matches!(sel_block, Some(Block::Table { .. })) {
        for (label, action) in [("＋行", TableAddRow), ("−行", TableRemoveRow), ("＋列", TableAddCol),
            ("−列", TableRemoveCol), ("删除表格", DeleteTable)] {
            row1 = row1.push(chip_btn(label, false, p, Message::Word(action)));
        }
    }

    container(row1.wrap())
        .padding([6, 10])
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into()))
        .into()
}

fn view_find_bar<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use WordMessage::*;
    let wd = &app.word_studio;
    let matches = wd.find_match_count();
    let ink2 = rgba(p.ink_2);
    let brand_deep = rgba(p.brand_deep);

    container(
        row![
            text("查找")
                .size(11.5)
                .font(semibold_font())
                .color(ink2)
                .shaping(text::Shaping::Advanced),
            text_input("输入查找词…", &wd.find_query)
                .size(12.0)
                .padding([5, 9])
                .width(Length::Fixed(190.0))
                .style(paper_input_style(p))
                .on_input(|s| Message::Word(FindQueryChanged(s))),
            container(
                text(format!("{matches} 处匹配"))
                    .size(10.5)
                    .font(mono_font())
                    .color(if matches > 0 { brand_deep } else { rgba(p.ink_3) }),
            )
            .padding([3, 8])
            .style(move |_| {
                flat_surface(
                    if matches > 0 { p.brand_soft } else { p.bg_paper },
                    999.0.into(),
                )
            }),
            text("替换为")
                .size(11.5)
                .font(semibold_font())
                .color(ink2)
                .shaping(text::Shaping::Advanced),
            text_input("替换内容…", &wd.replace_text)
                .size(12.0)
                .padding([5, 9])
                .width(Length::Fixed(190.0))
                .style(paper_input_style(p))
                .on_input(|s| Message::Word(ReplaceTextChanged(s)))
                .on_submit(Message::Word(RunReplaceAll)),
            chip_btn("区分大小写", wd.find_case_sensitive, p, Message::Word(ToggleCaseSensitive)),
            button(
                text("全部替换")
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            )
            .padding([5, 11])
            .style(flat_button(rgba(p.brand), brand_deep, p.brand_ink, 7.0.into()))
            .on_press_maybe((!wd.find_query.is_empty()).then_some(Message::Word(RunReplaceAll))),
            space::horizontal(),
            button(ui_icon(UiIcon::Close, 13.0, rgba(p.ink_3)))
                .padding(5)
                .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, rgba(p.ink_1), 6.0.into()))
                .on_press(Message::Word(ToggleFindBar)),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding([7, 12])
    .width(Length::Fill)
    .style(move |_| {
        flat_surface(p.bg_paper, 10.0.into()).border(Border {
            color: rgba(p.ink_4).scale_alpha(0.28),
            width: 1.0,
            radius: 10.0.into(),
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
            let mut table = column![].width(Length::Fill);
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
                    line = line.push(container(cell_body).width(Length::Fill).style(move |_| {
                        flat_surface(if selected { p.brand_soft } else { Color::TRANSPARENT }, 0.0.into())
                    }));
                    grid = grid.push(container(space())
                        .width(Length::Fill).height(Length::Fill)
                        .style(move |_| container::Style::default().border(Border {
                            color: rgba(p.ink_4).scale_alpha(0.44), width: 0.65, radius: 0.0.into(),
                        })));
                }
                // Measure the text first, then draw a full-height grid using the same column widths.
                let background = if ri == 0 { p.bg_tint_solid } else { p.bg_paper };
                table = table.push(stack![
                    container(line).width(Length::Fill).style(move |_| flat_surface(background, 0.0.into())),
                    grid,
                ].width(Length::Fill));
            }
            Some(table.into())
        }
        Block::Image { media_id, width_px, alt, .. } => {
            let body: Element<'a, Message> = if let Some(handle) = wd.media_handles.get(media_id) {
                image(handle.clone()).width(Length::Fixed((*width_px as f32).clamp(10., 610.))).into()
            } else {
                text(if alt.is_empty() { "图片不可用".into() } else { alt.clone() })
                    .color(rgba(p.ink_3)).shaping(text::Shaping::Advanced).into()
            };
            Some(container(body).center_x(Length::Fill).into())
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

    let title_str = format!(
        "{}{}",
        if wd.document.title.trim().is_empty() {
            "未命名文档"
        } else {
            wd.document.title.as_str()
        },
        if wd.dirty { " ●" } else { "" }
    );
    let words = wd.word_count();

    let header = row![
        button(
            text("← 创作台")
                .size(11.5)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        )
        .padding([6, 9])
        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 8.0.into()))
        .on_press(Message::SelectDock(ActiveDock::Office)),
        button(ui_icon(
            UiIcon::SidebarToggle,
            14.0,
            if wd.sidebar_open { brand } else { ink3 },
        ))
        .padding([6, 8])
        .style(flat_button(
            if wd.sidebar_open { p.brand_soft } else { p.bg_tint_solid },
            p.bg_tint_hover,
            ink1,
            8.0.into(),
        ))
        .on_press(Message::Word(ToggleSidebar)),
        material_studio_icon("word", 19.0),
        text(truncate_display_units(&title_str, 22))
            .size(15.0)
            .font(bold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        container(
            text(format!("{words} 字"))
                .size(10.5)
                .font(mono_font())
                .color(ink3),
        )
        .padding([2, 8])
        .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into())),
        space::horizontal(),
        chip_btn(format!("审阅 {}", wd.review.pending()), wd.review.open, p, Message::Word(Review(crate::state::ReviewAction::Toggle))),
        chip_btn("查找替换", wd.find_open, p, Message::Word(ToggleFindBar)),
        chip_btn("属性", wd.inspector_open, p, Message::Word(ToggleInspector)),
        button(
            text("转 MD")
                .size(11.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        )
        .padding([5, 9])
        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 8.0.into()))
        .on_press(Message::Word(ExportMarkdown)),
        button(
            text("定位")
                .size(11.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        )
        .padding([5, 9])
        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 8.0.into()))
        .on_press_maybe(wd.file_path.is_some().then_some(Message::Word(RevealFile))),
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
        .padding([6, 13])
        .style(flat_button(brand, brand_deep, p.brand_ink, 8.0.into()))
        .on_press_maybe((!wd.saving).then_some(Message::Word(Save))),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill).wrap();

    let objects = wd.document.blocks.iter().enumerate().filter_map(|(i, block)| {
        render_object(app, i, block, p).map(|el| (i, el))
    }).collect();
    let canvas_area = container(paper_scroll(paper_view::view(wd, p, objects), p)
        .id(paper_view::scroll_id()).width(Length::Fill).height(Length::Fill))
        .width(Length::Fill).height(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_panel, 2.0.into()));

    let mut center = column![header, view_ribbon(app, p)]
        .spacing(10)
        .padding([12, 16])
        .width(Length::Fill)
        .height(Length::Fill);

    if wd.find_open {
        center = center.push(view_find_bar(app, p));
    }
    if let Some(err) = &wd.error {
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
    } else if let Some(notice) = &wd.notice {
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
    // Keep the paper's widget tree and pointer capture alive while dragging.
    let mut layers = stack![canvas_area];
    if !wd.loading && !wd.paper.collapsed() && wd.selected_cell.is_none() && wd.review.draft.is_none() {
        layers = layers.push(container(review::selection_bar(p))
            .padding(10).align_bottom(Length::Fill).center_x(Length::Fill));
    }
    center = center.push(layers);

    let mut shell = row![].width(Length::Fill).height(Length::Fill);
    if wd.sidebar_open && !wd.review.open {
        shell = shell.push(view_sidebar(app, p));
    }
    shell = shell.push(center);
    if wd.review.open {
        shell = shell.push(review::panel(wd,p));
    } else if wd.inspector_open {
        shell = shell.push(view_inspector(app, p));
    }
    shell.into()
}
