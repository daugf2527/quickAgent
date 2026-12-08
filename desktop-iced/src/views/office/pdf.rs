//! Pure Paper embedded in-window PDF Studio (`.pdf`).

use crate::icons::{UiIcon, material_studio_icon, ui_icon};
use crate::state::{
    ActiveDock, AppRuntime, Message, PdfAnnotKind, PdfAnnotZone, PdfInspectorTab, PdfMessage,
    PdfNavTab,
};
use crate::theme::{Palette, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::ui::{paper_input_style, paper_pick_list, truncate_display_units};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, image, row, space, text, text_input};
use iced::{Alignment, Border, Color, ContentFit, Element, Length, Padding};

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
            .font(if active { semibold_font() } else { ui_font() })
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([4, 8])
    .style(flat_button(bg, p.bg_tint_hover, rgba(p.ink_1), 7.0.into()))
    .on_press(msg)
    .into()
}

fn view_sidebar<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use PdfMessage::*;
    let pdf = &app.pdf_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let nav_btn = |tab: PdfNavTab, label: &'static str| {
        let active = pdf.nav_tab == tab;
        button(
            text(label)
                .size(11.0)
                .font(if active { semibold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { ink1 } else { ink3 }),
        )
        .width(Length::Fill)
        .padding([5, 6])
        .style(flat_button(
            if active { p.bg_paper } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink1,
            7.0.into(),
        ))
        .on_press(Message::Pdf(SetNavTab(tab)))
    };

    let tabs = container(
        row![
            nav_btn(PdfNavTab::Pages, "页面"),
            nav_btn(PdfNavTab::Files, "文档"),
            nav_btn(PdfNavTab::Outline, "目录"),
        ]
        .spacing(3),
    )
    .padding(3)
    .width(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into()));

    let mut col = column![tabs].spacing(10).padding(12).width(Length::Fill);

    match pdf.nav_tab {
        PdfNavTab::Pages => {
            col = col.push(
                text(format!("共 {} 页", pdf.pages.len()))
                    .size(11.0)
                    .color(ink3)
                    .shaping(text::Shaping::Advanced),
            );
            let mut list = column![].spacing(8).width(Length::Fill);
            for pg in &pdf.pages {
                let pno = pg.page_num as usize;
                let active = pdf.current_page == pno;
                let preview: Element<'a, Message> = if let Some(h) = &pg.thumb_handle {
                    container(
                        image(h.clone())
                            .width(Length::Fill)
                            .content_fit(ContentFit::Contain),
                    )
                    .height(Length::Fixed(132.0))
                    .width(Length::Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(move |_| flat_surface(Color::WHITE, 6.0.into()))
                    .into()
                } else {
                    let snippet = pg
                        .text
                        .lines()
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                        .take(4)
                        .collect::<Vec<_>>()
                        .join("\n");
                    container(
                        text(if snippet.is_empty() {
                            format!("第 {} 页", pg.page_num)
                        } else {
                            truncate_display_units(&snippet, 72)
                        })
                        .size(10.0)
                        .line_height(1.4)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                    )
                    .padding(8)
                    .height(Length::Fixed(104.0))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 6.0.into()))
                    .into()
                };

                let mut footer = row![
                    text(format!("第 {} 页", pg.page_num))
                        .size(11.0)
                        .font(if active { semibold_font() } else { ui_font() })
                        .shaping(text::Shaping::Advanced)
                        .color(if active { brand_deep } else { ink2 }),
                    space::horizontal(),
                ]
                .align_y(Alignment::Center);
                if pg.rotation != 0 {
                    footer = footer.push(
                        text(format!("{}°", pg.rotation))
                            .size(10.0)
                            .font(mono_font())
                            .color(ink3),
                    );
                }

                list = list.push(
                    button(column![preview, footer].spacing(6).width(Length::Fill))
                        .width(Length::Fill)
                        .padding(8)
                        .style(move |_, status| {
                            let hovered = matches!(status, button::Status::Hovered);
                            button::Style {
                                background: Some(
                                    if active {
                                        p.brand_soft
                                    } else if hovered {
                                        p.bg_tint_hover
                                    } else {
                                        p.bg_paper
                                    }
                                    .into(),
                                ),
                                border: Border {
                                    color: if active {
                                        brand
                                    } else {
                                        rgba(p.ink_4).scale_alpha(0.24)
                                    },
                                    width: if active { 1.5 } else { 1.0 },
                                    radius: 10.0.into(),
                                },
                                ..button::Style::default()
                            }
                        })
                        .on_press(Message::Pdf(GoToPage(pno))),
                );
            }
            col = col.push(paper_scroll(list, p).height(Length::Fill));
        }
        PdfNavTab::Files => {
            col = col.push(
                row![
                    text(format!("{} 个 PDF", pdf.files.len()))
                        .size(11.0)
                        .color(ink3)
                        .shaping(text::Shaping::Advanced),
                    space::horizontal(),
                    button(
                        text("示例 PDF")
                            .size(10.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([3, 8])
                    .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 999.0.into()))
                    .on_press(Message::Pdf(LoadSample)),
                ]
                .align_y(Alignment::Center)
                .width(Length::Fill),
            );
            col = col.push(
                text_input("搜索 .pdf 文档…", &pdf.file_search)
                    .size(11.5)
                    .padding([6, 9])
                    .style(paper_input_style(p))
                    .on_input(|s| Message::Pdf(FileSearchChanged(s))),
            );
            let q = pdf.file_search.trim().to_ascii_lowercase();
            let mut list = column![].spacing(4).width(Length::Fill);
            let mut shown = 0usize;
            for f in &pdf.files {
                if !q.is_empty()
                    && !f.name.to_ascii_lowercase().contains(&q)
                    && !f.rel_path.to_ascii_lowercase().contains(&q)
                {
                    continue;
                }
                shown += 1;
                let active = pdf.file_path.as_deref() == Some(f.abs_path.as_str());
                let folder = f.rel_path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
                let mut item_col = column![
                    text(truncate_display_units(&f.name, 24))
                        .size(12.0)
                        .font(if active { semibold_font() } else { ui_font() })
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(if active { brand_deep } else { ink1 }),
                ]
                .spacing(2);
                if !folder.is_empty() {
                    item_col = item_col.push(
                        text(truncate_display_units(folder, 26))
                            .size(10.0)
                            .font(mono_font())
                            .wrapping(text::Wrapping::None)
                            .color(ink3),
                    );
                }
                list = list.push(
                    button(
                        row![
                            ui_icon(UiIcon::Doc, 13.0, if active { brand_deep } else { ink3 }),
                            item_col
                        ]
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
                    .on_press(Message::Pdf(OpenFile(f.abs_path.clone()))),
                );
            }
            if shown == 0 {
                list = list.push(
                    container(
                        text("工作区暂无 .pdf 文件，可点击上方「示例 PDF」或从创作台导入本地 PDF")
                            .size(11.5)
                            .color(ink3)
                            .shaping(text::Shaping::Advanced),
                    )
                    .padding([12, 6]),
                );
            }
            col = col.push(paper_scroll(list, p).height(Length::Fill));
        }
        PdfNavTab::Outline => {
            let mut list = column![].spacing(4).width(Length::Fill);
            if pdf.outline.is_empty() {
                list = list.push(
                    container(
                        text("当前 PDF 未包含内置书签目录，可使用「页面」缩略图或右侧「检索」定位内容")
                            .size(11.5)
                            .color(ink3)
                            .shaping(text::Shaping::Advanced),
                    )
                    .padding([12, 6]),
                );
            } else {
                for item in &pdf.outline {
                    let indent = (item.depth.min(4) as f32) * 12.0;
                    let target = item.page.unwrap_or(1) as usize;
                    let active = item.page.is_some_and(|pg| pg as usize == pdf.current_page);
                    list = list.push(
                        button(
                            row![
                                space().width(Length::Fixed(indent)),
                                text(truncate_display_units(&item.title, 20))
                                    .size(11.5)
                                    .font(if active { semibold_font() } else { ui_font() })
                                    .wrapping(text::Wrapping::None)
                                    .shaping(text::Shaping::Advanced)
                                    .color(if active { brand_deep } else { ink2 }),
                                space::horizontal(),
                                text(item.page.map(|n| format!("P{n}")).unwrap_or_default())
                                    .size(10.0)
                                    .font(mono_font())
                                    .color(ink3),
                            ]
                            .spacing(4)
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
                        .on_press(Message::Pdf(GoToPage(target))),
                    );
                }
            }
            col = col.push(paper_scroll(list, p).height(Length::Fill));
        }
    }

    container(col)
        .width(Length::Fixed(236.0))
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

fn view_inspector<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use PdfMessage::*;
    let pdf = &app.pdf_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let tab_btn = |tab: PdfInspectorTab, label: &'static str| {
        let active = pdf.inspector_tab == tab;
        button(
            text(label)
                .size(11.0)
                .font(if active { semibold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { ink1 } else { ink3 }),
        )
        .width(Length::Fill)
        .padding([5, 6])
        .style(flat_button(
            if active { p.bg_paper } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink1,
            7.0.into(),
        ))
        .on_press(Message::Pdf(SetInspectorTab(tab)))
    };

    let tabs = container(
        row![
            tab_btn(PdfInspectorTab::Annotate, "批注"),
            tab_btn(PdfInspectorTab::Search, "检索"),
            tab_btn(PdfInspectorTab::Organize, "整理"),
        ]
        .spacing(3),
    )
    .padding(3)
    .width(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into()));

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

    let mut content = column![].spacing(10).width(Length::Fill);

    match pdf.inspector_tab {
        PdfInspectorTab::Annotate => {
            let mut annot_body = column![
                text("标注类型")
                    .size(10.5)
                    .color(ink3)
                    .shaping(text::Shaping::Advanced),
                paper_pick_list(
                    &PdfAnnotKind::ALL[..],
                    Some(pdf.annot_kind),
                    |k| Message::Pdf(SetAnnotKind(k)),
                    p,
                )
                .width(Length::Fill),
                text("落点区域")
                    .size(10.5)
                    .color(ink3)
                    .shaping(text::Shaping::Advanced),
                paper_pick_list(
                    &PdfAnnotZone::ALL[..],
                    Some(pdf.annot_zone),
                    |z| Message::Pdf(SetAnnotZone(z)),
                    p,
                )
                .width(Length::Fill),
            ]
            .spacing(7);

            if pdf.annot_kind == PdfAnnotKind::TextNote {
                annot_body = annot_body.push(
                    text_input("输入要写入 PDF 的文字批注…", &pdf.annot_text)
                        .size(11.5)
                        .padding([6, 9])
                        .style(paper_input_style(p))
                        .on_input(|s| Message::Pdf(AnnotTextChanged(s)))
                        .on_submit(Message::Pdf(ApplyPdfAnnotation)),
                );
            }
            annot_body = annot_body.push(
                button(
                    text(format!("写入第 {} 页 PDF", pdf.current_page))
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(p.brand_ink),
                )
                .width(Length::Fill)
                .padding([6, 10])
                .style(flat_button(brand, brand_deep, p.brand_ink, 8.0.into()))
                .on_press(Message::Pdf(ApplyPdfAnnotation)),
            );
            content = content.push(card("PDF 矢量批注", annot_body.into()));

            let mut notes_col = column![
                row![
                    text_input("记录本页阅读笔记…", &pdf.note_draft)
                        .size(11.5)
                        .padding([6, 8])
                        .style(paper_input_style(p))
                        .on_input(|s| Message::Pdf(NoteDraftChanged(s)))
                        .on_submit(Message::Pdf(AddReadingNote)),
                    button(
                        text("+ 记")
                            .size(11.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([6, 9])
                    .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 8.0.into()))
                    .on_press(Message::Pdf(AddReadingNote)),
                ]
                .spacing(6),
            ]
            .spacing(8);

            if pdf.notes.is_empty() {
                notes_col = notes_col.push(
                    text("暂无阅读笔记")
                        .size(11.0)
                        .color(ink3)
                        .shaping(text::Shaping::Advanced),
                );
            } else {
                for note in &pdf.notes {
                    let note_id = note.id;
                    let note_page = note.page as usize;
                    notes_col = notes_col.push(
                        container(
                            column![
                                row![
                                    button(
                                        text(format!("第 {} 页", note.page))
                                            .size(10.0)
                                            .font(semibold_font())
                                            .color(brand_deep)
                                            .shaping(text::Shaping::Advanced),
                                    )
                                    .padding([1, 6])
                                    .style(flat_button(
                                        p.brand_soft,
                                        p.bg_tint_hover,
                                        brand_deep,
                                        6.0.into(),
                                    ))
                                    .on_press(Message::Pdf(GoToPage(note_page))),
                                    space::horizontal(),
                                    button(ui_icon(UiIcon::Close, 11.0, ink3))
                                        .padding(3)
                                        .style(flat_button(
                                            Color::TRANSPARENT,
                                            p.bg_tint_hover,
                                            ink1,
                                            5.0.into(),
                                        ))
                                        .on_press(Message::Pdf(RemoveReadingNote(note_id))),
                                ]
                                .align_y(Alignment::Center),
                                text(note.text.clone())
                                    .size(11.5)
                                    .line_height(1.45)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink1),
                            ]
                            .spacing(5),
                        )
                        .padding(8)
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
                    );
                }
            }
            content = content.push(card("阅读笔记", notes_col.into()));
        }
        PdfInspectorTab::Search => {
            let search_box = column![
                text_input("输入关键词全文检索…", &pdf.search_query)
                    .size(11.5)
                    .padding([6, 9])
                    .style(paper_input_style(p))
                    .on_input(|s| Message::Pdf(SearchQueryChanged(s)))
                    .on_submit(Message::Pdf(RunSearch)),
                row![
                    chip_btn("区分大小写", pdf.search_case_sensitive, p, Message::Pdf(ToggleSearchCase)),
                    space::horizontal(),
                    button(
                        text("检索")
                            .size(11.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(p.brand_ink),
                    )
                    .padding([5, 12])
                    .style(flat_button(brand, brand_deep, p.brand_ink, 8.0.into()))
                    .on_press(Message::Pdf(RunSearch)),
                ]
                .align_y(Alignment::Center),
            ]
            .spacing(8);
            content = content.push(card("全文关键词检索", search_box.into()));

            let mut hits_col = column![].spacing(6);
            if pdf.search_hits.is_empty() {
                hits_col = hits_col.push(
                    text("输入关键词并回车检索所有页面")
                        .size(11.0)
                        .color(ink3)
                        .shaping(text::Shaping::Advanced),
                );
            } else {
                for hit in &pdf.search_hits {
                    let target = hit.page as usize;
                    hits_col = hits_col.push(
                        button(
                            column![
                                text(format!("第 {} 页", hit.page))
                                    .size(10.5)
                                    .font(semibold_font())
                                    .color(brand_deep)
                                    .shaping(text::Shaping::Advanced),
                                text(truncate_display_units(&hit.excerpt, 84))
                                    .size(11.0)
                                    .line_height(1.4)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink2),
                            ]
                            .spacing(3)
                            .width(Length::Fill),
                        )
                        .width(Length::Fill)
                        .padding(8)
                        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 8.0.into()))
                        .on_press(Message::Pdf(GoToPage(target))),
                    );
                }
            }
            content = content.push(card("匹配结果", hits_col.into()));
        }
        PdfInspectorTab::Organize => {
            let page_ops = column![
                row![
                    chip_btn("↶ 逆时针 90°", false, p, Message::Pdf(RotateCurrentPage(-90))),
                    chip_btn("↷ 顺时针 90°", false, p, Message::Pdf(RotateCurrentPage(90))),
                ]
                .spacing(6),
                row![
                    chip_btn("← 前移页", false, p, Message::Pdf(MoveCurrentPage(-1))),
                    chip_btn("→ 后移页", false, p, Message::Pdf(MoveCurrentPage(1))),
                ]
                .spacing(6),
                button(
                    text(format!("删除当前第 {} 页", pdf.current_page))
                        .size(11.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(coral),
                )
                .width(Length::Fill)
                .padding([5, 10])
                .style(flat_button(p.coral_soft, p.bg_tint_hover, coral, 8.0.into()))
                .on_press(Message::Pdf(DeleteCurrentPage)),
            ]
            .spacing(7);
            content = content.push(card("页面编辑", page_ops.into()));

            let split_box = column![
                text("页码范围（如 1-2, 4）")
                    .size(10.5)
                    .color(ink3)
                    .shaping(text::Shaping::Advanced),
                text_input("1-2", &pdf.split_range)
                    .size(11.5)
                    .padding([5, 8])
                    .style(paper_input_style(p))
                    .on_input(|s| Message::Pdf(SplitRangeChanged(s))),
                text("导出相对路径")
                    .size(10.5)
                    .color(ink3)
                    .shaping(text::Shaping::Advanced),
                text_input("exports/split.pdf", &pdf.split_output)
                    .size(11.5)
                    .padding([5, 8])
                    .style(paper_input_style(p))
                    .on_input(|s| Message::Pdf(SplitOutputChanged(s))),
                button(
                    text("拆分导出 PDF")
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .width(Length::Fill)
                .padding([6, 10])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 8.0.into()))
                .on_press(Message::Pdf(RunSplitExport)),
            ]
            .spacing(6);
            content = content.push(card("按页拆分", split_box.into()));

            let mut merge_box = column![
                text("追加合并的 PDF 路径（逗号分隔）")
                    .size(10.5)
                    .color(ink3)
                    .shaping(text::Shaping::Advanced),
                text_input("docs/b.pdf, docs/c.pdf", &pdf.merge_files)
                    .size(11.5)
                    .padding([5, 8])
                    .style(paper_input_style(p))
                    .on_input(|s| Message::Pdf(MergeFilesChanged(s))),
            ]
            .spacing(6);

            if !pdf.files.is_empty() {
                let mut quick = row![].spacing(4);
                for f in pdf.files.iter().take(3) {
                    quick = quick.push(chip_btn(
                        format!("+ {}", truncate_display_units(&f.name, 10)),
                        false,
                        p,
                        Message::Pdf(AppendMergeFile(f.rel_path.clone())),
                    ));
                }
                merge_box = merge_box.push(quick);
            }

            merge_box = merge_box.push(
                text_input("exports/merged.pdf", &pdf.merge_output)
                    .size(11.5)
                    .padding([5, 8])
                    .style(paper_input_style(p))
                    .on_input(|s| Message::Pdf(MergeOutputChanged(s))),
            );
            merge_box = merge_box.push(
                button(
                    text("合并导出 PDF")
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .width(Length::Fill)
                .padding([6, 10])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 8.0.into()))
                .on_press(Message::Pdf(RunMergeExport)),
            );
            content = content.push(card("合并多份 PDF", merge_box.into()));
        }
    }

    container(
        column![tabs, paper_scroll(content, p).height(Length::Fill)]
            .spacing(10)
            .padding(12)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fixed(272.0))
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

