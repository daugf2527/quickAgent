//! Excel Studio 4-Tab Modern Ribbon (开始 | 插入 | 数据 | 视图), Formula Bar, Find Bar, and Sheet Footer.

use crate::icons::{UiIcon, ui_icon};
use crate::state::{
    AppRuntime, ExcelMessage, ExcelNumberFormat, ExcelRibbonTab, ExcelRowDensity, Message,
};
use crate::theme::{Palette, flat_button, flat_surface, rgba};
use crate::views::ui::{paper_input_style, paper_pick_list, truncate_display_units};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use excel_editor_engine::model::Coord;
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Border, Color, Element, Length};

use super::{chip_btn, format_metric};

fn pill_group<'a>(content: Element<'a, Message>, p: Palette) -> Element<'a, Message> {
    container(content)
        .padding([2, 3])
        .style(move |_| {
            flat_surface(p.bg_tint_solid, 8.0.into()).border(Border {
                color: rgba(p.ink_4).scale_alpha(0.16),
                width: 1.0,
                radius: 8.0.into(),
            })
        })
        .into()
}

fn seg_btn<'a>(
    label: impl Into<String>,
    active: bool,
    p: Palette,
    msg: Message,
) -> Element<'a, Message> {
    let fg = if active { rgba(p.brand_deep) } else { rgba(p.ink_2) };
    let bg = if active { p.bg_paper } else { Color::TRANSPARENT };
    button(
        text(label.into())
            .size(11.0)
            .font(if active { semibold_font() } else { ui_font() })
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([3, 7])
    .style(move |_, status| {
        let mut st = flat_button(bg, p.bg_tint_hover, rgba(p.ink_1), 6.0.into())(
            &iced::Theme::Light,
            status,
        );
        if active {
            st.border = Border {
                color: rgba(p.brand).scale_alpha(0.35),
                width: 1.0,
                radius: 6.0.into(),
            };
        }
        st
    })
    .on_press(msg)
    .into()
}

fn sep<'a>(p: Palette) -> Element<'a, Message> {
    container(space().width(Length::Fixed(1.0)).height(Length::Fixed(16.0)))
        .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.24), 1.0.into()))
        .into()
}

pub(super) fn view_ribbon<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use ExcelMessage::*;
    let ex = &app.excel_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let mut tab_strip = row![].spacing(4).align_y(Alignment::Center).width(Length::Fill);
    for tab in ExcelRibbonTab::ALL {
        let active = ex.ribbon_tab == tab;
        let indicator = container(space().width(Length::Fixed(18.0)).height(Length::Fixed(2.0)))
            .style(move |_| {
                flat_surface(
                    if active { brand } else { Color::TRANSPARENT },
                    999.0.into(),
                )
            });
        tab_strip = tab_strip.push(
            button(
                column![
                    text(tab.label())
                        .size(11.5)
                        .font(if active { semibold_font() } else { ui_font() })
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(if active { brand_deep } else { ink2 }),
                    indicator,
                ]
                .spacing(3)
                .align_x(Alignment::Center),
            )
            .padding([3, 10])
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 7.0.into()))
            .on_press(Message::Excel(SetRibbonTab(tab))),
        );
    }

    let ai_btn = button(
        text("✦ AI 数据分析")
            .size(11.0)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(brand_deep),
    )
    .padding([3, 10])
    .style(move |_, status| {
        let mut st = flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 999.0.into())(
            &iced::Theme::Light,
            status,
        );
        st.border = Border {
            color: brand.scale_alpha(0.38),
            width: 1.0,
            radius: 999.0.into(),
        };
        st
    })
    .on_press(Message::Excel(TriggerAiAnalyze("数据分析与异常检查")));

    tab_strip = tab_strip.push(space::horizontal()).push(ai_btn);

    let body: Element<'a, Message> = match ex.ribbon_tab {
        ExcelRibbonTab::Home => view_ribbon_home(app, p),
        ExcelRibbonTab::Insert => view_ribbon_insert(app, p),
        ExcelRibbonTab::Data => view_ribbon_data(app, p),
        ExcelRibbonTab::View => view_ribbon_view(app, p),
    };

    container(
        column![
            tab_strip,
            container(space().width(Length::Fill).height(Length::Fixed(1.0)))
                .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.16), 0.0.into())),
            body,
        ]
        .spacing(6)
        .width(Length::Fill),
    )
    .padding([6, 10])
    .width(Length::Fill)
    .style(move |_| {
        flat_surface(p.bg_paper, 10.0.into()).border(Border {
            color: rgba(p.ink_4).scale_alpha(0.22),
            width: 1.0,
            radius: 10.0.into(),
        })
    })
    .into()
}

