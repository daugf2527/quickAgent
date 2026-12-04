use super::{control, horizontal_id, selected, vertical_id};
use crate::state::*;
use crate::theme::{Palette, flat_surface, paper_scroll, paper_scroll_x, rgba};
use crate::views::ui::{paper_input_style, paper_pick_list};
use crate::views::{mono_font, semibold_font, ui_font};
use crate::widgets::{OwnedTextSpan, selectable_rich_text, selectable_rich_text_on_press};
use iced::widget::{
    Id, column, container, mouse_area, row, scrollable, space, text, text_editor, text_input,
};
use iced::{Alignment, Border, Element, Length, mouse};
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq)]
struct PageLimit(usize);

impl std::fmt::Display for PageLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "每页 {} 行", self.0)
    }
}

const NUMBER: f32 = 46.0;
const HEADER: f32 = 33.0;

pub(super) fn rich<'a>(s: String, w: f32, p: Palette, mono: bool) -> Element<'a, Message> {
    let font = if mono { mono_font() } else { ui_font() };
    let ink = rgba(p.ink_1);
    selectable_rich_text(
        vec![OwnedTextSpan::new(s, ink, font)],
        12.0,
        17.0,
        w,
        font,
        ink,
        p.brand_soft,
    )
}

fn band<'a>(content: impl Into<Element<'a, Message>>, p: Palette) -> Element<'a, Message> {
    paper_scroll_x(content, p).width(Length::Fill).into()
}

pub(super) fn table_view<'a>(
    db: &'a DbStudioState,
    tab: &'a DbTab,
    p: Palette,
) -> Element<'a, Message> {
    use DbMessage::*;
    let g = &tab.grid;
    let col = g.selection.and_then(DbSelection::column).unwrap_or(0);
    let table = tab.kind == DbTabKind::Table;
    let writable = g.editable() && !tab.busy;
    let density = |label, h: f32| {
        if (g.row_height - h).abs() < 0.5 {
            selected(label, Density(h), p)
        } else {
            control(label, Some(Density(h)), p)
        }
    };
    let mut tools = row![
        control("重置列宽", Some(ResetWidths), p),
        control("Auto-fit", Some(Fit(col)), p),
        density("紧凑 26", 26.0),
        density("标准 32", 32.0),
        density("宽松 48", 48.0),
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    if table {
        tools = tools
            .push(control("+ 新增行", writable.then_some(AddRow), p))
            .push(control(
                "删除 / 恢复行",
                (writable && g.selection.and_then(DbSelection::row).is_some()).then_some(DeleteRow),
                p,
            ))
            .push(control(
                "放弃更改",
                (!tab.busy && g.changes() > 0).then_some(Discard),
                p,
            ))
            .push(control(
                format!("提交更改 ({})", g.changes()),
                (writable && g.changes() > 0 && g.editing.is_none()).then_some(Preview),
                p,
            ));
    }
    let mut layout = column![band(tools, p)].spacing(7).height(Length::Fill);
    if table && !g.columns.is_empty() {
        layout = layout.push(filter(db, tab, p));
    }
    if g.columns.is_empty() {
        layout = layout.push(
            text(if tab.busy {
                "正在加载…"
            } else {
                "没有可显示的列"
            })
            .size(12)
            .shaping(text::Shaping::Advanced),
        );
    } else {
        layout = layout.push(view_grid(tab, p));
    }
    let count = g
        .total
        .map_or_else(|| "总数未知".to_owned(), |n| format!("共 {n} 行"));
    let position = if g.rows.is_empty() {
        "0 行".into()
    } else {
        format!("{}–{} 行", g.offset + 1, g.offset + g.rows.len())
    };
    let reason = if g.needs_reload {
        "需重新查询"
    } else {
        g.read_only_reason.as_deref().unwrap_or("可编辑")
    };
    let mut status = row![
        text(format!("{position} · {count} · {reason}"))
            .size(11)
            .color(rgba(p.ink_2))
            .shaping(text::Shaping::Advanced)
    ]
    .spacing(5)
    .align_y(Alignment::Center);
    if table {
        if g.needs_reload {
            status = status.push(control(
                "重新查询",
                (!tab.busy && g.changes() == 0).then_some(Reload),
                p,
            ));
        }
        status = status
            .push(control(
                "上一页",
                (!tab.busy && g.offset > 0).then_some(Page(false)),
                p,
            ))
            .push(control(
                "下一页",
                (!tab.busy && g.next_offset.is_some()).then_some(Page(true)),
                p,
            ))
            .push(
                paper_pick_list(
                    [PageLimit(50), PageLimit(100), PageLimit(500)],
                    Some(PageLimit(g.limit)),
                    |n| Message::Db(Limit(n.0)),
                    p,
                )
                .text_size(11.5)
                .padding([4, 9]),
            );
    }
    layout.push(band(status, p)).push(inspector(tab, p)).into()
}

