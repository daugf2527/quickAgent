//! Excel Studio 2-row Ribbon, editable Name-Box Formula Bar, Find & Replace Bar, and Sheet/Stats Footer.

use crate::icons::{UiIcon, ui_icon};
use crate::state::{AppRuntime, ExcelMessage, ExcelNumberFormat, Message};
use crate::theme::{Palette, flat_button, flat_surface, rgba};
use crate::views::ui::{paper_input_style, paper_pick_list, truncate_display_units};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use excel_editor_engine::model::Coord;
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Border, Color, Element, Length};

use super::{chip_btn, format_metric};

pub(super) fn view_ribbon<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use ExcelMessage::*;
    let ex = &app.excel_studio;
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);

    let cell = ex.selected_cell();
    let is_bold = cell.is_some_and(|c| c.style.bold);
    let is_italic = cell.is_some_and(|c| c.style.italic);
    let cur_align = cell.and_then(|c| c.style.align.as_deref());
    let cur_fmt = ExcelNumberFormat::from_code(cell.and_then(|c| c.style.number_format.as_deref()));
    let cur_color = cell.and_then(|c| c.style.color.as_deref());
    let cur_fill = cell.and_then(|c| c.style.fill.as_deref());
    let is_frozen = ex.current_sheet().is_some_and(|s| s.frozen);
    let is_merged = ex.is_selection_merged();
    let multi_row_sel = ex.selection_range().end.row > ex.selection_range().start.row;

    let sep = || {
        container(space().width(Length::Fixed(1.0)).height(Length::Fixed(16.0)))
            .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.32), 1.0.into()))
    };

    let swatch_btn = |hex: Option<&'static str>, swatch: Color, is_fill: bool| {
        let active = if is_fill {
            cur_fill.map(|s| s.to_ascii_uppercase()) == hex.map(|s| s.to_ascii_uppercase())
        } else {
            cur_color.map(|s| s.to_ascii_uppercase()) == hex.map(|s| s.to_ascii_uppercase())
        };
        let radius = if is_fill { 4.0 } else { 999.0 };
        let msg = if is_fill {
            Message::Excel(SetFillColor(hex.map(str::to_owned)))
        } else {
            Message::Excel(SetTextColor(hex.map(str::to_owned)))
        };
        button(
            container(space().width(Length::Fixed(12.0)).height(Length::Fixed(12.0)))
                .style(move |_| {
                    flat_surface(swatch, radius.into()).border(Border {
                        color: if active {
                            rgba(p.brand)
                        } else {
                            rgba(p.ink_4).scale_alpha(0.45)
                        },
                        width: if active { 2.0 } else { 1.0 },
                        radius: radius.into(),
                    })
                }),
        )
        .padding(3)
        .style(flat_button(
            if active { p.brand_soft } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink2,
            radius.into(),
        ))
        .on_press(msg)
    };

    let row1 = row![
        button(
            text("撤销")
                .size(11.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if ex.undo_stack.is_empty() { ink3 } else { ink2 }),
        )
        .padding([4, 8])
        .style(flat_button(p.bg_paper, p.bg_tint_hover, rgba(p.ink_1), 7.0.into()))
        .on_press_maybe((!ex.undo_stack.is_empty()).then_some(Message::Excel(Undo))),
        button(
            text("重做")
                .size(11.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if ex.redo_stack.is_empty() { ink3 } else { ink2 }),
        )
        .padding([4, 8])
        .style(flat_button(p.bg_paper, p.bg_tint_hover, rgba(p.ink_1), 7.0.into()))
        .on_press_maybe((!ex.redo_stack.is_empty()).then_some(Message::Excel(Redo))),
        chip_btn("复制选区", false, p, Message::Excel(CopySelectionTsv)),
        chip_btn("清除格式", false, p, Message::Excel(ClearFormatting)),
        sep(),
        chip_btn("B", is_bold, p, Message::Excel(ToggleBold)),
        chip_btn("I", is_italic, p, Message::Excel(ToggleItalic)),
        chip_btn("左", cur_align == Some("left"), p, Message::Excel(SetAlign(Some("left".into())))),
        chip_btn("中", cur_align == Some("center"), p, Message::Excel(SetAlign(Some("center".into())))),
        chip_btn("右", cur_align == Some("right"), p, Message::Excel(SetAlign(Some("right".into())))),
        paper_pick_list(
            &ExcelNumberFormat::ALL[..],
            Some(cur_fmt),
            |fmt| Message::Excel(SetNumberFormat(fmt)),
            p,
        )
        .width(Length::Fixed(92.0)),
        sep(),
        text("字色").size(10.5).color(ink3).shaping(text::Shaping::Advanced),
        swatch_btn(None, rgba(p.ink_1), false),
        swatch_btn(Some("#164536"), Color::from_rgb8(22, 69, 54), false),
        swatch_btn(Some("#1D4ED8"), Color::from_rgb8(29, 78, 216), false),
        swatch_btn(Some("#DC2626"), Color::from_rgb8(220, 38, 38), false),
        swatch_btn(Some("#FFFFFF"), Color::WHITE, false),
        sep(),
        text("填充").size(10.5).color(ink3).shaping(text::Shaping::Advanced),
        swatch_btn(None, p.bg_paper, true),
        swatch_btn(Some("#DAEFE5"), Color::from_rgb8(218, 239, 229), true),
        swatch_btn(Some("#DBEAFE"), Color::from_rgb8(219, 234, 254), true),
        swatch_btn(Some("#FEF3C7"), Color::from_rgb8(254, 243, 199), true),
        swatch_btn(Some("#FEE2E2"), Color::from_rgb8(254, 226, 226), true),
        swatch_btn(Some("#137351"), Color::from_rgb8(19, 115, 81), true),
    ]
    .spacing(4)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let row2 = row![
        chip_btn(
            if is_merged { "取消合并" } else { "合并单元格" },
            is_merged,
            p,
            Message::Excel(ToggleMerge),
        ),
        chip_btn("向下填充", multi_row_sel, p, Message::Excel(FillDown)),
        sep(),
        chip_btn("+ 行", false, p, Message::Excel(InsertRow)),
        chip_btn("- 行", false, p, Message::Excel(DeleteRow)),
        chip_btn("+ 列", false, p, Message::Excel(InsertCol)),
        chip_btn("- 列", false, p, Message::Excel(DeleteCol)),
        sep(),
        chip_btn("列宽 −", false, p, Message::Excel(AdjustColWidth(-3.0))),
        chip_btn("列宽 +", false, p, Message::Excel(AdjustColWidth(3.0))),
        chip_btn("自适应列宽", false, p, Message::Excel(AutoFitColumns)),
        sep(),
        chip_btn("冻结首行", is_frozen, p, Message::Excel(ToggleFreezeFirstRow)),
        chip_btn("升序 ↑", false, p, Message::Excel(SortColumn(true))),
        chip_btn("降序 ↓", false, p, Message::Excel(SortColumn(false))),
    ]
    .spacing(4)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    container(column![row1.wrap(), row2.wrap()].spacing(5).width(Length::Fill))
        .padding([6, 10])
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into()))
        .into()
}

