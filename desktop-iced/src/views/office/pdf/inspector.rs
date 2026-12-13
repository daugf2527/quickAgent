//! Right-side inspector panel for PDF Studio: Annotate (multi-color + stamps + notes),
//! Search (prev/next hit jump), and Organize (rotate/reorder/delete/watermark/page numbers/metadata/split/merge).

use crate::icons::{UiIcon, ui_icon};
use crate::state::{
    AppRuntime, Message, PdfAnnotKind, PdfAnnotZone, PdfInspectorTab, PdfMessage,
};
use crate::theme::{Palette, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::ui::{paper_input_style, paper_pick_list, truncate_display_units};
use crate::views::{mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Border, Color, Element, Length};

use super::chip_btn;

pub(super) fn view_inspector<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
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
            let color_swatch = |hex: Option<&'static str>, swatch: Color| {
                let active = pdf.annot_color.as_deref() == hex;
                button(
                    container(space().width(Length::Fixed(13.0)).height(Length::Fixed(13.0)))
                        .style(move |_| {
                            flat_surface(swatch, 999.0.into()).border(Border {
                                color: if active {
                                    brand
                                } else {
                                    rgba(p.ink_4).scale_alpha(0.45)
                                },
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
                .on_press(Message::Pdf(SetAnnotColor(hex.map(str::to_owned))))
            };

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
                row![
                    text("颜色")
                        .size(10.5)
                        .color(ink3)
                        .shaping(text::Shaping::Advanced),
                    color_swatch(None, Color::from_rgb8(250, 204, 21)),
                    color_swatch(Some("#4ADE80"), Color::from_rgb8(74, 222, 128)),
                    color_swatch(Some("#60A5FA"), Color::from_rgb8(96, 165, 250)),
                    color_swatch(Some("#F472B6"), Color::from_rgb8(244, 114, 182)),
                    color_swatch(Some("#EF4444"), Color::from_rgb8(239, 68, 68)),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            ]
            .spacing(7);

            if pdf.annot_kind == PdfAnnotKind::TextNote {
                annot_body = annot_body.push(
                    text_input("输入 ASCII 批注印章文字…", &pdf.annot_text)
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

            let stamps = column![
                row![
                    chip_btn("APPROVED", false, p, Message::Pdf(ApplyPresetStamp("APPROVED"))),
                    chip_btn("DRAFT", false, p, Message::Pdf(ApplyPresetStamp("DRAFT"))),
                ]
                .spacing(6),
                row![
                    chip_btn("REVIEWED", false, p, Message::Pdf(ApplyPresetStamp("REVIEWED"))),
                    chip_btn("CONFIDENTIAL", false, p, Message::Pdf(ApplyPresetStamp("CONFIDENTIAL"))),
                ]
                .spacing(6),
            ]
            .spacing(6);
            content = content.push(card("快捷审阅印章", stamps.into()));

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
                    text("暂无阅读笔记（随「转 MD」一起导出）")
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
            let total_hits = pdf.search_hits.len();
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
                row![
                    text(if total_hits == 0 {
                        "0 处匹配".to_owned()
                    } else {
                        format!(
                            "当前 {} / {} 处",
                            pdf.search_active_index.min(total_hits - 1) + 1,
                            total_hits
                        )
                    })
                    .size(10.5)
                    .font(mono_font())
                    .color(if total_hits > 0 { brand_deep } else { ink3 }),
                    space::horizontal(),
                    chip_btn("上一处", false, p, Message::Pdf(SearchStep(-1))),
                    chip_btn("下一处", false, p, Message::Pdf(SearchStep(1))),
                ]
                .spacing(4)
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
                for (hi, hit) in pdf.search_hits.iter().enumerate() {
                    let target = hit.page as usize;
                    let active = hi == pdf.search_active_index;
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
                        .style(flat_button(
                            if active { p.brand_soft } else { p.bg_tint_solid },
                            p.bg_tint_hover,
                            ink1,
                            8.0.into(),
                        ))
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

            let wm_pn_box = column![
                text("斜向水印文字（ASCII）")
                    .size(10.5)
                    .color(ink3)
                    .shaping(text::Shaping::Advanced),
                row![
                    text_input("CONFIDENTIAL", &pdf.watermark_text)
                        .size(11.5)
                        .padding([5, 8])
                        .style(paper_input_style(p))
                        .on_input(|s| Message::Pdf(WatermarkTextChanged(s)))
                        .on_submit(Message::Pdf(ApplyWatermark)),
                    chip_btn("加水印", true, p, Message::Pdf(ApplyWatermark)),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                text("页码前缀（自动加盖 1 / N）")
                    .size(10.5)
                    .color(ink3)
                    .shaping(text::Shaping::Advanced),
                row![
                    text_input("Page ", &pdf.page_num_prefix)
                        .size(11.5)
                        .padding([5, 8])
                        .style(paper_input_style(p))
                        .on_input(|s| Message::Pdf(PageNumPrefixChanged(s)))
                        .on_submit(Message::Pdf(ApplyPageNumbers)),
                    chip_btn("加页码", true, p, Message::Pdf(ApplyPageNumbers)),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            ]
            .spacing(6);
            content = content.push(card("水印与页码", wm_pn_box.into()));

            let meta_box = column![
                text("文档标题")
                    .size(10.5)
                    .color(ink3)
                    .shaping(text::Shaping::Advanced),
                text_input("标题…", &pdf.meta_title_draft)
                    .size(11.5)
                    .padding([5, 8])
                    .style(paper_input_style(p))
                    .on_input(|s| Message::Pdf(MetaTitleChanged(s))),
                text("作者")
                    .size(10.5)
                    .color(ink3)
                    .shaping(text::Shaping::Advanced),
                text_input("作者…", &pdf.meta_author_draft)
                    .size(11.5)
                    .padding([5, 8])
                    .style(paper_input_style(p))
                    .on_input(|s| Message::Pdf(MetaAuthorChanged(s))),
                button(
                    text("写入 PDF 元数据")
                        .size(11.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .width(Length::Fill)
                .padding([5, 10])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 8.0.into()))
                .on_press(Message::Pdf(ApplyMetadata)),
            ]
            .spacing(6);
            content = content.push(card("文档元数据", meta_box.into()));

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
    .width(Length::Fixed(276.0))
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