pub fn view_pdf_studio<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use PdfMessage::*;
    let pdf = &app.pdf_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let title_str = format!("{}{}", pdf.title, if pdf.dirty { " ●" } else { "" });
    let total_pages = pdf.pages.len().max(1);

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
            if pdf.sidebar_open { brand } else { ink3 },
        ))
        .padding([6, 8])
        .style(flat_button(
            if pdf.sidebar_open { p.brand_soft } else { p.bg_tint_solid },
            p.bg_tint_hover,
            ink1,
            8.0.into(),
        ))
        .on_press(Message::Pdf(ToggleSidebar)),
        material_studio_icon("pdf", 19.0),
        text(truncate_display_units(&title_str, 22))
            .size(15.0)
            .font(bold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        container(
            text(format!("{} / {} 页", pdf.current_page, total_pages))
                .size(10.5)
                .font(mono_font())
                .color(ink3),
        )
        .padding([2, 8])
        .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into())),
        space::horizontal(),
        button(
            text("撤销")
                .size(11.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if pdf.undo_stack.is_empty() { ink3 } else { ink2 }),
        )
        .padding([5, 8])
        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 7.0.into()))
        .on_press_maybe((!pdf.undo_stack.is_empty()).then_some(Message::Pdf(Undo))),
        button(
            text("重做")
                .size(11.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if pdf.redo_stack.is_empty() { ink3 } else { ink2 }),
        )
        .padding([5, 8])
        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 7.0.into()))
        .on_press_maybe((!pdf.redo_stack.is_empty()).then_some(Message::Pdf(Redo))),
        chip_btn("批注与整理", pdf.inspector_open, p, Message::Pdf(ToggleInspector)),
        button(
            text("定位")
                .size(11.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        )
        .padding([5, 9])
        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 8.0.into()))
        .on_press_maybe(pdf.file_path.is_some().then_some(Message::Pdf(RevealFile))),
        crate::views::ui::view_studio_download_button(
            pdf.file_path.as_deref(),
            app.active_workspace(),
            app.active_task_id.clone(),
            p,
        ),
        button(
            text(if pdf.saving { "保存中…" } else { "保存" })
                .size(11.5)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(p.brand_ink),
        )
        .padding([6, 13])
        .style(flat_button(brand, brand_deep, p.brand_ink, 8.0.into()))
        .on_press_maybe((!pdf.saving && !pdf.pdf_bytes.is_empty()).then_some(Message::Pdf(Save))),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let cur_pg = pdf.current_page_data();
    let dim_label = cur_pg
        .map(|pg| {
            format!(
                "{:.0} × {:.0} pt · {}°",
                pg.width_pt, pg.height_pt, pg.rotation
            )
        })
        .unwrap_or_default();

    let toolbar = container(
        row![
            chip_btn("← 上页", false, p, Message::Pdf(PrevPage)),
            text_input("页码", &pdf.page_input)
                .size(11.5)
                .padding([4, 6])
                .width(Length::Fixed(46.0))
                .style(paper_input_style(p))
                .on_input(|s| Message::Pdf(PageInputChanged(s)))
                .on_submit(Message::Pdf(JumpToPageInput)),
            chip_btn("跳转", false, p, Message::Pdf(JumpToPageInput)),
            chip_btn("下页 →", false, p, Message::Pdf(NextPage)),
            container(space().width(Length::Fixed(1.0)).height(Length::Fixed(16.0)))
                .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.32), 1.0.into())),
            chip_btn("75%", pdf.zoom_pct == 75, p, Message::Pdf(SetZoom(75))),
            chip_btn("100%", pdf.zoom_pct == 100, p, Message::Pdf(SetZoom(100))),
            chip_btn("125%", pdf.zoom_pct == 125, p, Message::Pdf(SetZoom(125))),
            chip_btn("150%", pdf.zoom_pct == 150, p, Message::Pdf(SetZoom(150))),
            container(space().width(Length::Fixed(1.0)).height(Length::Fixed(16.0)))
                .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.32), 1.0.into())),
            chip_btn("↷ 旋转", false, p, Message::Pdf(RotateCurrentPage(90))),
            chip_btn("文本层", pdf.show_text_drawer, p, Message::Pdf(ToggleTextDrawer)),
            chip_btn("复制本页", false, p, Message::Pdf(CopyPageText)),
            space::horizontal(),
            text(dim_label)
                .size(10.5)
                .font(mono_font())
                .color(ink3),
        ]
        .spacing(5)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding([6, 10])
    .width(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into()));

    // Centered PDF page sheet
    let sheet_w = (620.0 * (pdf.zoom_pct as f32 / 100.0)).clamp(440.0, 960.0);
    let page_body: Element<'a, Message> = if let Some(pg) = cur_pg {
        if let Some(handle) = &pg.image_handle {
            container(
                image(handle.clone())
                    .width(Length::Fixed(sheet_w))
                    .content_fit(ContentFit::Contain),
            )
            .padding(6)
            .style(move |_| {
                flat_surface(Color::WHITE, 8.0.into()).border(Border {
                    color: rgba(p.ink_4).scale_alpha(0.30),
                    width: 1.0,
                    radius: 8.0.into(),
                })
            })
            .into()
        } else {
            let txt = if pg.text.trim().is_empty() {
                "（当前页为扫描图像或无文本层；若系统安装了 poppler-utils 将自动显示高清页面图像）"
                    .to_owned()
            } else {
                pg.text.clone()
            };
            container(
                column![
                    row![
                        text(format!("第 {} 页", pg.page_num))
                            .size(11.5)
                            .font(semibold_font())
                            .color(brand_deep)
                            .shaping(text::Shaping::Advanced),
                        space::horizontal(),
                        text(format!("{:.0} × {:.0} pt", pg.width_pt, pg.height_pt))
                            .size(10.5)
                            .font(mono_font())
                            .color(ink3),
                    ]
                    .width(Length::Fill),
                    text(txt)
                        .size(13.5)
                        .line_height(1.7)
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                ]
                .spacing(14),
            )
            .width(Length::Fixed(sheet_w))
            .padding([36, 44])
            .style(move |_| {
                flat_surface(p.bg_paper, 10.0.into()).border(Border {
                    color: rgba(p.ink_4).scale_alpha(0.28),
                    width: 1.0,
                    radius: 10.0.into(),
                })
            })
            .into()
        }
    } else {
        container(
            text("暂无可显示的 PDF 页面")
                .size(13.0)
                .color(ink3)
                .shaping(text::Shaping::Advanced),
        )
        .padding(48)
        .into()
    };

    let mut stage_col = column![page_body]
        .spacing(14)
        .align_x(Alignment::Center)
        .padding([18, 22])
        .width(Length::Fill);

    if pdf.show_text_drawer
        && let Some(pg) = cur_pg
    {
        let excerpt = if pg.text.trim().is_empty() {
            "当前页未提取到文本内容".to_owned()
        } else {
            pg.text.clone()
        };
        stage_col = stage_col.push(
            container(
                column![
                    row![
                        text(format!("第 {} 页提取文本", pg.page_num))
                            .size(11.5)
                            .font(semibold_font())
                            .color(ink2)
                            .shaping(text::Shaping::Advanced),
                        space::horizontal(),
                        chip_btn("复制全文", false, p, Message::Pdf(CopyPageText)),
                    ]
                    .align_y(Alignment::Center),
                    text(excerpt)
                        .size(12.0)
                        .font(mono_font())
                        .line_height(1.55)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                ]
                .spacing(8),
            )
            .width(Length::Fixed(sheet_w))
            .padding(14)
            .style(move |_| {
                flat_surface(p.bg_paper, 10.0.into()).border(Border {
                    color: rgba(p.ink_4).scale_alpha(0.26),
                    width: 1.0,
                    radius: 10.0.into(),
                })
            }),
        );
    }

    let stage = container(
        paper_scroll(stage_col, p)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_panel, 12.0.into()));

    let mut center = column![header, toolbar]
        .spacing(8)
        .padding(Padding {
            top: 12.0,
            right: 16.0,
            bottom: 12.0,
            left: 16.0,
        })
        .width(Length::Fill)
        .height(Length::Fill);

    if let Some(err) = &pdf.error {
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
    } else if let Some(notice) = &pdf.notice {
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
    } else if let Some(fb) = &pdf.render_fallback_reason {
        center = center.push(
            container(
                text(fb)
                    .size(11.5)
                    .color(ink3)
                    .shaping(text::Shaping::Advanced),
            )
            .padding([5, 10])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
        );
    }

    center = center.push(stage);

    let mut shell = row![].width(Length::Fill).height(Length::Fill);
    if pdf.sidebar_open {
        shell = shell.push(view_sidebar(app, p));
    }
    shell = shell.push(center);
    if pdf.inspector_open {
        shell = shell.push(view_inspector(app, p));
    }
    shell.into()
}
