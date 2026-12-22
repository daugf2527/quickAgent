use super::{cmd, line, source};
use crate::{
    state::*,
    theme::{Palette, flat_surface, paper_scroll, rgba},
    views::ui::truncate_display_units,
};
use Work::*;
#[path = "archive_view.rs"]
mod archive_view;
use iced::{
    Alignment, Element, Length,
    widget::{column, container, row, space, text_editor, text_input},
};
pub(super) fn view<'a>(app: &'a AppRuntime, b: &'a ReviewBook, p: Palette) -> Element<'a, Message> {
    let d = &b.desk;
    let action = |label: &str, a: Work, active| cmd(label, NoteAction::Work(a), active, p);
    let go = |n: &PreviewNote| action("定位原文", Jump(Box::new(n.clone())), false);
    let title = match d.panel {
        Panel::Archive => "工程资料建档",
        Panel::Ledger => "工程参数台账",
        Panel::Edit => "局部修改",
        Panel::History => "历史与锁定",
        Panel::Find => "全文关联查找",
        Panel::Links => "查看出处",
        Panel::Closed => "",
    };
    let mut body = column![].width(Length::Fill).spacing(8);
    if let Some(e) = &d.read_error {
        body = body.push(line(e, 12., p.coral));
    }
    match d.panel {
        Panel::Edit => {
            if let Some(n) = &d.focus {
                let readonly = reference_only(&n.quote.path);
                body = body
                    .push(
                        row![
                            action("锁定选区", Lock, false),
                            action("关联查找", Find, false),
                            action("参数台账", Ledger, false),
                            action("查看出处", Link, false),
                            action("历史", History, false)
                        ]
                        .spacing(4)
                        .wrap(),
                    )
                    .push(line(
                        format!(
                            "{}    {}",
                            source(n),
                            truncate_display_units(&n.quote.text, 90)
                        ),
                        12.,
                        p.ink_2,
                    ));
                if readonly {
                    body = body.push(line("参考资料 · 仅保存审阅结论", 12., p.ochre))
                }
                body = body
                    .push(
                        text_editor(&d.input)
                            .size(14.)
                            .padding(7)
                            .height(72.)
                            .id("revision-text")
                            .placeholder(if d.direct {
                                "填写修订后的内容"
                            } else {
                                "填写修改要求"
                            })
                            .on_action(|a| Message::PreviewReview(NoteAction::Work(Input(a)))),
                    )
                    .push(
                        row![
                            action(
                                if d.direct {
                                    "改用 AI"
                                } else {
                                    "手动修改"
                                },
                                Direct,
                                false
                            ),
                            space::horizontal(),
                            if d.direct {
                                action("对比改稿", Propose, true)
                            } else {
                                action("生成建议", Generate(false), true)
                            }
                        ]
                        .spacing(5),
                    );
            }
        }
        Panel::History => {
            let j = &d.journal;
            if let Some(i) = d.inspect {
                body = body
                    .push(action("返回历史", History, false))
                    .push(line(format!("第 {} 次修订前", i + 1), 12., p.brand_deep))
                    .push(line(&d.viewing, 13., p.ink_1));
            } else {
                if let Some(t) = app.active_preview_tab()
                    && j.history.iter().any(|h| h.path == t.path)
                {
                    body = body.push(
                        row![
                            line(format!("当前文件　{}", t.path), 12., p.ink_2),
                            space::horizontal(),
                            action("撤销上次修订", Undo, true)
                        ]
                        .align_y(Alignment::Center)
                        .wrap(),
                    );
                }
                if j.locks.is_empty()
                    && j.history.is_empty()
                    && j.decisions.is_empty()
                    && j.links.is_empty()
                {
                    body = body.push(line("暂无审阅记录", 13., p.ink_3))
                }
                for (i, n) in j.locks.iter().enumerate() {
                    body = body
                        .push(line(format!("已锁定 · {}", source(n)), 12., p.ochre))
                        .push(line(&n.quote.text, 13., p.ink_1))
                        .push(row![go(n), action("解除锁定", Unlock(i), false)].spacing(5));
                }
                for (i, h) in j.history.iter().enumerate().rev() {
                    body = body
                        .push(line(
                            format!(
                                "{} {} · {}",
                                if h.undo { "撤销" } else { "修订" },
                                i + 1,
                                h.path
                            ),
                            12.,
                            p.brand_deep,
                        ))
                        .push(line(format!("原文　{}", h.old), 13., p.ink_2))
                        .push(line(format!("改后　{}", h.new), 13., p.ink_1))
                        .push(action("查看当时原稿", Inspect(i), false));
                }
                for (n, v) in j.decisions.iter().rev() {
                    body = body
                        .push(line(format!("审阅结论 · {}", source(n)), 12., p.brand_deep))
                        .push(line(v, 13., p.ink_1))
                        .push(go(n));
                }
                for (i, (a, n)) in j.links.iter().enumerate() {
                    body = body
                        .push(line(
                            format!("{}　依据　{}", source(a), source(n)),
                            12.,
                            p.brand_deep,
                        ))
                        .push(row![go(n), action("取消关联", Unbind(i), false)]);
                }
            }
        }
        Panel::Links => {
            body = body.push(super::rag::list(app, d, p));
            let mut found = false;
            let ids = d
                .focus
                .as_ref()
                .map(|n| {
                    let doc = app
                        .open_preview_tabs
                        .iter()
                        .find(|t| t.workspace == app.active_workspace() && t.path == n.quote.path)
                        .and_then(|t| t.doc.as_ref())
                        .filter(|v| v.version == n.quote.version);
                    d.linked(n, doc.map(|v| v.text.as_str()))
                })
                .unwrap_or_default();
            for i in ids {
                let (n, src) = &d.journal.links[i];
                found = true;
                body = body
                    .push(line(source(n), 12., p.ink_3))
                    .push(line(source(src), 13., p.brand_deep))
                    .push(line(&src.quote.text, 13., p.ink_1))
                    .push(row![go(src), action("取消关联", Unbind(i), false)]);
            }
            if !found
                && !d.focus.as_ref().is_some_and(|n| {
                    d.journal
                        .citations
                        .iter()
                        .any(|(a, _)| a.quote.path == n.quote.path && a.quote.text == n.quote.text)
                })
            {
                body = body.push(line("这段文字还没有关联出处", 13., p.ink_2))
            }
            for (i, s) in app.composer_quotes.iter().enumerate() {
                body = body
                    .push(line(
                        format!("{} · {}", s.quote.path, s.quote.location),
                        12.,
                        p.ink_2,
                    ))
                    .push(line(
                        truncate_display_units(&s.quote.text, 120),
                        13.,
                        p.ink_1,
                    ))
                    .push(action("设为依据", Bind(i), true));
            }
            body = body.push(action("查找相同内容", Find, false))
        }
        Panel::Find => {
            body = body
                .push(
                    row![
                        text_input("参数或原文", &d.query)
                            .size(13.)
                            .on_input(|s| Message::PreviewReview(NoteAction::Work(Query(s))))
                            .on_submit(Message::PreviewReview(NoteAction::Work(Find))),
                        action("查找", Find, true)
                    ]
                    .spacing(5),
                )
                .push(line(&d.status, 12., p.ink_2));
            for n in &d.hits {
                body = body
                    .push(
                        row![
                            container(line(source(n), 12., p.brand_deep)).width(Length::Fill),
                            go(n)
                        ]
                        .align_y(Alignment::Center),
                    )
                    .push(line(truncate_display_units(&n.comment, 140), 13., p.ink_1))
            }
        }
        Panel::Ledger => {
            body = body.push(action("资料建档", ArchiveHome, false));
            body = body.push(
                text_input("搜索部位、参数、文件或版本", &d.ledger_query)
                    .size(13.)
                    .on_input(|q| Message::PreviewReview(NoteAction::Work(LedgerQuery(q)))),
            );
            if let Some(err) = &b.error {
                body = body.push(line(err, 12., p.coral));
            }
            let rows = &d.project.ledger.rows;
            let mut count = 0;
            for r in rows.iter().rev().filter(|r| {
                serde_json::to_string(r).is_ok_and(|s| s.contains(d.ledger_query.trim()))
            }) {
                count += 1;
                body = body.push(line(r.summary(rows), 14., p.brand_deep));
                if !r.reason.is_empty() {
                    body = body.push(line(&r.reason, 12., p.ink_2));
                }
                for (label, l) in std::iter::once(("来源", &r.source))
                    .chain(r.uses.iter().map(|u| (u.kind.as_str(), &u.target)))
                {
                    let at = if l.line > 0 {
                        format!("第 {} 行", l.line)
                    } else {
                        format!("{} · 摘录待核", l.locator)
                    };
                    let mut item = row![
                        container(line(format!("{label}　{} · {at}", l.path), 12., p.ink_2))
                            .width(Length::Fill)
                    ]
                    .align_y(Alignment::Center);
                    item = match d.project.locations.get(&location_id(l)) {
                        Some(Some(n)) => item.push(go(n)),
                        Some(None) => item.push(
                            iced::widget::button("打开文件")
                                .on_press(Message::PreviewFile(l.path.clone())),
                        ),
                        None => item.push(line("缺失或已换版", 12., p.ochre)),
                    };
                    body = body.push(item).push(line(
                        truncate_display_units(&l.quote, 120),
                        13.,
                        p.ink_1,
                    ));
                }
                if r.uses.is_empty() {
                    body = body.push(line("尚未登记使用位置", 12., p.ochre));
                }
                body = body.push(iced::widget::rule::horizontal(1));
            }
            if count == 0 {
                body = body.push(line(
                    if !d.project_job.is_empty() {
                        "正在核对文件…"
                    } else if rows.is_empty() {
                        "本项目尚未登记参数"
                    } else {
                        "未找到相关参数"
                    },
                    13.,
                    p.ink_2,
                ));
            }
        }
        Panel::Archive => body = body.push(archive_view::view(app, d, p)),
        Panel::Closed => {}
    }
    let top = row![
        iced::widget::text(title)
            .size(14.)
            .color(rgba(p.ink_1))
            .shaping(iced::widget::text::Shaping::Advanced),
        space::horizontal(),
        action("收起", Close, false)
    ]
    .align_y(Alignment::Center);
    container(column![top, paper_scroll(body, p).height(Length::Fill)].spacing(6))
        .padding(10)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| flat_surface(p.bg_paper, 8.0.into()))
        .into()
}