pub(super) fn view_formula_bar<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use ExcelMessage::*;
    let ex = &app.excel_studio;
    let brand_deep = rgba(p.brand_deep);
    let ink2 = rgba(p.ink_2);

    container(
        row![
            text_input("A1:D10", &ex.name_box_input)
                .font(bold_font())
                .size(12.0)
                .padding([5, 8])
                .width(Length::Fixed(86.0))
                .style(paper_input_style(p))
                .on_input(|s| Message::Excel(NameBoxChanged(s)))
                .on_submit(Message::Excel(CommitNameBox)),
            text("fx")
                .size(13.0)
                .font(bold_font())
                .color(rgba(p.ink_3)),
            text_input(
                "输入数值、文本或公式（如 =SUM(D4:D12)）按 Enter 应用…",
                &ex.formula_input,
            )
            .font(mono_font())
            .size(12.5)
            .padding([6, 10])
            .width(Length::Fill)
            .style(paper_input_style(p))
            .on_input(|s| Message::Excel(FormulaInputChanged(s)))
            .on_submit(Message::Excel(CommitFormula)),
            button(
                text("应用")
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            )
            .padding([5, 11])
            .style(flat_button(rgba(p.brand), brand_deep, p.brand_ink, 7.0.into()))
            .on_press(Message::Excel(CommitFormula)),
            button(
                text("清空")
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([5, 9])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, rgba(p.ink_1), 7.0.into()))
            .on_press(Message::Excel(ClearCell)),
            chip_btn("=SUM", false, p, Message::Excel(InsertQuickFormula("SUM"))),
            chip_btn("=AVG", false, p, Message::Excel(InsertQuickFormula("AVERAGE"))),
            chip_btn("=CNT", false, p, Message::Excel(InsertQuickFormula("COUNT"))),
            chip_btn("=MAX", false, p, Message::Excel(InsertQuickFormula("MAX"))),
            chip_btn("=MIN", false, p, Message::Excel(InsertQuickFormula("MIN"))),
        ]
        .spacing(5)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding([6, 10])
    .width(Length::Fill)
    .style(move |_| {
        flat_surface(p.bg_paper, 10.0.into()).border(Border {
            color: rgba(p.ink_4).scale_alpha(0.26),
            width: 1.0,
            radius: 10.0.into(),
        })
    })
    .into()
}

