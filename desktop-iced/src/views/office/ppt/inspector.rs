//! Right inspector panel for PPT Studio (Element properties / Table editor / Slide layouts, themes, footer & notes).

use super::{canvas::rgb, chip_btn, paper_editor_style};
use crate::state::{
    AlignOnSlide, AppRuntime, Message, PPT_BG_SWATCHES, PPT_FILL_SWATCHES, PPT_INK_SWATCHES,
    PPT_STROKE_SWATCHES, PptInspectorTab, PptLayout, PptMessage, PptTheme, PptVAlign, PptVisual,
    ZOrderOp,
};
use crate::theme::{Palette, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::ui::{paper_input_style, truncate_display_units};
use crate::views::{mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, space, text, text_editor, text_input};
use iced::{Alignment, Border, Color, Element, Length, Padding};

fn color_swatch_btn<'a>(
    label: &'static str,
    hex: Option<u32>,
    active: bool,
    p: Palette,
    msg: Message,
) -> Element<'a, Message> {
    let dot = container(space::horizontal())
        .width(Length::Fixed(11.0))
        .height(Length::Fixed(11.0))
        .style(move |_| {
            let bg = hex.map(rgb).unwrap_or(Color::TRANSPARENT);
            flat_surface(bg, 4.0.into()).border(Border {
                color: rgba(p.ink_3).scale_alpha(0.45),
                width: 1.0,
                radius: 4.0.into(),
            })
        });
    button(
        row![
            dot,
            text(label)
                .size(10.5)
                .shaping(text::Shaping::Advanced)
                .color(if active {
                    rgba(p.brand_deep)
                } else {
                    rgba(p.ink_2)
                }),
        ]
        .spacing(4)
        .align_y(Alignment::Center),
    )
    .padding([4, 6])
    .style(flat_button(
        if active { p.brand_soft } else { p.bg_tint_solid },
        p.bg_tint_hover,
        rgba(p.ink_1),
        7.0.into(),
    ))
    .on_press(msg)
    .into()
}