fn view_ribbon_home<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use ExcelMessage::*;
    let ex = &app.excel_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);

    let cell = ex.selected_cell();
    let is_bold = cell.is_some_and(|c| c.style.bold);
    let is_italic = cell.is_some_and(|c| c.style.italic);
    let cur_align = cell.and_then(|c| c.style.align.as_deref());
    let cur_fmt = ExcelNumberFormat::from_code(cell.and_then(|c| c.style.number_format.as_deref()));
    let cur_color = cell.and_then(|c| c.style.color.as_deref());
    let cur_fill = cell.and_then(|c| c.style.fill.as_deref());
    let is_merged = ex.is_selection_merged();
    let multi_row_sel = ex.selection_range().end.row > ex.selection_range().start.row;

    let swatch_btn = |hex: Option<&'static str>, swatch: Color, is_fill: bool| {
        let active = if is_fill {
            cur_fill.map(|s| s.to_ascii_uppercase()) == hex.map(|s| s.to_ascii_uppercase())
        } else {
            cur_color.map(|s| s.to_ascii_uppercase()) == hex.map(|s| s.to_ascii_uppercase())
        };
        let radius = if is_fill { 3.5 } else { 999.0 };
        let msg = if is_fill {
            Message::Excel(SetFillColor(hex.map(str::to_owned)))
        } else {
            Message::Excel(SetTextColor(hex.map(str::to_owned)))
        };
        button(
            container(space().width(Length::Fixed(11.0)).height(Length::Fixed(11.0)))
                .style(move |_| {
                    flat_surface(swatch, radius.into()).border(Border {
                        color: if active {
                            rgba(p.brand)
                        } else {
                            rgba(p.ink_4).scale_alpha(0.40)
                        },
                        width: if active { 2.0 } else { 1.0 },
                        radius: radius.into(),
                    })
                }),
        )
        .padding(2)
        .style(flat_button(
            if active { p.brand_soft } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink2,
            radius.into(),
        ))
        .on_press(msg)
    };

    let history_grp = pill_group(
        row![
            button(
                text("撤销")
                    .size(11.0)
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if ex.undo_stack.is_empty() { ink3 } else { ink2 }),
            )
            .padding([3, 6])
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press_maybe((!ex.undo_stack.is_empty()).then_some(Message::Excel(Undo))),
            button(
                text("重做")
                    .size(11.0)
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if ex.redo_stack.is_empty() { ink3 } else { ink2 }),
            )
            .padding([3, 6])
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press_maybe((!ex.redo_stack.is_empty()).then_some(Message::Excel(Redo))),
            seg_btn("复制", false, p, Message::Excel(CopySelectionTsv)),
            seg_btn("粘贴", false, p, Message::Excel(PasteClipboardTsv)),
            seg_btn(
                if ex.format_painter.is_some() { "✓ 格式刷" } else { "格式刷" },
                ex.format_painter.is_some(),
                p,
                Message::Excel(ToggleFormatPainter),
            ),
            seg_btn("清格式", false, p, Message::Excel(ClearFormatting)),
        ]
        .spacing(1)
        .into(),
        p,
    );

    let font_grp = pill_group(
        row![
            seg_btn("B", is_bold, p, Message::Excel(ToggleBold)),
            seg_btn("I", is_italic, p, Message::Excel(ToggleItalic)),
            seg_btn("左", cur_align == Some("left"), p, Message::Excel(SetAlign(Some("left".into())))),
            seg_btn("中", cur_align == Some("center"), p, Message::Excel(SetAlign(Some("center".into())))),
            seg_btn("右", cur_align == Some("right"), p, Message::Excel(SetAlign(Some("right".into())))),
        ]
        .spacing(1)
        .into(),
        p,
    );

    let cell_grp = pill_group(
        row![
            seg_btn(
                if is_merged { "取消合并" } else { "合并" },
                is_merged,
                p,
                Message::Excel(ToggleMerge),
            ),
            seg_btn("自动换行", ex.wrap_text, p, Message::Excel(ToggleWrapText)),
            seg_btn("向下填充", multi_row_sel, p, Message::Excel(FillDown)),
        ]
        .spacing(1)
        .into(),
        p,
    );

    let num_grp = pill_group(
        row![
            seg_btn("%", cur_fmt == ExcelNumberFormat::Percent, p, Message::Excel(SetNumberFormat(ExcelNumberFormat::Percent))),
            seg_btn(",", cur_fmt == ExcelNumberFormat::IntegerGrouped, p, Message::Excel(SetNumberFormat(ExcelNumberFormat::IntegerGrouped))),
            seg_btn(".0+", false, p, Message::Excel(AdjustDecimals(1))),
            seg_btn(".0−", false, p, Message::Excel(AdjustDecimals(-1))),
        ]
        .spacing(1)
        .into(),
        p,
    );

    row![
        history_grp,
        font_grp,
        paper_pick_list(
            &ExcelNumberFormat::ALL[..],
            Some(cur_fmt),
            |fmt| Message::Excel(SetNumberFormat(fmt)),
            p,
        )
        .width(Length::Fixed(84.0)),
        num_grp,
        cell_grp,
        sep(p),
        text("字色").size(10.0).color(ink3).shaping(text::Shaping::Advanced),
        swatch_btn(None, ink1, false),
        swatch_btn(Some("#164536"), Color::from_rgb8(22, 69, 54), false),
        swatch_btn(Some("#1D4ED8"), Color::from_rgb8(29, 78, 216), false),
        swatch_btn(Some("#DC2626"), Color::from_rgb8(220, 38, 38), false),
        sep(p),
        text("填充").size(10.0).color(ink3).shaping(text::Shaping::Advanced),
        swatch_btn(None, p.bg_paper, true),
        swatch_btn(Some("#DAEFE5"), Color::from_rgb8(218, 239, 229), true),
        swatch_btn(Some("#DBEAFE"), Color::from_rgb8(219, 234, 254), true),
        swatch_btn(Some("#FEF3C7"), Color::from_rgb8(254, 243, 199), true),
        swatch_btn(Some("#FEE2E2"), Color::from_rgb8(254, 226, 226), true),
    ]
    .spacing(5)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .wrap()
    .into()
}