pub(super) fn view_find_bar<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use ExcelMessage::*;
    let ex = &app.excel_studio;
    let hits = ex.find_matches();
    let total = hits.len();
    let ink2 = rgba(p.ink_2);
    let brand_deep = rgba(p.brand_deep);

    let badge = if ex.find_query.is_empty() {
        "0 处".to_owned()
    } else if total == 0 {
        "0 / 0".to_owned()
    } else {
        format!("{} / {}", ex.find_active_index.min(total - 1) + 1, total)
    };

    container(
        row![
            text("查找")
                .size(11.5)
                .font(semibold_font())
                .color(ink2)
                .shaping(text::Shaping::Advanced),
            text_input("输入关键词或公式…", &ex.find_query)
                .size(12.0)
                .padding([5, 9])
                .width(Length::Fixed(160.0))
                .style(paper_input_style(p))
                .on_input(|s| Message::Excel(FindQueryChanged(s)))
                .on_submit(Message::Excel(FindStep(1))),
            container(
                text(badge)
                    .size(10.5)
                    .font(mono_font())
                    .color(if total > 0 { brand_deep } else { rgba(p.ink_3) }),
            )
            .padding([3, 8])
            .style(move |_| {
                flat_surface(
                    if total > 0 { p.brand_soft } else { p.bg_paper },
                    999.0.into(),
                )
            }),
            chip_btn("上一个", false, p, Message::Excel(FindStep(-1))),
            chip_btn("下一个", false, p, Message::Excel(FindStep(1))),
            text("替换为")
                .size(11.5)
                .font(semibold_font())
                .color(ink2)
                .shaping(text::Shaping::Advanced),
            text_input("替换内容…", &ex.replace_text)
                .size(12.0)
                .padding([5, 9])
                .width(Length::Fixed(150.0))
                .style(paper_input_style(p))
                .on_input(|s| Message::Excel(ReplaceTextChanged(s)))
                .on_submit(Message::Excel(ReplaceCurrent)),
            chip_btn("区分大小写", ex.find_case_sensitive, p, Message::Excel(ToggleCaseSensitive)),
            button(
                text("替换当前")
                    .size(11.0)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([5, 9])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, rgba(p.ink_1), 7.0.into()))
            .on_press_maybe((total > 0).then_some(Message::Excel(ReplaceCurrent))),
            button(
                text("全部替换")
                    .size(11.0)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            )
            .padding([5, 10])
            .style(flat_button(rgba(p.brand), brand_deep, p.brand_ink, 7.0.into()))
            .on_press_maybe((!ex.find_query.is_empty()).then_some(Message::Excel(RunReplaceAll))),
            space::horizontal(),
            button(ui_icon(UiIcon::Close, 13.0, rgba(p.ink_3)))
                .padding(5)
                .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, rgba(p.ink_1), 6.0.into()))
                .on_press(Message::Excel(ToggleFindBar)),
        ]
        .spacing(6)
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