fn filter(db: &DbStudioState, tab: &DbTab, p: Palette) -> Element<'static, Message> {
    use DbMessage::*;
    let g = &tab.grid;
    let cols: Vec<_> = g.columns.iter().map(|c| c.name.clone()).collect();
    let col = (!g.filter.column.is_empty()).then(|| g.filter.column.clone());
    let ops: Vec<String> = ["=", "!=", "LIKE", ">", "<", "IS NULL", "IS NOT NULL"]
        .map(str::to_owned)
        .into();
    let row = row![
        paper_pick_list(
            cols,
            col,
            |s| Message::Db(Filter(DbFilterField::Column, s)),
            p,
        )
        .placeholder("筛选列")
        .width(Length::Fixed(152.0)),
        paper_pick_list(
            ops,
            Some(g.filter.op.clone()),
            |s| Message::Db(Filter(DbFilterField::Operator, s)),
            p,
        )
        .width(Length::Fixed(118.0)),
        text_input("筛选值…", &g.filter.value)
            .size(12)
            .padding([5, 10])
            .width(Length::Fixed(152.0))
            .style(paper_input_style(p))
            .on_input(|s| Message::Db(Filter(DbFilterField::Value, s)))
            .on_submit(Message::Db(ApplyFilter(true))),
        selected("应用筛选", ApplyFilter(true), p).on_press_maybe((!tab.busy).then_some(Message::Db(ApplyFilter(true)))),
        control("清空", (!tab.busy).then_some(ApplyFilter(false)), p),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    let clause = g
        .where_clause(tab.dialect(&db.connections))
        .unwrap_or_default();
    let mut controls = column![band(row, p)].spacing(4);
    if !clause.is_empty() {
        controls = controls.push(
            text(clause.trim().to_owned())
                .font(mono_font())
                .size(11)
                .color(rgba(p.ink_2)),
        );
    }
    controls.into()
}

fn cell_preview(value: &Value, width: f32, height: f32) -> String {
    let value = value_text(value);
    let line_budget = ((height - 8.0) / 17.0).floor().max(1.0) as usize;
    let width_budget = ((width - 12.0) / 7.0).floor().max(2.0) as usize;
    let mut output = String::new();
    let mut lines = value.split('\n').peekable();
    for i in 0..line_budget {
        let Some(line) = lines.next() else {
            break;
        };
        if i > 0 {
            output.push('\n');
        }
        let mut used = 0;
        for ch in line.trim_end_matches('\r').chars() {
            let units = if ch == '\t' {
                4
            } else if ch.is_ascii() {
                1
            } else {
                2
            };
            if used + units >= width_budget {
                output.push('…');
                return output;
            }
            used += units;
            output.push(ch);
        }
        if i + 1 == line_budget && lines.peek().is_some() {
            output.push('…');
        }
    }
    output
}

fn cell_style(p: Palette, picked: bool, bg: iced::Color) -> container::Style {
    let line = if picked {
        rgba(p.brand)
    } else {
        rgba(p.ink_4).scale_alpha(0.55)
    };
    flat_surface(if picked { p.brand_soft } else { bg }, 0.0.into()).border(Border {
        color: line,
        width: if picked { 1.0 } else { 0.5 },
        radius: 0.0.into(),
    })
}