fn view_ribbon_insert<'a>(_app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use ExcelMessage::*;
    let ink3 = rgba(p.ink_3);
    row![
        text("行列").size(10.5).color(ink3).shaping(text::Shaping::Advanced),
        pill_group(
            row![
                seg_btn("+ 插入行", false, p, Message::Excel(InsertRow)),
                seg_btn("− 删除行", false, p, Message::Excel(DeleteRow)),
                seg_btn("+ 插入列", false, p, Message::Excel(InsertCol)),
                seg_btn("− 删除列", false, p, Message::Excel(DeleteCol)),
            ]
            .spacing(2)
            .into(),
            p,
        ),
        sep(p),
        text("常用公式").size(10.5).color(ink3).shaping(text::Shaping::Advanced),
        pill_group(
            row![
                seg_btn("=SUM", false, p, Message::Excel(InsertQuickFormula("SUM"))),
                seg_btn("=AVG", false, p, Message::Excel(InsertQuickFormula("AVERAGE"))),
                seg_btn("=CNT", false, p, Message::Excel(InsertQuickFormula("COUNT"))),
                seg_btn("=MAX", false, p, Message::Excel(InsertQuickFormula("MAX"))),
                seg_btn("=MIN", false, p, Message::Excel(InsertQuickFormula("MIN"))),
            ]
            .spacing(2)
            .into(),
            p,
        ),
        sep(p),
        chip_btn("+ 新增工作表", false, p, Message::Excel(AddSheet)),
        chip_btn("复制当前表", false, p, Message::Excel(CopySheet)),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .wrap()
    .into()
}

