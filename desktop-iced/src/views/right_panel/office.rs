use super::selection::with_ask;
use crate::state::{AppRuntime, Message, OfficeAction, OfficePreview, SheetPreview};
use crate::text_cache::MacTextCache;
use crate::theme::{Palette, flat_button, flat_surface, paper_scroll, paper_scroll_x, rgba};
use crate::views::{
    db::viewport::{Band, Crop, Geometry, virtual_grid},
    semibold_font,
    ui::{paper_pick_list, truncate_display_units},
};
use excel_editor_engine::model::Coord;
use iced::{
    Alignment, Border, Element, Length, mouse,
    widget::{Id, button, column, container, mouse_area, row, scrollable, space, text},
};

fn action(a: OfficeAction) -> Message {
    Message::PreviewOffice(a)
}

pub(super) fn view<'a>(
    app: &'a AppRuntime,
    office: &'a OfficePreview,
    p: Palette,
    cache: &MacTextCache,
    width: f32,
) -> Element<'a, Message> {
    match office {
        OfficePreview::Pdf {
            page, count, body, ..
        } => {
            let turn = |label: &'static str, next: u32| {
                button(text(label).size(12).shaping(text::Shaping::Advanced))
                    .padding([5, 8])
                    .style(flat_button(
                        p.bg_paper,
                        p.bg_tint_hover,
                        rgba(p.ink_2),
                        6.0.into(),
                    ))
                    .on_press_maybe(
                        (1..=*count)
                            .contains(&next)
                            .then_some(action(OfficeAction::Page(next))),
                    )
            };
            let nav = row![
                turn("上一页", page - 1),
                space::horizontal(),
                paper_pick_list(
                    (1..=*count).collect::<Vec<_>>(),
                    Some(*page),
                    |n| action(OfficeAction::Page(n)),
                    p
                )
                .text_size(12.),
                text(format!("/ {count} 页"))
                    .size(12)
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.ink_2)),
                space::horizontal(),
                turn("下一页", page + 1)
            ]
            .align_y(Alignment::Center)
            .spacing(5);
            let content: Element<'a, Message> = match body {
                Some(Ok(body)) => {
                    let mut lines = column![].spacing(5).width(Length::Fill);
                    for line in body.lines().filter(|s| !s.trim().is_empty()) {
                        lines = lines.push(cache.render_selectable_text(
                            line,
                            14.,
                            23.,
                            (width - 58.).max(140.),
                            p.ink_1,
                            cosmic_text::Weight::NORMAL,
                            false,
                        ));
                    }
                    let page_body = container(
                        paper_scroll(lines, p)
                            .id("preview-rendered")
                            .width(Length::Fill)
                            .height(Length::Fill),
                    )
                    .padding(12)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 8.0.into()));
                    with_ask(app, p, true, page_body.into())
                }
                other => container(
                    text(match other {
                        Some(Err(e)) => e.as_str(),
                        _ => "正在读取本页…",
                    })
                    .size(13)
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.ink_2)),
                )
                .padding(18)
                .center(Length::Fill)
                .into(),
            };
            column![nav, content]
                .spacing(6)
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        }
        OfficePreview::Excel(data) => {
            let mut tabs = row![].spacing(5);
            for (i, sheet) in data.sheets.iter().enumerate() {
                let active = i == data.current;
                let label = text(&sheet.name)
                    .size(12)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .wrapping(text::Wrapping::None);
                tabs = tabs.push(
                    button(label)
                        .padding([5, 9])
                        .style(flat_button(
                            if active { p.brand_soft } else { p.bg_paper },
                            p.bg_tint_hover,
                            rgba(if active { p.brand_deep } else { p.ink_2 }),
                            6.0.into(),
                        ))
                        .on_press(action(OfficeAction::Sheet(i))),
                );
            }
            let grid = virtual_grid(
                data.current as u64,
                Id::new("preview-sheet-x"),
                Id::new("preview-sheet-y"),
                Geometry::new(GUTTER, &data.widths, data.rows, ROW),
                move |g, crop| bands(data, p, g, crop),
            );
            let summary = if let Some(range) = data.selected {
                if range.size() == 1 {
                    let a = range.start.a1();
                    let detail = data.sheets[data.current]
                        .cells
                        .get(&a)
                        .map(|cell| {
                            cell.formula
                                .as_ref()
                                .map(|f| format!("={}", f.trim_start_matches('=')))
                                .unwrap_or_else(|| cell.display.clone())
                        })
                        .unwrap_or_default();
                    format!("{a}    {detail}")
                } else {
                    format!("{}    已选 {} 个单元格", range.a1(), range.size())
                }
            } else {
                format!("{}    只读", data.sheets[data.current].name)
            };
            let mut selection_bar = row![
                container(
                    text(summary)
                        .shaping(text::Shaping::Advanced)
                        .wrapping(text::Wrapping::None)
                        .size(12)
                        .color(rgba(p.ink_2))
                )
                .width(Length::Fill)
                .clip(true)
            ]
            .height(34.)
            .spacing(6)
            .align_y(Alignment::Center);
            if !app.editor_overview
                && app.preview_selection.as_ref().is_some_and(|s| {
                    app.active_preview_tab()
                        .is_some_and(|tab| tab.path == s.quote.path)
                })
            {
                selection_bar = selection_bar.push(super::selection::ask_button(p));
            }
            column![
                paper_scroll_x(tabs, p).width(Length::Fill),
                selection_bar,
                with_ask(app, p, false, grid)
            ]
            .spacing(6)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
        }
    }
}

