use super::*;
use iced::widget::column;
use crate::state::{ReviewAction, WordStudioState};
fn msg(a: ReviewAction) -> Message {
    Message::Word(WordMessage::Review(a))
}

pub(super) fn selection_bar(p: Palette) -> Element<'static, Message> {
    use ReviewAction::*;
    let tool = |icon, label: &'static str, action| {
        let fg = rgba(p.brand_deep);
        button(
            row![
                ui_icon(icon, 13., fg),
                text(label)
                    .size(12.)
                    .color(fg)
                    .shaping(text::Shaping::Advanced)
            ]
            .align_y(Alignment::Center)
            .spacing(5),
        )
        .padding([6, 9])
        .on_press(msg(action))
        .style(flat_button(p.bg_paper, p.bg_tint_hover, fg, 6.0.into()))
    };
    container(
        row![
            tool(UiIcon::Chat, "批注", Begin(false)),
            tool(UiIcon::Bolt, "问 AI", Ask),
            tool(UiIcon::Pencil, "修改", Begin(true)),
            tool(UiIcon::Search, "查找", Lookup)
        ]
        .spacing(3)
        .wrap(),
    )
    .padding(4)
    .style(move |_| flat_surface(p.brand_soft, 8.0.into()))
    .into()
}

pub(super) fn panel(w: &WordStudioState, p: Palette) -> Element<'_, Message> {
    use ReviewAction::*;
    let review = &w.review;
    let title = if let Some(d) = &review.draft {
        if d.edit {
            "修改选文"
        } else {
            "添加批注"
        }
    } else {
        "本机批注"
    };
    let heading = row![
        text(title)
            .size(15.)
            .font(semibold_font())
            .color(rgba(p.ink_1))
            .shaping(text::Shaping::Advanced),
        space::horizontal(),
        chip_btn("收起", false, p, msg(Toggle))
    ]
    .align_y(Alignment::Center);
    let label = |s: String| {
        text(s)
            .size(12.)
            .color(rgba(p.ink_2))
            .shaping(text::Shaping::Advanced)
    };
    let mut body = column![].spacing(10).width(Length::Fill);
    if let Some(err) = &review.error {
        body = body.push(label(err.clone()).color(rgba(p.coral)));
    }
    if let Some(d) = &review.draft {
        body = body
            .push(label("原文".into()))
            .push(
                container(paper_scroll(label(d.passage.quote.clone()), p).height(Length::Shrink))
                    .max_height(144.),
            )
            .push(label(if d.edit { "修改后" } else { "批注意见" }.into()))
            .push(
                text_editor(&d.input)
                    .id("word-review-input")
                    .size(14.)
                    .padding(9)
                    .height(154.)
                    .on_action(|a| msg(Input(a))),
            )
            .push(
                row![
                    chip_btn(
                        if d.edit { "拒绝修改" } else { "取消" },
                        false,
                        p,
                        msg(Cancel)
                    ),
                    chip_btn(
                        if d.edit {
                            "接受修改"
                        } else {
                            "保存批注"
                        },
                        true,
                        p,
                        msg(Submit)
                    ),
                ]
                .spacing(6),
            );
    } else {
        body = body.push(
            row![
                chip_btn(
                    format!("待处理 {}", review.pending()),
                    !review.done,
                    p,
                    msg(ShowDone(false))
                ),
                chip_btn(
                    format!("已处理 {}", review.notes.len() - review.pending()),
                    review.done,
                    p,
                    msg(ShowDone(true))
                )
            ]
            .spacing(4),
        );
        let mut empty = true;
        for (i, n) in review
            .notes
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, n)| n.done == review.done)
        {
            empty = false;
            body = body
                .push(iced::widget::rule::horizontal(1))
                .push(
                    label(format!("第 {} 段 · 原文", n.passage.range.start.block + 1))
                        .color(rgba(p.ink_3)),
                )
                .push(label(n.passage.quote.clone()))
                .push(label(n.text.clone()).size(14.).color(rgba(p.ink_1)))
                .push(
                    row![
                        chip_btn("定位原文", false, p, msg(Locate(i))),
                        chip_btn(
                            if n.done {
                                "重新打开"
                            } else {
                                "标为已处理"
                            },
                            true,
                            p,
                            msg(Resolve(i))
                        )
                    ]
                    .spacing(6),
                );
        }
        if empty {
            body = body.push(label(
                if review.done {
                    "暂无已处理批注"
                } else {
                    "暂无待处理批注"
                }
                .into(),
            ));
        }
    }
    container(column![heading, paper_scroll(body, p).height(Length::Fill)].spacing(14))
        .padding(14)
        .width(286.)
        .height(Length::Fill)
        .style(move |_| flat_surface(p.bg_paper, 0.0.into()))
        .into()
}