fn view_grid(tab: &DbTab, p: Palette) -> Element<'_, Message> {
    use DbMessage::*;
    let g = &tab.grid;
    let width = NUMBER + g.col_widths.iter().sum::<f32>();
    let chosen = g.selection;
    let mut head = row![
        container(text("#").size(11).color(rgba(p.ink_2)))
            .padding([7, 8])
            .width(Length::Fixed(NUMBER))
            .height(Length::Fixed(HEADER))
            .style(move |_| cell_style(p, false, p.bg_tint_hover))
    ];
    for (i, c) in g.columns.iter().enumerate() {
        let w = g.col_widths[i];
        let pick = chosen.and_then(DbSelection::column) == Some(i);
        let mark = match g.sort {
            Some((c, false)) if c == i => "↑",
            Some((c, true)) if c == i => "↓",
            _ => "↕",
        };
        let label = container(
            text(&c.name)
                .font(semibold_font())
                .size(11)
                .wrapping(text::Wrapping::None),
        )
        .padding([0, 6])
        .width(Length::Fill)
        .clip(true);
        let sort = control(mark, Some(Sort(i)), p)
            .padding([2, 2])
            .width(Length::Fixed(19.0));
        let handle = mouse_area(
            container(space())
                .id(Id::from(format!("db-col-handle-{i}")))
                .width(Length::Fixed(8.0))
                .height(Length::Fill),
        )
        .interaction(mouse::Interaction::ResizingHorizontally)
        .on_press(Message::Db(BeginResize(DbResize::Column(i))))
        .on_double_click(Message::Db(Fit(i)));
        head = head.push(
            container(
                row![
                    mouse_area(label).on_press(Message::Db(Select(DbSelection::Column(i)))),
                    sort,
                    handle
                ]
                .align_y(Alignment::Center)
                .height(Length::Fill),
            )
            .width(Length::Fixed(w))
            .height(Length::Fixed(HEADER))
            .clip(true)
            .style(move |_| cell_style(p, pick, p.bg_tint_hover)),
        );
    }
    let mut rows = column![].width(Length::Fixed(width));
    for r in 0..g.row_count() {
        let bg = if r % 2 == 0 {
            p.bg_paper
        } else {
            p.bg_tint_solid
        };
        let deleted = g.pending_deletes.contains(&r);
        let pending = r >= g.rows.len();
        let indicator = if deleted {
            "−".into()
        } else if pending {
            "+".into()
        } else {
            (g.offset + r + 1).to_string()
        };
        let label = container(text(indicator).size(11).color(rgba(p.ink_2)))
            .padding([1, 7])
            .center_y(Length::Fill)
            .width(Length::Fill);
        let grip = mouse_area(
            container(space())
                .id(Id::from(format!("db-row-handle-{r}")))
                .width(Length::Fill)
                .height(Length::Fixed(6.0)),
        )
        .interaction(mouse::Interaction::ResizingVertically)
        .on_press(Message::Db(BeginResize(DbResize::RowHeight)));
        let mut cells = row![
            container(column![
                mouse_area(label).on_press(Message::Db(Select(DbSelection::Row(r)))),
                grip
            ])
            .width(Length::Fixed(NUMBER))
            .height(Length::Fixed(g.row_height))
            .style(move |_| cell_style(
                p,
                chosen.and_then(DbSelection::row) == Some(r),
                p.bg_tint_solid
            ))
        ];
        for i in 0..g.columns.len() {
            let w = g.col_widths[i];
            let v = g.value(r, i).unwrap_or(&Value::Null);
            let font = if v.is_null() {
                iced::Font {
                    style: iced::font::Style::Italic,
                    ..ui_font()
                }
            } else {
                ui_font()
            };
            let ink = rgba(if v.is_null() || deleted {
                p.ink_2
            } else {
                p.ink_1
            });
            let label = cell_preview(v, w, g.row_height);
            let rich = selectable_rich_text_on_press(
                vec![OwnedTextSpan::new(label, ink, font)],
                12.0,
                17.0,
                w - 12.0,
                font,
                ink,
                p.brand_soft,
                Some(Message::Db(Select(DbSelection::Cell(r, i)))),
            );
            let picked = chosen.is_some_and(|s| s.contains(r, i));
            let cell_bg = if deleted {
                p.coral_soft
            } else if pending || g.dirty_cells.contains_key(&(r, i)) {
                p.ochre_soft
            } else {
                bg
            };
            cells = cells.push(
                mouse_area(
                    container(rich)
                        .padding([4, 6])
                        .width(Length::Fixed(w))
                        .height(Length::Fixed(g.row_height))
                        .clip(true)
                        .style(move |_| cell_style(p, picked, cell_bg)),
                )
                .on_press(Message::Db(Select(DbSelection::Cell(r, i)))),
            );
        }
        rows = rows.push(cells);
    }
    // One horizontal offset for both bands; vertical overflow belongs only to the body.
    let body = paper_scroll(rows, p)
        .id(vertical_id(tab.id))
        .width(Length::Fixed(width))
        .height(Length::Fill);
    scrollable(
        column![head, body]
            .width(Length::Fixed(width))
            .height(Length::Fill),
    )
    .id(horizontal_id(tab.id))
    .width(Length::Fill)
    .height(Length::Fill)
    .style(crate::theme::paper_scrollbar_style(p))
    .direction(scrollable::Direction::Horizontal(
        scrollable::Scrollbar::new().width(7),
    ))
    .into()
}