const ROW: f32 = 30.;
const GUTTER: f32 = 44.;

pub(crate) fn reveal_sheet_range(data: &SheetPreview, start: Coord) -> iced::Task<Message> {
    use iced::widget::operation::{AbsoluteOffset, scroll_to};
    let x = data
        .widths
        .iter()
        .take(start.col.saturating_sub(2) as usize)
        .sum::<f32>();
    let y = start.row.saturating_sub(3) as f32 * ROW;
    iced::Task::batch([
        scroll_to("preview-sheet-x", AbsoluteOffset { x, y: 0. }),
        scroll_to("preview-sheet-y", AbsoluteOffset { x: 0., y }),
    ])
}

fn cell<'a>(
    label: String,
    w: f32,
    heading: bool,
    selected: bool,
    p: Palette,
) -> Element<'a, Message> {
    let bg = if selected {
        p.brand_soft
    } else if heading {
        p.bg_tint_solid
    } else {
        p.bg_paper
    };
    let ink = rgba(if selected {
        p.brand_deep
    } else if heading {
        p.ink_2
    } else {
        p.ink_1
    });
    let mut label = text(label)
        .size(12)
        .shaping(text::Shaping::Advanced)
        .color(ink)
        .wrapping(text::Wrapping::None);
    if heading {
        label = label.font(semibold_font());
    }
    container(label)
        .padding([0, 7])
        .width(w)
        .height(ROW)
        .align_y(Alignment::Center)
        .align_x(if heading {
            Alignment::Center
        } else {
            Alignment::Start
        })
        .clip(true)
        .style(move |_| iced::widget::container::Style {
            border: Border {
                width: 0.5,
                color: if selected {
                    rgba(p.brand)
                } else {
                    rgba(p.ink_4).scale_alpha(0.34)
                },
                ..Default::default()
            },
            ..flat_surface(bg, 0.0.into())
        })
        .into()
}

fn bands<'a>(
    data: &'a SheetPreview,
    p: Palette,
    g: &Geometry,
    crop: &Crop,
) -> scrollable::Scrollable<'a, Message> {
    let sheet = &data.sheets[data.current];
    let width = g.width();
    let mut head = Band::horizontal(width, ROW);
    if crop.gutter {
        head.push(0, 0., GUTTER, cell(String::new(), GUTTER, true, false, p));
    }
    for i in crop.cols.clone() {
        let w = data.widths[i];
        head.push(
            i + 1,
            g.column_x(i),
            w,
            cell(Coord::column(i as u32 + 1), w, true, false, p),
        );
    }
    let mut rows = Band::body(width, g.height(), (data.current, 0));
    for r in crop.rows.clone() {
        let mut cells = Band::horizontal(width, ROW);
        if crop.gutter {
            cells.push(
                0,
                0.,
                GUTTER,
                cell((r + 1).to_string(), GUTTER, true, false, p),
            );
        }
        for i in crop.cols.clone() {
            let coord = Coord {
                row: r as u32 + 1,
                col: i as u32 + 1,
            };
            let w = data.widths[i];
            let display = sheet
                .cells
                .get(&coord.a1())
                .map(|c| {
                    if c.display.is_empty() {
                        c.raw.as_str()
                    } else {
                        c.display.as_str()
                    }
                })
                .unwrap_or_default();
            let label = truncate_display_units(
                &display.replace(['\n', '\r'], " "),
                ((w - 14.) / 7.) as usize,
            );
            let selected = data.selected.is_some_and(|range| range.contains(coord));
            let mut area = mouse_area(cell(label, w, false, selected, p))
                .interaction(mouse::Interaction::Crosshair)
                .on_press(action(OfficeAction::Start(coord)));
            if data.anchor.is_some() {
                area = area.on_enter(action(OfficeAction::Extend(coord)));
            }
            cells.push(i + 1, g.column_x(i), w, area);
        }
        rows.push(r, r as f32 * ROW, ROW, cells.element());
    }
    let body = paper_scroll(rows.element(), p)
        .id("preview-sheet-y")
        .width(width)
        .height(Length::Fill);
    paper_scroll_x(
        column![head.element(), body]
            .width(width)
            .height(Length::Fill),
        p,
    )
    .id("preview-sheet-x")
    .width(Length::Fill)
    .height(Length::Fill)
}