pub(super) fn view_sheet_footer<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use ExcelMessage::*;
    let ex = &app.excel_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let mut tabs = row![].spacing(4).align_y(Alignment::Center);
    for (idx, s) in ex.workbook.sheets.iter().enumerate() {
        let active = idx == ex.active_sheet;
        tabs = tabs.push(
            button(
                text(truncate_display_units(&s.name, 16))
                    .size(11.5)
                    .font(if active { semibold_font() } else { ui_font() })
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if active { brand_deep } else { ink2 }),
            )
            .padding([5, 11])
            .style(flat_button(
                if active { p.brand_soft } else { p.bg_paper },
                p.bg_tint_hover,
                ink1,
                8.0.into(),
            ))
            .on_press(Message::Excel(SelectSheet(idx))),
        );
    }
    tabs = tabs.push(chip_btn("+ 工作表", false, p, Message::Excel(AddSheet)));

    if ex.renaming_sheet {
        tabs = tabs.push(
            text_input("新名称…", &ex.rename_sheet_draft)
                .size(11.5)
                .padding([4, 8])
                .width(Length::Fixed(120.0))
                .style(paper_input_style(p))
                .on_input(|s| Message::Excel(RenameSheetDraftChanged(s)))
                .on_submit(Message::Excel(ConfirmRenameSheet)),
        );
        tabs = tabs.push(chip_btn("确定", true, p, Message::Excel(ConfirmRenameSheet)));
    } else {
        tabs = tabs.push(chip_btn("重命名", false, p, Message::Excel(ToggleRenameSheet)));
        tabs = tabs.push(chip_btn("复制表", false, p, Message::Excel(CopySheet)));
        if ex.workbook.sheets.len() > 1 {
            tabs = tabs.push(
                button(
                    text("删表")
                        .size(11.0)
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(rgba(p.coral)),
                )
                .padding([4, 8])
                .style(flat_button(p.coral_soft, p.bg_tint_hover, rgba(p.coral), 7.0.into()))
                .on_press(Message::Excel(DeleteSheet)),
            );
        }
    }

    let sel_range = ex.selection_range();
    let (count, sum, avg, min, max) = ex.selection_stats();
    let scope_label = if sel_range.size() > 1 {
        format!("选区 {}", sel_range.a1())
    } else {
        format!("{}列", Coord::column(ex.selected.col))
    };
    let stats_str = match (sum, avg, min, max) {
        (Some(s), Some(a), Some(mn), Some(mx)) if sel_range.size() > 1 => format!(
            "{scope_label} · 计数 {count} · 求和 {} · 均值 {} · 最小 {} · 最大 {}",
            format_metric(s),
            format_metric(a),
            format_metric(mn),
            format_metric(mx)
        ),
        (Some(s), Some(a), _, _) => format!(
            "{scope_label} · 计数 {count} · 求和 {} · 均值 {}",
            format_metric(s),
            format_metric(a)
        ),
        _ => format!("{scope_label} · 非空 {count} 项"),
    };

    container(
        row![
            tabs,
            space::horizontal(),
            container(
                text(stats_str)
                    .size(11.0)
                    .font(mono_font())
                    .color(ink3)
                    .shaping(text::Shaping::Advanced),
            )
            .padding([3, 10])
            .style(move |_| flat_surface(p.bg_paper, 999.0.into())),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding(iced::Padding {
        top: 6.0,
        right: if app.code_chat.open { 10.0 } else { 68.0 },
        bottom: 6.0,
        left: 10.0,
    })
    .width(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into()))
    .into()
}
