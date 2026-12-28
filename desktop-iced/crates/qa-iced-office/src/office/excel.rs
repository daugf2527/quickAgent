//! Pure Paper embedded in-window Excel Studio (`.xlsx`).

mod context_menu;
mod toolbar;

use crate::icons::{UiIcon, material_studio_icon, ui_icon};
use crate::state::{ActiveDock, AppRuntime, ExcelMessage, ExcelTemplate, Message};
use crate::theme::{Palette, flat_button, flat_surface, paper_scroll, paper_scrollbar_style, rgba};
use crate::views::ui::{paper_input_style, truncate_display_units};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use excel_editor_engine::model::{Coord, Range, Sheet, Value};
use iced::widget::{button, column, container, mouse_area, row, scrollable, space, stack, text, text_input};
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

pub(super) fn format_metric(v: f64) -> String {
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

fn render_grid_row<'a>(
    ex: &'a crate::state::ExcelStudioState,
    sheet: &'a Sheet,
    r: u32,
    col_count: u32,
    col_widths: &[f32],
    merges: &[Range],
    find_hits: &[Coord],
    p: Palette,
) -> Element<'a, Message> {
    use ExcelMessage::*;
    let sel_range = ex.selection_range();
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let grid_border = rgba(p.ink_4).scale_alpha(0.22);
    let zoom = (ex.zoom_pct as f32 / 100.0).clamp(0.75, 1.40);
    let base_row_h = if ex.wrap_text {
        (ex.row_density.height_px() * 1.45).max(42.0)
    } else {
        ex.row_density.height_px()
    };
    let row_h = base_row_h * zoom;
    let row_hdr_w = if ex.show_headers { 42.0f32 } else { 0.0f32 };

    let active_row = r >= sel_range.start.row && r <= sel_range.end.row;
    let mut r_row = row![].spacing(0);
    if ex.show_headers {
        r_row = r_row.push(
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
            .on_press(Message::Excel(SelectRow(r))),
        );
    }

    let mut c = 1u32;
    while c <= col_count {
        let coord = Coord { row: r, col: c };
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
        let is_primary =
            ex.selected == coord || covering_merge.is_some_and(|m| m.contains(ex.selected));
        let in_sel_range = sel_range.contains(coord)
            || covering_merge.is_some_and(|m| m.overlaps(sel_range));
        let find_pos = find_hits.iter().position(|h| *h == coord);
        let is_active_find = find_pos.is_some_and(|i| i == ex.find_active_index);

        let (bg, mut fg) = adapt_cell_colors(
            cell.and_then(|x| x.style.fill.as_deref()),
            cell.and_then(|x| x.style.color.as_deref()),
            p,
        );
        if cell.is_some_and(|x| x.error) {
            fg = coral;
        }
        let formula_display = if ex.show_formulas {
            cell.and_then(|x| x.formula.as_deref())
                .map(|f| format!("={f}"))
        } else {
            None
        };
        let display = formula_display
            .as_deref()
            .unwrap_or_else(|| cell.map(|x| x.display.as_str()).unwrap_or(""));
        if formula_display.is_some() {
            fg = brand_deep;
        }
        let is_bold = cell.is_some_and(|x| x.style.bold);
        let is_italic = cell.is_some_and(|x| x.style.italic);
        let is_num = cell.is_some_and(|x| matches!(x.value, Value::Number(_)));
        let align_x = match cell.and_then(|x| x.style.align.as_deref()) {
            Some("center") => Alignment::Center,
            Some("right") => Alignment::End,
            Some("left") => Alignment::Start,
            _ => {
                if is_num && formula_display.is_none() {
                    Alignment::End
                } else {
                    Alignment::Start
                }
            }
        };
        let max_chars = ((cell_w - 14.0) / (7.2 * zoom)).max(6.0) as usize;
        let clipped_text = if ex.wrap_text {
            display.to_owned()
        } else {
            truncate_display_units(display, max_chars)
        };

        let has_fill = cell.and_then(|x| x.style.fill.as_deref()).is_some();
        let heatmap_bg = if ex.cond_format_heatmap && !has_fill {
            match cell.map(|x| &x.value) {
                Some(Value::Number(v)) if *v > 0.0 => Some(Color::from_rgba8(16, 185, 129, 0.14)),
                Some(Value::Number(v)) if *v < 0.0 => Some(Color::from_rgba8(239, 68, 68, 0.14)),
                _ => None,
            }
        } else {
            None
        };
        let cell_bg = if is_active_find {
            Color::from_rgba8(249, 115, 22, 0.34)
        } else if find_pos.is_some() {
            Color::from_rgba8(251, 191, 36, 0.28)
        } else if in_sel_range && !has_fill {
            p.brand_soft
        } else if let Some(hbg) = heatmap_bg {
            hbg
        } else {
            bg
        };
        let border_color = if is_active_find {
            Color::from_rgb8(234, 88, 12)
        } else if is_primary {
            brand
        } else if in_sel_range {
            brand.scale_alpha(0.55)
        } else {
            grid_border
        };
        let border_w = if is_active_find || is_primary {
            1.8
        } else if in_sel_range {
            1.1
        } else if ex.show_gridlines {
            0.7
        } else {
            0.0
        };

        let mut font = if formula_display.is_some() {
            mono_font()
        } else if is_bold {
            semibold_font()
        } else if is_num {
            mono_font()
        } else {
            ui_font()
        };
        if is_italic {
            font.style = iced::font::Style::Italic;
        }

        let cell_btn = button(
            container(
                text(clipped_text)
                    .size(12.0 * zoom)
                    .font(font)
                    .wrapping(if ex.wrap_text {
                        text::Wrapping::WordOrGlyph
                    } else {
                        text::Wrapping::None
                    })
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
                    if hovered && !in_sel_range && !has_fill && find_pos.is_none() {
                        p.bg_tint_hover
                    } else {
                        cell_bg
                    }
                    .into(),
                ),
                border: Border {
                    color: border_color,
                    width: border_w,
                    radius: 0.0.into(),
                },
                text_color: ink1,
                ..button::Style::default()
            }
        })
        .on_press(Message::Excel(SelectCell(r, c)));

        r_row = r_row.push(
            mouse_area(cell_btn).on_right_press(Message::Excel(OpenCellContextMenu(r, c))),
        );

        c = span_end + 1;
    }
    r_row.into()
}

