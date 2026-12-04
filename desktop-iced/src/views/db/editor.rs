use super::{control, grid, selected};
use crate::state::{DbMessage, DbStudioState, DbTab, DbTabKind, Message};
use crate::theme::{Palette, paper_scroll, rgba};
use crate::views::mono_font;
use crate::views::ui::paper_pick_list;
use iced::widget::{column, container, row, text, text_editor};
use iced::{Alignment, Element, Length};

pub(super) fn view<'a>(
    db: &'a DbStudioState,
    tab: &'a DbTab,
    dark: bool,
    p: Palette,
) -> Element<'a, Message> {
    use DbMessage::*;
    let editable = tab.kind == DbTabKind::Sql;
    let enabled = !tab.busy && editable;
    let source = tab.target.as_ref().map_or("未绑定", |t| t.label());
    let mut toolbar = row![
        selected("执行", Run(false), p).on_press_maybe(enabled.then_some(Message::Db(Run(false)))),
        control("Explain", enabled.then_some(Run(true)), p),
        control(
            "取消查询",
            (tab.query_id.is_some() && !tab.cancelling).then_some(CancelQuery),
            p
        ),
        control("导出 .xlsx", (!tab.busy).then_some(ExportDialog), p),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    if editable && !db.query_history.is_empty() {
        toolbar = toolbar.push(
            paper_pick_list(
                db.query_history
                    .iter()
                    .enumerate()
                    .map(|(i, sql)| {
                        let line: String = sql
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ")
                            .chars()
                            .take(32)
                            .collect();
                        format!("{} · {line}", i + 1)
                    })
                    .collect::<Vec<_>>(),
                None::<String>,
                move |label: String| {
                    let sql = label
                        .split(' ')
                        .next()
                        .and_then(|i| i.parse::<usize>().ok())
                        .and_then(|i| i.checked_sub(1))
                        .and_then(|i| db.query_history.get(i))
                        .cloned()
                        .unwrap_or_default();
                    Message::Db(History(sql))
                },
                p,
            )
            .placeholder("最近查询…"),
        );
    }
    let mut edit = text_editor(&tab.sql)
        .font(mono_font())
        .size(13)
        .padding(8)
        .height(Length::Fixed(126.0))
        .placeholder("SELECT …")
        .highlight_with::<iced_highlighter::Highlighter>(
            crate::preview_syntax::settings("query.sql", dark),
            crate::preview_syntax::editor_format,
        );
    if editable {
        edit = edit.on_action(|action| Message::Db(SqlAction(action)));
    }
    let body: Element<'_, Message> = if let Some(plan) = &tab.explain {
        paper_scroll(
            column![
                text("执行计划").size(13),
                grid::rich(plan.clone(), 2200.0, p, false)
            ]
            .spacing(8),
            p,
        )
        .height(Length::Fill)
        .into()
    } else if !tab.grid.columns.is_empty() {
        grid::table_view(db, tab, p)
    } else {
        text(if tab.busy {
            "正在查询…"
        } else {
            "暂无结果"
        })
        .size(12)
        .color(rgba(p.ink_2))
        .shaping(text::Shaping::Advanced)
        .into()
    };
    column![
        text(source).size(11).color(rgba(p.ink_2)),
        iced::widget::container(toolbar).width(Length::Fill),
        container(edit),
        body
    ]
    .spacing(8)
    .height(Length::Fill)
    .into()
}