fn view_ribbon_data<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use ExcelMessage::*;
    let ex = &app.excel_studio;
    let ink3 = rgba(p.ink_3);
    row![
        text("排序筛选").size(10.5).color(ink3).shaping(text::Shaping::Advanced),
        pill_group(
            row![
                seg_btn("升序 ↑", false, p, Message::Excel(SortColumn(true))),
                seg_btn("降序 ↓", false, p, Message::Excel(SortColumn(false))),
                seg_btn("列去重", false, p, Message::Excel(DeduplicateColumn)),
            ]
            .spacing(2)
            .into(),
            p,
        ),
        text_input("筛选当前表行…", &ex.row_filter)
            .size(11.5)
            .padding([4, 8])
            .width(Length::Fixed(140.0))
            .style(paper_input_style(p))
            .on_input(|s| Message::Excel(RowFilterChanged(s))),
        pill_group(
            row![
                seg_btn("条件色阶", ex.cond_format_heatmap, p, Message::Excel(ToggleCondHeatmap)),
                seg_btn("显示公式", ex.show_formulas, p, Message::Excel(ToggleShowFormulas)),
            ]
            .spacing(2)
            .into(),
            p,
        ),
        sep(p),
        text("导入导出").size(10.5).color(ink3).shaping(text::Shaping::Advanced),
        pill_group(
            row![
                seg_btn("导入 CSV", false, p, Message::Excel(PickImportCsv)),
                seg_btn("导出 CSV", false, p, Message::Excel(ExportCsv)),
                seg_btn("定位文件", false, p, Message::Excel(RevealFile)),
            ]
            .spacing(2)
            .into(),
            p,
        ),
        sep(p),
        chip_btn("✦ AI 自动生成汇总公式", false, p, Message::Excel(TriggerAiAnalyze("自动补全汇总与占比公式"))),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .wrap()
    .into()
}

fn view_ribbon_view<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use ExcelMessage::*;
    let ex = &app.excel_studio;
    let ink3 = rgba(p.ink_3);
    let is_frozen = ex.current_sheet().is_some_and(|s| s.frozen);
    row![
        chip_btn(
            if is_frozen { "✓ 已冻结首行" } else { "冻结首行" },
            is_frozen,
            p,
            Message::Excel(ToggleFreezeFirstRow),
        ),
        pill_group(
            row![
                seg_btn("网格线", ex.show_gridlines, p, Message::Excel(ToggleGridlines)),
                seg_btn("行列标", ex.show_headers, p, Message::Excel(ToggleHeaders)),
                seg_btn("显示公式", ex.show_formulas, p, Message::Excel(ToggleShowFormulas)),
                seg_btn("自动换行", ex.wrap_text, p, Message::Excel(ToggleWrapText)),
            ]
            .spacing(2)
            .into(),
            p,
        ),
        sep(p),
        text("列宽").size(10.5).color(ink3).shaping(text::Shaping::Advanced),
        pill_group(
            row![
                seg_btn("列宽 −", false, p, Message::Excel(AdjustColWidth(-3.0))),
                seg_btn("列宽 +", false, p, Message::Excel(AdjustColWidth(3.0))),
                seg_btn("自适应列宽", false, p, Message::Excel(AutoFitColumns)),
            ]
            .spacing(2)
            .into(),
            p,
        ),
        sep(p),
        text("行高").size(10.5).color(ink3).shaping(text::Shaping::Advanced),
        pill_group(
            row![
                seg_btn("紧凑", ex.row_density == ExcelRowDensity::Compact, p, Message::Excel(SetRowDensity(ExcelRowDensity::Compact))),
                seg_btn("标准", ex.row_density == ExcelRowDensity::Normal, p, Message::Excel(SetRowDensity(ExcelRowDensity::Normal))),
                seg_btn("宽松", ex.row_density == ExcelRowDensity::Relaxed, p, Message::Excel(SetRowDensity(ExcelRowDensity::Relaxed))),
            ]
            .spacing(2)
            .into(),
            p,
        ),
        sep(p),
        text("缩放").size(10.5).color(ink3).shaping(text::Shaping::Advanced),
        pill_group(
            row![
                seg_btn("85%", ex.zoom_pct == 85, p, Message::Excel(SetZoom(85))),
                seg_btn("100%", ex.zoom_pct == 100, p, Message::Excel(SetZoom(100))),
                seg_btn("115%", ex.zoom_pct == 115, p, Message::Excel(SetZoom(115))),
                seg_btn("130%", ex.zoom_pct == 130, p, Message::Excel(SetZoom(130))),
            ]
            .spacing(1)
            .into(),
            p,
        ),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .wrap()
    .into()
}

