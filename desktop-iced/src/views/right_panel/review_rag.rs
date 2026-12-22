use super::{cmd, line};
use crate::{
    state::*,
    theme::{Palette, flat_surface, paper_scroll},
    views::ui::truncate_display_units,
};
use RagAction::*;
use iced::{
    Alignment, Element, Length,
    widget::{column, container, image, row, rule, space},
};
fn button(label: &str, a: RagAction, p: Palette) -> Element<'static, Message> {
    cmd(label, NoteAction::Work(Work::Rag(a)), true, p)
}
pub(super) fn list(app: &AppRuntime, d: &Desk, p: Palette) -> Element<'static, Message> {
    let mut body = column![].spacing(6);
    let Some(n) = &d.focus else {
        return body.into();
    };
    let doc = app
        .open_preview_tabs
        .iter()
        .find(|t| t.workspace == app.active_workspace() && t.path == n.quote.path)
        .and_then(|t| t.doc.as_ref())
        .filter(|doc| doc.version == n.quote.version);
    let saved = d.cited(n, doc.map(|v| v.text.as_str()));
    for (i, h) in saved.iter().enumerate() {
        let mut actions = row![button(
            "定位原文",
            Open(Box::new(n.clone()), saved.clone(), i),
            p
        )]
        .spacing(6);
        let mut label = "已关联";
        if let Some(j) = d.journal.citations.iter().position(|(a, c)| {
            a.quote.path == n.quote.path
                && a.quote.version == n.quote.version
                && c == h
                && (a.anchor == n.anchor
                    || doc.is_some_and(
                        |v| matches!((span(&v.text,n),span(&v.text,a)),(Ok(x),Ok(y)) if x==y || (a.id.starts_with("auto-") && y.start<=x.start && x.end<=y.end)),
                    ))
        }) {
            if d.journal.citations[j].0.id.starts_with("auto-") {
                label = "自动关联";
            }
            actions = actions.push(button("取消关联", Remove(j), p));
        }
        body = body
            .push(line(
                format!(
                    "{label} · {} · {}{}",
                    h.name,
                    h.location,
                    if h.review { " · 待核实" } else { "" }
                ),
                12.,
                p.brand_deep,
            ))
            .push(line(truncate_display_units(&h.snippet, 150), 13., p.ink_1))
            .push(actions)
    }
    if d.rag.owner.as_ref() == Some(&app.main_draft_key()) {
        if d.rag.loading {
            body = body.push(line("正在读取检索记录…", 12., p.ink_2))
        }
        if d.rag.missing {
            body = body.push(line("部分检索记录未能读取", 12., p.ochre))
        }
        for (i, h) in d
            .rag
            .hits
            .iter()
            .enumerate()
            .filter(|(_, h)| !saved.contains(h))
        {
            body = body
                .push(line(
                    format!("检索候选 · {} · {}", h.name, h.location),
                    12.,
                    p.ink_2,
                ))
                .push(line(truncate_display_units(&h.snippet, 150), 13., p.ink_1));
            if h.review {
                body = body.push(line("待核实 · 不自动用于改稿", 12., p.ochre));
            }
            body = body.push(
                row![
                    button("查看片段", Open(Box::new(n.clone()), vec![h.clone()], 0), p),
                    button("关联片段", Bind(i), p)
                ]
                .spacing(6),
            )
        }
    }
    body.into()
}
pub(in crate::views::right_panel) fn detail(
    app: &AppRuntime,
    p: Palette,
) -> Option<Element<'static, Message>> {
    let d = &app.preview_review.book(&app.active_workspace())?.desk;
    let r = &d.rag;
    if r.owner.as_ref() != Some(&app.main_draft_key()) {
        return None;
    }
    let h = r.selected.get(r.index)?;
    let n = d.focus.as_ref()?;
    let mut head = row![line("知识库原文", 15., p.ink_1), space::horizontal()]
        .spacing(5)
        .align_y(Alignment::Center);
    if r.selected.len() > 1 {
        head = head.push(button(
            "下一条",
            Open(
                Box::new(n.clone()),
                r.selected.clone(),
                (r.index + 1) % r.selected.len(),
            ),
            p,
        ))
    }
    head = head.push(button("返回方案", Back, p));
    let mut body = column![
        line(&h.name, 16., p.ink_1),
        line(&h.location, 12., p.brand_deep),
        line(format!("方案原句　{}", n.quote.text), 13., p.ink_2),
        rule::horizontal(1),
        line(
            if h.version > 0 {
                format!("当时摘录 · 第 {} 版", h.version)
            } else {
                "当时摘录".into()
            },
            13.,
            p.brand_deep
        )
    ]
    .spacing(10)
    .width(Length::Fill);
    if h.review {
        body = body.push(line("此条依据待核实", 13., p.ochre))
    }
    if !h.previous.is_empty() {
        body = body.push(line(&h.previous, 13., p.ink_2))
    }
    body = body.push(
        container(line(&h.snippet, 14., p.ink_1))
            .width(Length::Fill)
            .padding(10)
            .style(move |_| flat_surface(p.brand_soft, 6.0.into())),
    );
    if !h.next.is_empty() {
        body = body.push(line(&h.next, 13., p.ink_2))
    }
    body = body.push(rule::horizontal(1));
    match &r.now {
        None => body = body.push(line("正在读取当前原文…", 13., p.ink_2)),
        Some(Err(e)) => {
            body = body.push(line(e, 13., p.ochre)).push(button(
                "重试",
                Open(Box::new(n.clone()), r.selected.clone(), r.index),
                p,
            ))
        }
        Some(Ok(current)) => {
            if current.changed {
                body = body.push(line("原文或版本有变化，请重新核对", 13., p.coral))
            }
            body = body
                .push(line(
                    format!(
                        "当前原文 · 第 {} 版{}",
                        current.version,
                        if current.page > 0 {
                            format!(" · 第 {} 页", current.page)
                        } else {
                            String::new()
                        }
                    ),
                    13.,
                    p.brand_deep,
                ))
                .push(line(&current.text, 14., p.ink_1));
            if current.page > 0 {
                if r.loading {
                    body = body.push(line("正在读取原页…", 12., p.ink_2))
                } else if let Some(Ok(bytes)) = &r.image {
                    body = body.push(image(bytes.clone()).width(Length::Fill))
                } else {
                    if let Some(Err(e)) = &r.image {
                        body = body.push(line(e, 12., p.ochre))
                    }
                    body = body.push(button("查看原页图", Page, p));
                }
            }
        }
    }
    body = body.push(line(
        format!("文档 {} · 片段 {}", h.doc, h.chunk),
        11.,
        p.ink_3,
    ));
    Some(
        column![
            head,
            paper_scroll(body, p)
                .width(Length::Fill)
                .height(Length::Fill)
        ]
        .spacing(12)
        .into(),
    )
}