pub(super) fn view_inspector<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use PptMessage::*;
    let ppt = &app.ppt_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);

    let tab_btn = |tab: PptInspectorTab, label: &'static str| {
        let active = ppt.inspector_tab == tab;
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
            if active {
                p.bg_paper
            } else {
                Color::TRANSPARENT
            },
            p.bg_tint_hover,
            ink1,
            7.0.into(),
        ))
        .on_press(Message::Ppt(SelectInspectorTab(tab)))
    };

    let tabs = row![
        tab_btn(PptInspectorTab::Element, "元素属性"),
        tab_btn(PptInspectorTab::Slide, "版式与主题"),
    ]
    .spacing(4);

    let card = |content: Element<'a, Message>| {
        container(content)
            .width(Length::Fill)
            .padding([9, 10])
            .style(move |_| {
                flat_surface(p.bg_paper, 10.0.into()).border(Border {
                    color: rgba(p.ink_4).scale_alpha(0.20),
                    width: 1.0,
                    radius: 10.0.into(),
                })
            })
    };

    let content: Element<'a, Message> = match ppt.inspector_tab {
        PptInspectorTab::Element => {
            if let Some(shape) = ppt.selected_shape() {
                let geom_info = format!(
                    "X {:.0}% · Y {:.0}% · 宽 {:.0}% · 高 {:.0}%",
                    shape.xywh[0] * 100.0,
                    shape.xywh[1] * 100.0,
                    shape.xywh[2] * 100.0,
                    shape.xywh[3] * 100.0,
                );

                let top_card: Element<'a, Message> =
                    if let PptVisual::Table { rows, header_fill } = &shape.visual {
                        let (sel_r, sel_c) = ppt.selected_table_cell.unwrap_or((0, 0));
                        let mut grid = column![].spacing(3).width(Length::Fill);
                        for (ri, r) in rows.iter().enumerate().take(6) {
                            let mut r_row = row![].spacing(3).width(Length::Fill);
                            for (ci, val) in r.iter().enumerate().take(5) {
                                let active = ri == sel_r && ci == sel_c;
                                let label = truncate_display_units(
                                    if val.trim().is_empty() { "·" } else { val.as_str() },
                                    6,
                                );
                                r_row = r_row.push(
                                    button(
                                        text(label)
                                            .size(10.0)
                                            .font(if ri == 0 || active {
                                                semibold_font()
                                            } else {
                                                ui_font()
                                            })
                                            .wrapping(text::Wrapping::None)
                                            .shaping(text::Shaping::Advanced)
                                            .color(if active { rgba(p.brand_deep) } else { ink2 }),
                                    )
                                    .width(Length::Fill)
                                    .padding([4, 4])
                                    .style(flat_button(
                                        if active { p.brand_soft } else { p.bg_tint_solid },
                                        p.bg_tint_hover,
                                        ink1,
                                        5.0.into(),
                                    ))
                                    .on_press(Message::Ppt(SelectTableCell(ri, ci))),
                                );
                            }
                            grid = grid.push(r_row);
                        }
                        let hdr_swatches = row![
                            color_swatch_btn(
                                "翠绿",
                                Some(0x087164),
                                *header_fill == 0x087164,
                                p,
                                Message::Ppt(TableHeaderFill(0x087164))
                            ),
                            color_swatch_btn(
                                "深蓝",
                                Some(0x1d4ed8),
                                *header_fill == 0x1d4ed8,
                                p,
                                Message::Ppt(TableHeaderFill(0x1d4ed8))
                            ),
                            color_swatch_btn(
                                "墨黑",
                                Some(0x172f47),
                                *header_fill == 0x172f47,
                                p,
                                Message::Ppt(TableHeaderFill(0x172f47))
                            ),
                        ]
                        .spacing(4);

                        card(
                            column![
                                row![
                                    text(format!(
                                        "表格编辑 · {}×{}",
                                        rows.len(),
                                        rows.first().map(Vec::len).unwrap_or(0)
                                    ))
                                    .size(11.5)
                                    .font(semibold_font())
                                    .color(ink1),
                                    space::horizontal(),
                                    text(format!("R{}C{}", sel_r + 1, sel_c + 1))
                                        .size(10.5)
                                        .font(mono_font())
                                        .color(ink3),
                                ]
                                .align_y(Alignment::Center),
                                grid,
                                text_input("编辑选中单元格内容…", &ppt.table_cell_draft)
                                    .size(11.5)
                                    .padding([5, 8])
                                    .style(paper_input_style(p))
                                    .on_input(|v| Message::Ppt(TableCellDraftChanged(v))),
                                row![
                                    chip_btn("+ 行", false, p, Message::Ppt(TableAddRow)),
                                    chip_btn("+ 列", false, p, Message::Ppt(TableAddCol)),
                                    chip_btn("删当前行", false, p, Message::Ppt(TableDeleteRow)),
                                ]
                                .spacing(4),
                                text("表头配色").size(10.5).color(ink3),
                                hdr_swatches,
                            ]
                            .spacing(6)
                            .into(),
                        )
                        .into()
                    } else {
                        card(
                            column![
                                row![
                                    text(format!(
                                        "文本内容 · {}",
                                        truncate_display_units(&shape.name, 12)
                                    ))
                                    .size(11.5)
                                    .font(semibold_font())
                                    .color(ink1),
                                    space::horizontal(),
                                    text(format!("{:.0} pt", shape.size))
                                        .size(10.5)
                                        .font(mono_font())
                                        .color(ink3),
                                ]
                                .align_y(Alignment::Center),
                                text_editor(&ppt.shape_editor)
                                    .size(12.0)
                                    .padding(8)
                                    .height(Length::Fixed(84.0))
                                    .placeholder("输入该元素的文字内容…")
                                    .style(paper_editor_style(p))
                                    .on_action(|a| Message::Ppt(ShapeTextAction(a))),
                                row![
                                    chip_btn("I 斜体", shape.italic, p, Message::Ppt(ToggleItalic)),
                                    chip_btn("U 下划线", shape.underline, p, Message::Ppt(ToggleUnderline)),
                                    chip_btn(
                                        "顶",
                                        shape.valign == PptVAlign::Top,
                                        p,
                                        Message::Ppt(SetVAlign(PptVAlign::Top))
                                    ),
                                    chip_btn(
                                        "中",
                                        shape.valign == PptVAlign::Middle,
                                        p,
                                        Message::Ppt(SetVAlign(PptVAlign::Middle))
                                    ),
                                    chip_btn(
                                        "底",
                                        shape.valign == PptVAlign::Bottom,
                                        p,
                                        Message::Ppt(SetVAlign(PptVAlign::Bottom))
                                    ),
                                ]
                                .spacing(4),
                            ]
                            .spacing(6)
                            .into(),
                        )
                        .into()
                    };

                let mut ink_row1 = row![].spacing(4);
                let mut ink_row2 = row![].spacing(4);
                for (idx, &(lbl, hex)) in PPT_INK_SWATCHES.iter().enumerate() {
                    let btn = color_swatch_btn(
                        lbl,
                        Some(hex),
                        shape.fg == hex,
                        p,
                        Message::Ppt(SetTextColor(hex)),
                    );
                    if idx < 3 {
                        ink_row1 = ink_row1.push(btn);
                    } else {
                        ink_row2 = ink_row2.push(btn);
                    }
                }

                let mut fill_row1 = row![].spacing(4);
                let mut fill_row2 = row![].spacing(4);
                for (idx, &(lbl, hex)) in PPT_FILL_SWATCHES.iter().enumerate() {
                    let btn = color_swatch_btn(
                        lbl,
                        hex,
                        shape.fill == hex,
                        p,
                        Message::Ppt(SetFillColor(hex)),
                    );
                    if idx < 3 {
                        fill_row1 = fill_row1.push(btn);
                    } else {
                        fill_row2 = fill_row2.push(btn);
                    }
                }

                let mut stroke_row1 = row![].spacing(4);
                let mut stroke_row2 = row![].spacing(4);
                for (idx, &(lbl, hex)) in PPT_STROKE_SWATCHES.iter().enumerate() {
                    let btn = color_swatch_btn(
                        lbl,
                        hex,
                        shape.stroke == hex,
                        p,
                        Message::Ppt(SetStrokeColor(hex)),
                    );
                    if idx < 3 {
                        stroke_row1 = stroke_row1.push(btn);
                    } else {
                        stroke_row2 = stroke_row2.push(btn);
                    }
                }

                let style_card = card(
                    column![
                        text("文字颜色").size(11.0).font(semibold_font()).color(ink2),
                        ink_row1,
                        ink_row2,
                        text("图形填充").size(11.0).font(semibold_font()).color(ink2),
                        fill_row1,
                        fill_row2,
                        text("边框描边").size(11.0).font(semibold_font()).color(ink2),
                        stroke_row1,
                        stroke_row2,
                    ]
                    .spacing(5)
                    .into(),
                );

                let arrange_card = card(
                    column![
                        text("对齐与图层").size(11.0).font(semibold_font()).color(ink2),
                        row![
                            chip_btn("左齐", false, p, Message::Ppt(AlignShape(AlignOnSlide::Left))),
                            chip_btn("水平居中", false, p, Message::Ppt(AlignShape(AlignOnSlide::CenterH))),
                            chip_btn("右齐", false, p, Message::Ppt(AlignShape(AlignOnSlide::Right))),
                        ]
                        .spacing(4),
                        row![
                            chip_btn("顶齐", false, p, Message::Ppt(AlignShape(AlignOnSlide::Top))),
                            chip_btn("垂直居中", false, p, Message::Ppt(AlignShape(AlignOnSlide::CenterV))),
                            chip_btn("底齐", false, p, Message::Ppt(AlignShape(AlignOnSlide::Bottom))),
                        ]
                        .spacing(4),
                        row![
                            chip_btn("置顶", false, p, Message::Ppt(ReorderShape(ZOrderOp::BringToFront))),
                            chip_btn("上移", false, p, Message::Ppt(ReorderShape(ZOrderOp::BringForward))),
                            chip_btn("下移", false, p, Message::Ppt(ReorderShape(ZOrderOp::SendBackward))),
                            chip_btn("置底", false, p, Message::Ppt(ReorderShape(ZOrderOp::SendToBack))),
                        ]
                        .spacing(4),
                        text(geom_info).size(10.0).font(mono_font()).color(ink3),
                        row![
                            chip_btn("←", false, p, Message::Ppt(NudgeShape { dx: -0.02, dy: 0.0 })),
                            chip_btn("→", false, p, Message::Ppt(NudgeShape { dx: 0.02, dy: 0.0 })),
                            chip_btn("↑", false, p, Message::Ppt(NudgeShape { dx: 0.0, dy: -0.02 })),
                            chip_btn("↓", false, p, Message::Ppt(NudgeShape { dx: 0.0, dy: 0.02 })),
                            chip_btn("宽+", false, p, Message::Ppt(ResizeShape { dw: 0.04, dh: 0.0 })),
                            chip_btn("高+", false, p, Message::Ppt(ResizeShape { dw: 0.0, dh: 0.04 })),
                        ]
                        .spacing(3),
                        row![
                            chip_btn("复制元素", false, p, Message::Ppt(DuplicateSelectedShape)),
                            space::horizontal(),
                            button(
                                text("删除元素")
                                    .size(11.0)
                                    .shaping(text::Shaping::Advanced)
                                    .color(rgba(p.coral)),
                            )
                            .padding([4, 10])
                            .style(flat_button(
                                p.coral_soft,
                                rgba(p.coral).scale_alpha(0.18),
                                rgba(p.coral),
                                7.0.into(),
                            ))
                            .on_press(Message::Ppt(DeleteSelectedShape)),
                        ]
                        .align_y(Alignment::Center),
                    ]
                    .spacing(6)
                    .into(),
                );

                column![top_card, style_card, arrange_card]
                    .spacing(8)
                    .padding(Padding {
                        top: 0.0,
                        right: 0.0,
                        bottom: 68.0,
                        left: 0.0,
                    })
                    .into()
            } else {
                card(
                    column![
                        text("未选中画布元素")
                            .size(12.0)
                            .font(semibold_font())
                            .color(ink1),
                        text("点击 16:9 画布中的标题、卡片、表格或图片，即可编辑样式、层级与对齐。")
                            .size(11.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                        row![
                            chip_btn("+ 文本框", false, p, Message::Ppt(AddTextBox)),
                            chip_btn("+ 圆角卡", false, p, Message::Ppt(AddRoundCard)),
                            chip_btn("+ 表格", false, p, Message::Ppt(AddTable)),
                        ]
                        .spacing(4),
                    ]
                    .spacing(8)
                    .into(),
                )
                .into()
            }
        }
        PptInspectorTab::Slide => {
            // 7 Layouts quick insert
            let mut layout_r1 = row![].spacing(4);
            let mut layout_r2 = row![].spacing(4);
            let mut layout_r3 = row![].spacing(4);
            for (idx, layout) in PptLayout::ALL.into_iter().enumerate() {
                let btn = chip_btn(
                    format!("+ {}", layout.label()),
                    false,
                    p,
                    Message::Ppt(AddSlideWithLayout(layout)),
                );
                if idx < 3 {
                    layout_r1 = layout_r1.push(btn);
                } else if idx < 5 {
                    layout_r2 = layout_r2.push(btn);
                } else {
                    layout_r3 = layout_r3.push(btn);
                }
            }
            let layout_card = card(
                column![
                    text("按版式新建幻灯片")
                        .size(11.5)
                        .font(semibold_font())
                        .color(ink1),
                    layout_r1,
                    layout_r2,
                    layout_r3,
                ]
                .spacing(5)
                .into(),
            );

            // 4 Cohesive Themes
            let theme_row1 = row![
                chip_btn(
                    PptTheme::PurePaper.label(),
                    false,
                    p,
                    Message::Ppt(ApplyTheme(PptTheme::PurePaper))
                ),
                chip_btn(
                    PptTheme::BusinessBlue.label(),
                    false,
                    p,
                    Message::Ppt(ApplyTheme(PptTheme::BusinessBlue))
                ),
            ]
            .spacing(5);
            let theme_row2 = row![
                chip_btn(
                    PptTheme::WarmSand.label(),
                    false,
                    p,
                    Message::Ppt(ApplyTheme(PptTheme::WarmSand))
                ),
                chip_btn(
                    PptTheme::MidnightTech.label(),
                    false,
                    p,
                    Message::Ppt(ApplyTheme(PptTheme::MidnightTech))
                ),
            ]
            .spacing(5);
            let theme_card = card(
                column![
                    text("一键切换整套主题")
                        .size(11.5)
                        .font(semibold_font())
                        .color(ink1),
                    theme_row1,
                    theme_row2,
                ]
                .spacing(5)
                .into(),
            );

            let cur_bg = ppt.active_slide().map(|s| s.background).unwrap_or(0xffffff);
            let mut bg_row1 = row![].spacing(4);
            let mut bg_row2 = row![].spacing(4);
            for (idx, &(lbl, hex)) in PPT_BG_SWATCHES.iter().enumerate() {
                let btn = color_swatch_btn(
                    lbl,
                    Some(hex),
                    cur_bg == hex,
                    p,
                    Message::Ppt(SetSlideBackground(hex)),
                );
                if idx < 3 {
                    bg_row1 = bg_row1.push(btn);
                } else {
                    bg_row2 = bg_row2.push(btn);
                }
            }

            let bg_card = card(
                column![
                    text("当前页背景底色")
                        .size(11.5)
                        .font(semibold_font())
                        .color(ink1),
                    bg_row1,
                    bg_row2,
                ]
                .spacing(5)
                .into(),
            );

            let footer_card = card(
                column![
                    text("统一页脚与页码")
                        .size(11.5)
                        .font(semibold_font())
                        .color(ink1),
                    text_input("页脚文案（如 公司机密 · 2026）", &ppt.footer_draft)
                        .size(11.0)
                        .padding([5, 8])
                        .style(paper_input_style(p))
                        .on_input(|v| Message::Ppt(FooterTextChanged(v))),
                    row![
                        chip_btn(
                            if ppt.deck.show_slide_numbers {
                                "页码：开"
                            } else {
                                "页码：关"
                            },
                            ppt.deck.show_slide_numbers,
                            p,
                            Message::Ppt(ToggleSlideNumbers),
                        ),
                        chip_btn("应用全部页", true, p, Message::Ppt(ApplyFooterNumbers)),
                    ]
                    .spacing(5),
                ]
                .spacing(6)
                .into(),
            );

            let notes_card = card(
                column![
                    text("演讲者备注")
                        .size(11.5)
                        .font(semibold_font())
                        .color(ink1),
                    text_editor(&ppt.notes_editor)
                        .size(12.0)
                        .padding(8)
                        .height(Length::Fixed(108.0))
                        .placeholder("写下本页讲解思路与关键数据提示…")
                        .style(paper_editor_style(p))
                        .on_action(|a| Message::Ppt(NotesAction(a))),
                ]
                .spacing(6)
                .into(),
            );

            column![layout_card, theme_card, bg_card, footer_card, notes_card]
                .spacing(8)
                .padding(Padding {
                    top: 0.0,
                    right: 0.0,
                    bottom: 68.0,
                    left: 0.0,
                })
                .into()
        }
    };

    container(
        column![tabs, paper_scroll(content, p).height(Length::Fill)]
            .spacing(8)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fixed(276.0))
    .height(Length::Fill)
    .padding(Padding {
        top: 10.0,
        right: 10.0,
        bottom: 12.0,
        left: 10.0,
    })
    .style(move |_| flat_surface(p.bg_tint_solid, 0.0.into()))
    .into()
}