pub(super) fn view_formula_bar<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use ExcelMessage::*;
    let ex = &app.excel_studio;
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let ink2 = rgba(p.ink_2);

    container(
        row![
            text_input("A1:D10", &ex.name_box_input)
                .font(bold_font())
                .size(11.5)
                .padding([4, 8])
                .width(Length::Fixed(84.0))
                .style(paper_input_style(p))
                .on_input(|s| Message::Excel(NameBoxChanged(s)))
                .on_submit(Message::Excel(CommitNameBox)),
            container(
                text("fx")
                    .size(12.0)
                    .font(bold_font())
                    .color(brand_deep),
            )
            .padding([3, 7])
            .style(move |_| flat_surface(p.brand_soft, 6.0.into())),
            text_input(
                "输入数值、文本或公式（如 =SUM(D4:D12)）按 Enter 应用…",
                &ex.formula_input,
            )
            .font(mono_font())
            .size(12.0)
            .padding([5, 9])
            .width(Length::Fill)
            .style(paper_input_style(p))
            .on_input(|s| Message::Excel(FormulaInputChanged(s)))
            .on_submit(Message::Excel(CommitFormula)),
            button(
                text("应用")
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([4, 10])
            .style(move |_, status| {
                let mut st = flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 7.0.into())(
                    &iced::Theme::Light,
                    status,
                );
                st.border = Border {
                    color: brand.scale_alpha(0.32),
                    width: 1.0,
                    radius: 7.0.into(),
                };
                st
            })
            .on_press(Message::Excel(CommitFormula)),
            button(
                text("清空")
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([4, 8])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, rgba(p.ink_1), 7.0.into()))
            .on_press(Message::Excel(ClearCell)),
            pill_group(
                row![
                    seg_btn("=SUM", false, p, Message::Excel(InsertQuickFormula("SUM"))),
                    seg_btn("=AVG", false, p, Message::Excel(InsertQuickFormula("AVERAGE"))),
                    seg_btn("=CNT", false, p, Message::Excel(InsertQuickFormula("COUNT"))),
                ]
                .spacing(1)
                .into(),
                p,
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding([5, 10])
    .width(Length::Fill)
    .style(move |_| {
        flat_surface(p.bg_paper, 9.0.into()).border(Border {
            color: rgba(p.ink_4).scale_alpha(0.22),
            width: 1.0,
            radius: 9.0.into(),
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
    .padding([6, 12])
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
            .padding([4, 11])
            .style(move |_, status| {
                let mut st = flat_button(
                    if active { p.bg_paper } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink1,
                    7.0.into(),
                )(&iced::Theme::Light, status);
                if active {
                    st.border = Border {
                        color: rgba(p.brand).scale_alpha(0.38),
                        width: 1.0,
                        radius: 7.0.into(),
                    };
                }
                st
            })
            .on_press(Message::Excel(SelectSheet(idx))),
        );
    }
    tabs = tabs.push(chip_btn("+ 工作表", false, p, Message::Excel(AddSheet)));

    if ex.renaming_sheet {
        tabs = tabs.push(
            text_input("新名称…", &ex.rename_sheet_draft)
                .size(11.5)
                .padding([4, 8])
                .width(Length::Fixed(116.0))
                .style(paper_input_style(p))
                .on_input(|s| Message::Excel(RenameSheetDraftChanged(s)))
                .on_submit(Message::Excel(ConfirmRenameSheet)),
        );
        tabs = tabs.push(chip_btn("确定", true, p, Message::Excel(ConfirmRenameSheet)));
    } else {
        tabs = tabs.push(chip_btn("重命名", false, p, Message::Excel(ToggleRenameSheet)));
        if ex.workbook.sheets.len() > 1 {
            tabs = tabs.push(
                button(
                    text("删表")
                        .size(10.5)
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(rgba(p.coral)),
                )
                .padding([3, 7])
                .style(flat_button(Color::TRANSPARENT, p.coral_soft, rgba(p.coral), 6.0.into()))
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
                    .size(10.5)
                    .font(mono_font())
                    .color(ink3)
                    .shaping(text::Shaping::Advanced),
            )
            .padding([3, 10])
            .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into())),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding(iced::Padding {
        top: 5.0,
        right: if app.code_chat.open { 10.0 } else { 68.0 },
        bottom: 5.0,
        left: 10.0,
    })
    .width(Length::Fill)
    .style(move |_| {
        flat_surface(p.bg_paper, 9.0.into()).border(Border {
            color: rgba(p.ink_4).scale_alpha(0.20),
            width: 1.0,
            radius: 9.0.into(),
        })
    })
    .into()
}
