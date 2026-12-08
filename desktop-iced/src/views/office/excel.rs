//! Pure Paper embedded in-window Excel Studio (`.xlsx`).

use crate::icons::{UiIcon, material_studio_icon, ui_icon};
use crate::state::{
    ActiveDock, AppRuntime, ExcelMessage, ExcelNumberFormat, ExcelTemplate, Message,
};
use crate::theme::{Palette, flat_button, flat_surface, paper_scroll, paper_scrollbar_style, rgba};
use crate::views::ui::{paper_input_style, paper_pick_list, truncate_display_units};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use excel_editor_engine::model::{Coord, Range, Value};
use iced::widget::{button, column, container, row, scrollable, space, text, text_input};
use iced::{Alignment, Border, Color, Element, Length};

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

fn luma(c: Color) -> f32 {
    0.299 * c.r + 0.587 * c.g + 0.114 * c.b
}

fn adapt_cell_colors(
    fill_hex: Option<&str>,
    ink_hex: Option<&str>,
    p: Palette,
) -> (Color, Color) {
    let dark_paper = luma(p.bg_paper) < 0.25;
    let raw_fill = fill_hex.and_then(parse_hex_color);
    let raw_ink = ink_hex.and_then(parse_hex_color);

    let bg = match raw_fill {
        Some(f) if dark_paper && luma(f) > 0.62 => Color {
            r: p.bg_paper.r * 0.78 + f.r * 0.22,
            g: p.bg_paper.g * 0.78 + f.g * 0.22,
            b: p.bg_paper.b * 0.78 + f.b * 0.22,
            a: 1.0,
        },
        Some(f) => f,
        None => p.bg_paper,
    };

    let bg_dark = luma(bg) < 0.42;
    let fg = match raw_ink {
        Some(c) if bg_dark && luma(c) < 0.42 => rgba(p.ink_1),
        Some(c) if !bg_dark && luma(c) > 0.78 => rgba(p.ink_1),
        Some(c) => c,
        None => {
            if bg_dark {
                Color::WHITE
            } else {
                rgba(p.ink_1)
            }
        }
    };
    (bg, fg)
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

fn format_metric(v: f64) -> String {
    if (v - v.round()).abs() < 1e-6 && v.abs() < 1e12 {
        let s = format!("{:.0}", v);
        s
    } else {
        format!("{:.2}", v)
    }
}

fn view_sidebar<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use ExcelMessage::*;
    let ex = &app.excel_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let mut col = column![
        row![
            text(format!("工作簿 ({})", ex.files.len()))
                .size(11.5)
                .font(semibold_font())
                .color(ink2)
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
            .on_press(Message::Excel(ToggleNewBook)),
        ]
        .align_y(Alignment::Center)
        .width(Length::Fill),
    ]
    .spacing(10)
    .padding(12)
    .width(Length::Fill);

    if ex.creating_new {
        let mut tpl_row = row![].spacing(4).width(Length::Fill);
        for tpl in ExcelTemplate::ALL {
            let selected = ex.new_book_template == tpl;
            tpl_row = tpl_row.push(
                button(
                    text(match tpl {
                        ExcelTemplate::Blank => "空白",
                        ExcelTemplate::RevenueReport => "营收表",
                        ExcelTemplate::ProjectTracker => "排期表",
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
                .on_press(Message::Excel(SetNewBookTemplate(tpl))),
            );
        }
        col = col.push(
            container(
                column![
                    text_input("例如 reports/预算表.xlsx", &ex.new_book_name)
                        .size(11.5)
                        .padding([6, 8])
                        .style(paper_input_style(p))
                        .on_input(|s| Message::Excel(NewBookNameChanged(s)))
                        .on_submit(Message::Excel(CreateNewBook)),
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
                        .on_press(Message::Excel(ToggleNewBook)),
                        button(
                            text("创建 .xlsx")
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
                        .on_press(Message::Excel(CreateNewBook)),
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
        text_input("搜索 .xlsx 工作簿…", &ex.search)
            .size(11.5)
            .padding([6, 9])
            .style(paper_input_style(p))
            .on_input(|s| Message::Excel(SearchChanged(s))),
    );

    let q = ex.search.trim().to_ascii_lowercase();
    let mut list = column![].spacing(4).width(Length::Fill);
    let mut shown = 0usize;
    for f in &ex.files {
        if !q.is_empty()
            && !f.name.to_ascii_lowercase().contains(&q)
            && !f.rel_path.to_ascii_lowercase().contains(&q)
        {
            continue;
        }
        shown += 1;
        let active = ex.file_path.as_deref() == Some(f.abs_path.as_str());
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
                    ui_icon(UiIcon::Table, 13.0, if active { brand_deep } else { ink3 }),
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
            .on_press(Message::Excel(OpenFile(f.abs_path.clone()))),
        );
    }
    if shown == 0 {
        list = list.push(
            container(
                text("工作区暂无 .xlsx 文件，点击「+ 新建」快速生成模板表格")
                    .size(11.5)
                    .color(ink3)
                    .shaping(text::Shaping::Advanced),
            )
            .padding([12, 6]),
        );
    }

    // Current workbook sheet quick list at bottom of sidebar
    let mut sheet_list = column![
        text(format!("当前工作表 ({})", ex.workbook.sheets.len()))
            .size(11.0)
            .font(semibold_font())
            .color(ink3)
            .shaping(text::Shaping::Advanced),
    ]
    .spacing(4)
    .width(Length::Fill);
    for (idx, s) in ex.workbook.sheets.iter().enumerate() {
        let active = idx == ex.active_sheet;
        let non_empty = s.cells.values().filter(|c| !c.raw.is_empty()).count();
        sheet_list = sheet_list.push(
            button(
                row![
                    ui_icon(UiIcon::Layers, 12.0, if active { brand_deep } else { ink3 }),
                    text(truncate_display_units(&s.name, 16))
                        .size(11.5)
                        .font(if active { semibold_font() } else { ui_font() })
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(if active { brand_deep } else { ink2 }),
                    space::horizontal(),
                    text(format!("{non_empty}"))
                        .size(10.0)
                        .font(mono_font())
                        .color(ink3),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([5, 8])
            .style(flat_button(
                if active { p.brand_soft } else { Color::TRANSPARENT },
                p.bg_tint_hover,
                ink1,
                7.0.into(),
            ))
            .on_press(Message::Excel(SelectSheet(idx))),
        );
    }

    col = col.push(paper_scroll(list, p).height(Length::Fill));
    col = col.push(
        container(sheet_list)
            .padding(10)
            .width(Length::Fill)
            .style(move |_| {
                flat_surface(p.bg_paper, 10.0.into()).border(Border {
                    color: rgba(p.ink_4).scale_alpha(0.22),
                    width: 1.0,
                    radius: 10.0.into(),
                })
            }),
    );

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

fn view_ribbon<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use ExcelMessage::*;
    let ex = &app.excel_studio;
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);

    let cell = ex.selected_cell();
    let is_bold = cell.is_some_and(|c| c.style.bold);
    let is_italic = cell.is_some_and(|c| c.style.italic);
    let cur_align = cell.and_then(|c| c.style.align.as_deref());
    let cur_fmt = ExcelNumberFormat::from_code(cell.and_then(|c| c.style.number_format.as_deref()));
    let cur_fill = cell.and_then(|c| c.style.fill.as_deref());
    let is_frozen = ex.current_sheet().is_some_and(|s| s.frozen);

    let sep = || {
        container(space().width(Length::Fixed(1.0)).height(Length::Fixed(16.0)))
            .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.32), 1.0.into()))
    };

    let fill_swatch = |hex: Option<&'static str>, swatch: Color| {
        let active = cur_fill == hex;
        button(
            container(space().width(Length::Fixed(12.0)).height(Length::Fixed(12.0)))
                .style(move |_| {
                    flat_surface(swatch, 4.0.into()).border(Border {
                        color: if active {
                            rgba(p.brand)
                        } else {
                            rgba(p.ink_4).scale_alpha(0.45)
                        },
                        width: if active { 2.0 } else { 1.0 },
                        radius: 4.0.into(),
                    })
                }),
        )
        .padding(3)
        .style(flat_button(
            if active { p.brand_soft } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink2,
            6.0.into(),
        ))
        .on_press(Message::Excel(SetFillColor(hex.map(str::to_owned))))
    };

    let bar = row![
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
        fill_swatch(None, p.bg_paper),
        fill_swatch(Some("#DAEFE5"), Color::from_rgb8(218, 239, 229)),
        fill_swatch(Some("#DBEAFE"), Color::from_rgb8(219, 234, 254)),
        fill_swatch(Some("#FEF3C7"), Color::from_rgb8(254, 243, 199)),
        fill_swatch(Some("#FEE2E2"), Color::from_rgb8(254, 226, 226)),
        fill_swatch(Some("#137351"), Color::from_rgb8(19, 115, 81)),
        sep(),
        chip_btn("+ 行", false, p, Message::Excel(InsertRow)),
        chip_btn("- 行", false, p, Message::Excel(DeleteRow)),
        chip_btn("+ 列", false, p, Message::Excel(InsertCol)),
        chip_btn("- 列", false, p, Message::Excel(DeleteCol)),
        chip_btn("冻结首行", is_frozen, p, Message::Excel(ToggleFreezeFirstRow)),
        space::horizontal(),
        chip_btn("升序 ↑", false, p, Message::Excel(SortColumn(true))),
        chip_btn("降序 ↓", false, p, Message::Excel(SortColumn(false))),
    ]
    .spacing(4)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    container(bar)
        .padding([6, 10])
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into()))
        .into()
}

fn view_formula_bar<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use ExcelMessage::*;
    let ex = &app.excel_studio;
    let brand_deep = rgba(p.brand_deep);
    let ink2 = rgba(p.ink_2);

    container(
        row![
            container(
                text(ex.selected.a1())
                    .size(12.0)
                    .font(bold_font())
                    .color(brand_deep),
            )
            .width(Length::Fixed(54.0))
            .padding([5, 8])
            .align_x(Alignment::Center)
            .style(move |_| flat_surface(p.brand_soft, 7.0.into())),
            text("fx")
                .size(13.0)
                .font(bold_font())
                .color(rgba(p.ink_3)),
            text_input("输入数值、文本或公式（如 =SUM(D4:D12)）按 Enter 应用…", &ex.formula_input)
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
            chip_btn("=MAX", false, p, Message::Excel(InsertQuickFormula("MAX"))),
        ]
        .spacing(6)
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

fn view_grid<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use ExcelMessage::*;
    let ex = &app.excel_studio;
    let Some(sheet) = ex.current_sheet() else {
        return container(space()).width(Length::Fill).height(Length::Fill).into();
    };
    let (row_count, col_count) = ex.grid_bounds();
    let col_widths: Vec<f32> = (1..=col_count)
        .map(|c| {
            sheet
                .widths
                .get(&c)
                .map(|w| (*w as f32 * 7.2).clamp(84.0, 220.0))
                .unwrap_or(114.0)
        })
        .collect();

    let merges: Vec<Range> = sheet
        .merges
        .iter()
        .filter_map(|m| Range::parse(m).ok())
        .collect();

    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let grid_border = rgba(p.ink_4).scale_alpha(0.24);
    let row_h = 30.0f32;
    let row_hdr_w = 42.0f32;

    // Column Header Row
    let mut hdr_row = row![
        container(
            text("")
                .size(10.0)
        )
        .width(Length::Fixed(row_hdr_w))
        .height(Length::Fixed(28.0))
        .style(move |_| {
            flat_surface(p.bg_tint_solid, 0.0.into()).border(Border {
                color: grid_border,
                width: 0.7,
                radius: 0.0.into(),
            })
        }),
    ]
    .spacing(0);

    for (ci, w) in col_widths.iter().enumerate() {
        let c = ci as u32 + 1;
        let active_col = ex.selected.col == c;
        hdr_row = hdr_row.push(
            button(
                container(
                    text(Coord::column(c))
                        .size(11.0)
                        .font(if active_col { bold_font() } else { semibold_font() })
                        .color(if active_col { brand_deep } else { ink3 }),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
            )
            .width(Length::Fixed(*w))
            .height(Length::Fixed(28.0))
            .padding(0)
            .style(move |_, _| button::Style {
                background: Some(
                    if active_col { p.brand_soft } else { p.bg_tint_solid }.into(),
                ),
                border: Border {
                    color: grid_border,
                    width: 0.7,
                    radius: 0.0.into(),
                },
                ..button::Style::default()
            })
            .on_press(Message::Excel(SelectCell(ex.selected.row, c))),
        );
    }

    let filter = ex.row_filter.trim().to_ascii_lowercase();
    let mut table_col = column![hdr_row].spacing(0);

    for r in 1..=row_count {
        if !filter.is_empty() && r > 3 {
            let row_matches = (1..=col_count).any(|c| {
                let a1 = Coord { row: r, col: c }.a1();
                sheet.cells.get(&a1).is_some_and(|cell| {
                    cell.display.to_ascii_lowercase().contains(&filter)
                        || cell.raw.to_ascii_lowercase().contains(&filter)
                })
            });
            if !row_matches {
                continue;
            }
        }

        let active_row = ex.selected.row == r;
        let mut r_row = row![
            button(
                container(
                    text(format!("{r}"))
                        .size(10.5)
                        .font(mono_font())
                        .color(if active_row { brand_deep } else { ink3 }),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
            )
            .width(Length::Fixed(row_hdr_w))
            .height(Length::Fixed(row_h))
            .padding(0)
            .style(move |_, _| button::Style {
                background: Some(
                    if active_row { p.brand_soft } else { p.bg_tint_solid }.into(),
                ),
                border: Border {
                    color: grid_border,
                    width: 0.7,
                    radius: 0.0.into(),
                },
                ..button::Style::default()
            })
            .on_press(Message::Excel(SelectCell(r, ex.selected.col))),
        ]
        .spacing(0);

        let mut c = 1u32;
        while c <= col_count {
            let coord = Coord { row: r, col: c };
            // Check horizontal merge starting here or covering here
            let covering_merge = merges.iter().find(|m| m.contains(coord));
            if let Some(m) = covering_merge
                && m.start != coord
            {
                c += 1;
                continue;
            }
            let span_end = covering_merge
                .map(|m| m.end.col.min(col_count))
                .unwrap_or(c);
            let cell_w: f32 = (c..=span_end)
                .map(|col_idx| col_widths[(col_idx - 1) as usize])
                .sum();

            let a1 = coord.a1();
            let cell = sheet.cells.get(&a1);
            let is_selected = ex.selected == coord
                || covering_merge.is_some_and(|m| m.contains(ex.selected));

            let (bg, mut fg) = adapt_cell_colors(
                cell.and_then(|x| x.style.fill.as_deref()),
                cell.and_then(|x| x.style.color.as_deref()),
                p,
            );
            if cell.is_some_and(|x| x.error) {
                fg = coral;
            }
            let display = cell.map(|x| x.display.as_str()).unwrap_or("");
            let is_bold = cell.is_some_and(|x| x.style.bold);
            let is_num = cell.is_some_and(|x| matches!(x.value, Value::Number(_)));
            let align_x = match cell.and_then(|x| x.style.align.as_deref()) {
                Some("center") => Alignment::Center,
                Some("right") => Alignment::End,
                Some("left") => Alignment::Start,
                _ => {
                    if is_num {
                        Alignment::End
                    } else {
                        Alignment::Start
                    }
                }
            };
            let max_chars = ((cell_w - 14.0) / 7.2).max(6.0) as usize;
            let clipped_text = truncate_display_units(display, max_chars);

            let cell_bg = if is_selected && cell.and_then(|x| x.style.fill.as_deref()).is_none() {
                p.brand_soft
            } else {
                bg
            };

            r_row = r_row.push(
                button(
                    container(
                        text(clipped_text)
                            .size(12.0)
                            .font(if is_bold {
                                semibold_font()
                            } else if is_num {
                                mono_font()
                            } else {
                                ui_font()
                            })
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(fg),
                    )
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .padding([0, 8])
                    .clip(true)
                    .align_x(align_x)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fixed(cell_w))
                .height(Length::Fixed(row_h))
                .padding(0)
                .style(move |_, status| {
                    let hovered = matches!(status, button::Status::Hovered);
                    button::Style {
                        background: Some(
                            if hovered && !is_selected && cell.and_then(|x| x.style.fill.as_deref()).is_none() {
                                p.bg_tint_hover
                            } else {
                                cell_bg
                            }
                            .into(),
                        ),
                        border: Border {
                            color: if is_selected { brand } else { grid_border },
                            width: if is_selected { 1.8 } else { 0.7 },
                            radius: 0.0.into(),
                        },
                        text_color: ink1,
                        ..button::Style::default()
                    }
                })
                .on_press(Message::Excel(SelectCell(r, c))),
            );

            c = span_end + 1;
        }
        table_col = table_col.push(r_row);
    }

    let grid_scroll = scrollable(table_col)
        .direction(scrollable::Direction::Both {
            vertical: scrollable::Scrollbar::new().width(8).scroller_width(6),
            horizontal: scrollable::Scrollbar::new().width(8).scroller_width(6),
        })
        .style(paper_scrollbar_style(p))
        .width(Length::Fill)
        .height(Length::Fill);

    container(grid_scroll)
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .style(move |_| {
            flat_surface(p.bg_paper, 12.0.into()).border(Border {
                color: rgba(p.ink_4).scale_alpha(0.28),
                width: 1.0,
                radius: 12.0.into(),
            })
        })
        .into()
}

fn view_sheet_footer<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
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

    let (count, sum, avg) = ex.active_column_stats();
    let col_label = Coord::column(ex.selected.col);
    let stats_str = match (sum, avg) {
        (Some(s), Some(a)) => format!(
            "{col_label}列 · 计数 {count} · 求和 {} · 均值 {}",
            format_metric(s),
            format_metric(a)
        ),
        _ => format!("{col_label}列 · 非空 {count} 项"),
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

pub fn view_excel_studio<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use ExcelMessage::*;
    let ex = &app.excel_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let title_str = format!("{}{}", ex.title, if ex.dirty { " ●" } else { "" });
    let sheet_count = ex.workbook.sheets.len();
    let cell_count = ex.non_empty_cell_count();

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
            if ex.sidebar_open { brand } else { ink3 },
        ))
        .padding([6, 8])
        .style(flat_button(
            if ex.sidebar_open { p.brand_soft } else { p.bg_tint_solid },
            p.bg_tint_hover,
            ink1,
            8.0.into(),
        ))
        .on_press(Message::Excel(ToggleSidebar)),
        material_studio_icon("excel", 19.0),
        text(truncate_display_units(&title_str, 24))
            .size(15.0)
            .font(bold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        container(
            text(format!("{sheet_count} 表 · {cell_count} 格"))
                .size(10.5)
                .font(mono_font())
                .color(ink3),
        )
        .padding([2, 8])
        .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into())),
        space::horizontal(),
        text_input("筛选当前表行…", &ex.row_filter)
            .size(11.5)
            .padding([5, 9])
            .width(Length::Fixed(160.0))
            .style(paper_input_style(p))
            .on_input(|s| Message::Excel(RowFilterChanged(s))),
        button(
            text("导出 CSV")
                .size(11.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        )
        .padding([5, 9])
        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 8.0.into()))
        .on_press(Message::Excel(ExportCsv)),
        button(
            text("定位")
                .size(11.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        )
        .padding([5, 9])
        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 8.0.into()))
        .on_press_maybe(ex.file_path.is_some().then_some(Message::Excel(RevealFile))),
        crate::views::ui::view_studio_download_button(
            ex.file_path.as_deref(),
            app.active_workspace(),
            app.active_task_id.clone(),
            p,
        ),
        button(
            text(if ex.saving { "保存中…" } else { "保存" })
                .size(11.5)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(p.brand_ink),
        )
        .padding([6, 13])
        .style(flat_button(brand, brand_deep, p.brand_ink, 8.0.into()))
        .on_press_maybe((!ex.saving).then_some(Message::Excel(Save))),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let mut center = column![header, view_ribbon(app, p), view_formula_bar(app, p)]
        .spacing(8)
        .padding([12, 16])
        .width(Length::Fill)
        .height(Length::Fill);

    if let Some(err) = &ex.error {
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
    } else if let Some(notice) = &ex.notice {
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

    center = center.push(view_grid(app, p));
    center = center.push(view_sheet_footer(app, p));

    let mut shell = row![].width(Length::Fill).height(Length::Fill);
    if ex.sidebar_open {
        shell = shell.push(view_sidebar(app, p));
    }
    shell = shell.push(center);
    shell.into()
}