fn view_grid<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use ExcelMessage::*;
    let ex = &app.excel_studio;
    let Some(sheet) = ex.current_sheet() else {
        return container(space()).width(Length::Fill).height(Length::Fill).into();
    };
    let (row_count, col_count) = ex.grid_bounds();
    let zoom = (ex.zoom_pct as f32 / 100.0).clamp(0.75, 1.40);
    let col_widths: Vec<f32> = (1..=col_count)
        .map(|c| {
            sheet
                .widths
                .get(&c)
                .map(|w| (*w as f32 * 7.2 * zoom).clamp(72.0, 320.0))
                .unwrap_or(114.0 * zoom)
        })
        .collect();

    let merges: Vec<Range> = sheet
        .merges
        .iter()
        .filter_map(|m| Range::parse(m).ok())
        .collect();
    let find_hits = if ex.find_open && !ex.find_query.is_empty() {
        ex.find_matches()
    } else {
        Vec::new()
    };

    let sel_range = ex.selection_range();
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);
    let grid_border = rgba(p.ink_4).scale_alpha(0.24);
    let row_hdr_w = if ex.show_headers { 42.0f32 } else { 0.0f32 };
    let total_w: f32 = row_hdr_w + col_widths.iter().sum::<f32>();

    let mut hdr_row = row![
        container(text("").size(10.0))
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
        let active_col = c >= sel_range.start.col && c <= sel_range.end.col;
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
            .on_press(Message::Excel(SelectColumn(c))),
        );
    }

    let filter = ex.row_filter.trim().to_ascii_lowercase();
    let row_matches_filter = |r: u32| -> bool {
        if filter.is_empty() || r <= 1 {
            return true;
        }
        (1..=col_count).any(|c| {
            let a1 = Coord { row: r, col: c }.a1();
            sheet.cells.get(&a1).is_some_and(|cell| {
                cell.display.to_ascii_lowercase().contains(&filter)
                    || cell.raw.to_ascii_lowercase().contains(&filter)
            })
        })
    };

    let mut pinned = column![].spacing(0);
    if ex.show_headers {
        pinned = pinned.push(hdr_row);
    }
    let body_start = if sheet.frozen && row_count >= 1 {
        pinned = pinned.push(render_grid_row(
            ex,
            sheet,
            1,
            col_count,
            &col_widths,
            &merges,
            &find_hits,
            p,
        ));
        pinned = pinned.push(
            container(space().width(Length::Fixed(total_w)).height(Length::Fixed(2.0)))
                .style(move |_| flat_surface(rgba(p.brand).scale_alpha(0.45), 0.0.into())),
        );
        2
    } else {
        1
    };

    let mut body_rows = column![].spacing(0);
    for r in body_start..=row_count {
        if !row_matches_filter(r) {
            continue;
        }
        body_rows = body_rows.push(render_grid_row(
            ex,
            sheet,
            r,
            col_count,
            &col_widths,
            &merges,
            &find_hits,
            p,
        ));
    }

    let body_scroll = scrollable(body_rows)
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new().width(8).scroller_width(6),
        ))
        .style(paper_scrollbar_style(p))
        .width(Length::Fixed(total_w))
        .height(Length::Fill);

    let full_table = column![pinned, body_scroll]
        .spacing(0)
        .width(Length::Fixed(total_w))
        .height(Length::Fill);

    let horiz_scroll = scrollable(full_table)
        .direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::new().width(8).scroller_width(6),
        ))
        .style(paper_scrollbar_style(p))
        .width(Length::Fill)
        .height(Length::Fill);

    container(horiz_scroll)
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
        super::studio_back_button(p, Message::SelectDock(ActiveDock::Office)),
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
            .width(Length::Fixed(148.0))
            .style(paper_input_style(p))
            .on_input(|s| Message::Excel(RowFilterChanged(s))),
        chip_btn("查找", ex.find_open, p, Message::Excel(ToggleFindBar)),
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
        .padding([5, 14])
        .style(flat_button(brand, brand_deep, p.brand_ink, 8.0.into()))
        .on_press_maybe((!ex.saving).then_some(Message::Excel(Save))),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let mut center = column![
        header,
        toolbar::view_ribbon(app, p),
        toolbar::view_formula_bar(app, p),
    ]
    .spacing(7)
    .padding([8, 12])
    .width(Length::Fill)
    .height(Length::Fill);

    if ex.find_open {
        center = center.push(toolbar::view_find_bar(app, p));
    }

    if let Some(err) = &ex.error {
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
                        .on_press(Message::Excel(DismissNotice)),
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
    } else if let Some(notice) = &ex.notice {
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
                        .on_press(Message::Excel(DismissNotice)),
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

    let grid_layer: Element<'a, Message> = if let Some(menu) = ex.context_menu {
        stack![
            view_grid(app, p),
            context_menu::view_excel_context_menu(app, menu, p),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    } else {
        view_grid(app, p)
    };
    center = center.push(grid_layer);
    center = center.push(toolbar::view_sheet_footer(app, p));

    let mut shell = row![].width(Length::Fill).height(Length::Fill);
    if ex.sidebar_open {
        shell = shell.push(view_sidebar(app, p));
    }
    shell = shell.push(center);
    shell.into()
}