fn inspector(tab: &DbTab, p: Palette) -> Element<'_, Message> {
    use DbMessage::*;
    let g = &tab.grid;
    let row = g.selection.and_then(DbSelection::row);
    let col = g.selection.and_then(DbSelection::column);
    let cell = row.zip(col).and_then(|(r, c)| g.value(r, c));
    let can_edit = !tab.busy
        && g.editable()
        && row.zip(col).is_some_and(|(r, c)| {
            !g.pending_deletes.contains(&r) && g.columns.get(c).is_some_and(|c| !c.generated)
        });
    let tools = row![
        control(
            if g.show_inspector {
                "▾ 单元格详情"
            } else {
                "▸ 单元格详情"
            },
            Some(Inspector),
            p
        ),
        control(
            "复制单元格",
            cell.is_some().then_some(Copy(DbCopy::Cell)),
            p
        ),
        control("整行 TSV", row.is_some().then_some(Copy(DbCopy::Tsv)), p),
        control(
            "复制 INSERT",
            (row.is_some() && !tab.table.is_empty()).then_some(Copy(DbCopy::Insert)),
            p
        ),
        control("复制 JSON", row.is_some().then_some(Copy(DbCopy::Json)), p),
        control(
            "同步选区给 AI",
            g.selection.is_some().then_some(Copy(DbCopy::Ai)),
            p
        ),
        control(
            "编辑值",
            (can_edit && g.editing.is_none()).then_some(EditCell),
            p
        ),
    ]
    .spacing(4);
    let mut detail = column![band(tools, p)].spacing(4);
    if g.show_inspector {
        if let Some((_, c, edit)) = &g.editing {
            detail = detail
                .push(
                    text_editor(edit)
                        .font(mono_font())
                        .size(12)
                        .height(Length::Fixed(66.0))
                        .on_action(|a| Message::Db(EditAction(a))),
                )
                .push(
                    row![
                        selected("暂存修改", SaveCell(false), p),
                        control(
                            "设为 NULL",
                            g.columns[*c].nullable.then_some(SaveCell(true)),
                            p
                        ),
                        control("取消编辑", Some(CancelDialog), p)
                    ]
                    .spacing(6),
                );
        } else if let Some(value) = cell {
            let parsed = value
                .as_str()
                .and_then(|s| serde_json::from_str::<Value>(s).ok());
            let json = parsed.as_ref().unwrap_or(value);
            let pretty = if json.is_object() || json.is_array() {
                serde_json::to_string_pretty(json).unwrap_or_else(|_| value_text(value))
            } else {
                value_text(value)
            };
            detail = detail.push(
                paper_scroll(container(rich(pretty, 1800.0, p, true)).padding([4, 8]), p)
                    .height(Length::Fixed(72.0))
                    .width(Length::Fill),
            );
        }
    }
    detail.into()
}
