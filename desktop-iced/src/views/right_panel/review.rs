use crate::{
    state::*,
    theme::{Palette, flat_button, flat_surface, paper_scroll, rgba},
    views::{semibold_font, ui::truncate_display_units},
};
use NoteAction::*;
#[path = "review_rag.rs"]
mod rag;
#[path = "review_work.rs"]
mod work;
use iced::{
    Alignment, Element, Length,
    widget::{button, column, container, row, space, text, text_editor},
};
pub(super) use rag::detail as rag_detail;

pub(in crate::views) fn cmd(
    label: impl Into<String>,
    a: NoteAction,
    active: bool,
    p: Palette,
) -> Element<'static, Message> {
    let ink = rgba(if active { p.brand_deep } else { p.ink_2 });
    button(
        text(label.into())
            .size(12.)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink)
            .wrapping(text::Wrapping::None),
    )
    .padding([5, 8])
    .style(flat_button(
        if active { p.brand_soft } else { p.bg_paper },
        p.bg_tint_hover,
        ink,
        6.0.into(),
    ))
    .on_press(Message::PreviewReview(a))
    .into()
}
pub(in crate::views) fn line(
    label: impl Into<String>,
    size: f32,
    color: [u8; 4],
) -> Element<'static, Message> {
    text(label.into())
        .size(size)
        .shaping(text::Shaping::Advanced)
        .wrapping(text::Wrapping::WordOrGlyph)
        .color(rgba(color))
        .into()
}
pub(in crate::views) fn source(note: &PreviewNote) -> String {
    format!("{} · {}", note.quote.path, note.quote.location)
}
fn editor<'a>(book: &'a ReviewBook, d: &'a NoteDraft, p: Palette) -> Element<'a, Message> {
    let mut form = column![
        line(source(&d.note), 11.5, p.brand_deep),
        container(paper_scroll(line(&d.note.quote.text, 12., p.ink_2), p).height(Length::Shrink))
            .max_height(58.),
        text_editor(&d.input)
            .id("preview-comment-input")
            .placeholder("写下审阅意见")
            .size(14.)
            .height(78.)
            .padding(8)
            .on_action(|a| Message::PreviewReview(Input(a)))
    ]
    .spacing(6);
    if let Some(err) = &book.error {
        form = form
            .push(line(err, 12., p.coral))
            .push(cmd("刷新清单", Reload, false, p));
    }
    form = form.push(
        row![
            space::horizontal(),
            cmd("取消", Cancel, false, p),
            cmd("保存批注", Save, true, p)
        ]
        .spacing(6),
    );
    container(form)
        .padding(10)
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_paper, 8.0.into()))
        .into()
}
pub(super) fn inline(app: &AppRuntime, p: Palette) -> Option<Element<'_, Message>> {
    let book = app.preview_review.book(&app.active_workspace())?;
    if let Some(d) = &book.draft {
        return Some(editor(book, d, p));
    }
    if book.desk.panel != Panel::Closed {
        return Some(container(work::view(app, book, p)).height(285.).into());
    }
    let n = book.note(book.located.as_deref()?)?;
    let tab = app.active_preview_tab()?;
    if n.quote.path != tab.path || tab.loading {
        return None;
    }
    let changed = tab.error.is_some()
        || tab.dirty
        || tab
            .doc
            .as_ref()
            .is_none_or(|d| d.version != n.quote.version);
    let title = if changed {
        "原稿已变化或无法读取，请核对旧摘录".to_owned()
    } else {
        format!(
            "{} · {}",
            if book.transient.as_ref() == Some(n) {
                "原文"
            } else {
                "批注"
            },
            n.quote.location
        )
    };
    Some(
        container(
            column![
                row![
                    container(line(
                        title,
                        12.,
                        if changed { p.coral } else { p.brand_deep }
                    ))
                    .width(Length::Fill),
                    cmd("收起", Dismiss, false, p)
                ]
                .align_y(Alignment::Center),
                line(truncate_display_units(&n.quote.text, 90), 12., p.ink_2),
                line(truncate_display_units(&n.comment, 120), 13., p.ink_1)
            ]
            .spacing(5),
        )
        .padding(9)
        .width(Length::Fill)
        .style(move |_| flat_surface(p.brand_soft, 8.0.into()))
        .into(),
    )
}
pub(super) fn list(app: &AppRuntime, p: Palette) -> Element<'_, Message> {
    let Some(book) = app.preview_review.book(&app.active_workspace()) else {
        return row![cmd("资料建档",Work(crate::state::Work::ArchiveHome),true,p),cmd("刷新清单", Reload, false, p)].spacing(6).into();
    };
    if let Some(d) = &book.draft {
        return editor(book, d, p);
    }
    if book.desk.panel != Panel::Closed {
        return work::view(app, book, p);
    }
    let pending = book.pending();
    let filters = row![
        cmd(format!("待处理 {pending}"), Filter(false), !book.done, p),
        cmd(
            format!("已处理 {}", book.notes.len() - pending),
            Filter(true),
            book.done,
            p
        ),
        space::horizontal(),
        cmd("刷新", Reload, false, p)
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    let mut rows = column![].spacing(8).width(Length::Fill);
    if let Some(err) = &book.error {
        rows = rows.push(line(err, 12., p.coral));
    }
    let mut count = 0;
    for n in book.notes.iter().filter(|n| n.done == book.done) {
        count += 1;
        let actions = row![
            cmd("定位原文", Locate(n.id.clone()), false, p),
            cmd("编辑", Edit(n.id.clone()), false, p),
            (!check_only(n)).then(||cmd(
                "修订",Work(crate::state::Work::Edit(n.id.clone())),false,p
            )),
            cmd(
                if n.done {
                    "重新打开"
                } else {
                    "标为已处理"
                },
                Resolve(n.id.clone()),
                true,
                p
            )
        ]
        .spacing(4)
        .wrap();
        let body = column![
            line(source(n), 11.5, p.brand_deep),
            line(format!("“{}”", n.quote.text), 12., p.ink_2),
            line(&n.comment, 14., p.ink_1),
            actions
        ]
        .spacing(8);
        rows = rows.push(
            container(body)
                .width(Length::Fill)
                .padding(12)
                .style(move |_| flat_surface(p.bg_paper, 8.0.into())),
        );
    }
    if count == 0 && book.error.is_none() {
        rows = rows.push(
            container(line(
                if book.done {
                    "还没有已处理的意见"
                } else {
                    "没有待处理意见"
                },
                13.,
                p.ink_3,
            ))
            .padding(18)
            .center_x(Length::Fill),
        );
    }
    let mut tools = row![cmd(
        "历史与锁定",
        Work(crate::state::Work::History),
        false,
        p
    )]
    .spacing(5);
    tools = tools.push(cmd("参数台账",Work(crate::state::Work::Ledger),false,p));
    tools = tools.push(cmd("资料建档",Work(crate::state::Work::ArchiveHome),false,p));
    if book.notes.iter().any(|n| !n.done && !check_only(n)) && !book.done {
        tools = tools.push(cmd(
            "批量生成建议",
            Work(crate::state::Work::Generate(true)),
            true,
            p,
        ));
    }
    if !book.desk.proposals.is_empty() {
        tools = tools.push(cmd(
            format!("建议 {}", book.desk.proposals.len()),
            Work(crate::state::Work::Show),
            true,
            p,
        ));
    }
    column![
        filters,
        tools.wrap(),
        paper_scroll(rows, p)
            .width(Length::Fill)
            .height(Length::Fill)
    ]
    .spacing(10)
    .into()
}
