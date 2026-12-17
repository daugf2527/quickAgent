//! Right-hand Review Panel for Word Studio: AI Diff Revisions (Accept / Reject) + Native OOXML Comments.

use crate::icons::{UiIcon, ui_icon};
use crate::state::{AppRuntime, Message, WordMessage};
use crate::theme::{Palette, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::ui::{paper_input_style, truncate_display_units};
use crate::views::{mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Border, Color, Element, Length};

pub(super) fn view_review_panel<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use WordMessage::*;
    let wd = &app.word_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let ok_green = Color::from_rgb8(21, 128, 61);
    let ok_green_soft = Color::from_rgba8(22, 163, 74, 0.10);

    let rev_count = wd.pending_ai_revisions.len();
    let unresolved_comments = wd.document.comments.iter().filter(|c| !c.resolved).count();

    let header = row![
        text("审阅与批注")
            .size(13.0)
            .font(semibold_font())
            .color(ink1)
            .shaping(text::Shaping::Advanced),
        container(
            text(format!("{}", rev_count + unresolved_comments))
                .size(10.0)
                .font(mono_font())
                .color(brand_deep),
        )
        .padding([1, 6])
        .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
        space::horizontal(),
        button(ui_icon(UiIcon::Close, 13.0, ink3))
            .padding(4)
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press(Message::Word(ToggleReviewPanel)),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let mut content = column![].spacing(12).padding([8, 12]).width(Length::Fill);

    // Section 1: AI Revisions (Diff Accept / Reject)
    let mut rev_header = row![
        text(format!("AI 修订 ({rev_count})"))
            .size(11.5)
            .font(semibold_font())
            .color(ink2)
            .shaping(text::Shaping::Advanced),
        space::horizontal(),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    if rev_count > 0 {
        rev_header = rev_header
            .push(
                button(
                    text("全部接受")
                        .size(10.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ok_green),
                )
                .padding([2, 7])
                .style(move |_, status| {
                    let mut st = flat_button(ok_green_soft, p.bg_tint_hover, ok_green, 6.0.into())(
                        &iced::Theme::Light,
                        status,
                    );
                    st.border = Border {
                        color: ok_green.scale_alpha(0.30),
                        width: 1.0,
                        radius: 6.0.into(),
                    };
                    st
                })
                .on_press(Message::Word(AcceptAllAiRevisions)),
            )
            .push(
                button(
                    text("全部拒绝")
                        .size(10.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(coral),
                )
                .padding([2, 7])
                .style(move |_, status| {
                    let mut st = flat_button(p.coral_soft, p.bg_tint_hover, coral, 6.0.into())(
                        &iced::Theme::Light,
                        status,
                    );
                    st.border = Border {
                        color: coral.scale_alpha(0.28),
                        width: 1.0,
                        radius: 6.0.into(),
                    };
                    st
                })
                .on_press(Message::Word(RejectAllAiRevisions)),
            );
    }

    let mut rev_sec = column![rev_header].spacing(7).width(Length::Fill);

    if rev_count > 0 {
        for rev in &wd.pending_ai_revisions {
            let kind_badge = match rev.kind {
                "added" => ("新增段落", ok_green, ok_green_soft),
                "removed" => ("删除段落", coral, p.coral_soft),
                _ => ("AI 润色", brand_deep, p.brand_soft),
            };
            let mut card = column![
                row![
                    container(
                        text(kind_badge.0)
                            .size(9.5)
                            .font(semibold_font())
                            .color(kind_badge.1)
                            .shaping(text::Shaping::Advanced),
                    )
                    .padding([2, 6])
                    .style(move |_| flat_surface(kind_badge.2, 5.0.into())),
                    space::horizontal(),
                    button(
                        text("定位")
                            .size(10.0)
                            .color(ink3)
                            .shaping(text::Shaping::Advanced),
                    )
                    .padding([2, 5])
                    .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 5.0.into()))
                    .on_press(Message::Word(JumpToBlockId(rev.block_id.clone()))),
                ]
                .align_y(Alignment::Center)
                .width(Length::Fill),
            ]
            .spacing(6)
            .width(Length::Fill);

            if !rev.before_text.is_empty() {
                card = card.push(
                    row![
                        container(space().width(Length::Fixed(3.0)).height(Length::Fill))
                            .style(move |_| flat_surface(coral.scale_alpha(0.70), 2.0.into())),
                        container(
                            text(truncate_display_units(&rev.before_text, 64))
                                .size(10.5)
                                .color(coral)
                                .shaping(text::Shaping::Advanced),
                        )
                        .padding([4, 7])
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.coral_soft, 6.0.into())),
                    ]
                    .spacing(4)
                    .height(Length::Shrink)
                    .width(Length::Fill),
                );
            }
            if !rev.after_text.is_empty() {
                card = card.push(
                    row![
                        container(space().width(Length::Fixed(3.0)).height(Length::Fill))
                            .style(move |_| flat_surface(ok_green.scale_alpha(0.75), 2.0.into())),
                        container(
                            text(truncate_display_units(&rev.after_text, 64))
                                .size(10.5)
                                .color(ok_green)
                                .shaping(text::Shaping::Advanced),
                        )
                        .padding([4, 7])
                        .width(Length::Fill)
                        .style(move |_| flat_surface(ok_green_soft, 6.0.into())),
                    ]
                    .spacing(4)
                    .height(Length::Shrink)
                    .width(Length::Fill),
                );
            }
            card = card.push(
                row![
                    space::horizontal(),
                    button(
                        text("✓ 接受")
                            .size(10.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ok_green),
                    )
                    .padding([3, 9])
                    .style(move |_, status| {
                        let mut st = flat_button(p.bg_paper, ok_green_soft, ok_green, 6.0.into())(
                            &iced::Theme::Light,
                            status,
                        );
                        st.border = Border {
                            color: ok_green.scale_alpha(0.35),
                            width: 1.0,
                            radius: 6.0.into(),
                        };
                        st
                    })
                    .on_press(Message::Word(AcceptAiRevision(rev.id))),
                    button(
                        text("✕ 拒绝")
                            .size(10.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(coral),
                    )
                    .padding([3, 9])
                    .style(move |_, status| {
                        let mut st = flat_button(p.bg_paper, p.coral_soft, coral, 6.0.into())(
                            &iced::Theme::Light,
                            status,
                        );
                        st.border = Border {
                            color: coral.scale_alpha(0.30),
                            width: 1.0,
                            radius: 6.0.into(),
                        };
                        st
                    })
                    .on_press(Message::Word(RejectAiRevision(rev.id))),
                ]
                .spacing(6),
            );
            rev_sec = rev_sec.push(
                container(card)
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
        }
    } else {
        rev_sec = rev_sec.push(
            container(
                text("暂无待审阅的 AI 修订。侧边 AI 改写本文档时，逐段差异会自动出现在此处。")
                    .size(10.5)
                    .color(ink3)
                    .shaping(text::Shaping::Advanced),
            )
            .padding([9, 10])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_paper, 9.0.into())),
        );
    }

    content = content.push(rev_sec);

    // Subtle divider between AI Revisions and Comments
    content = content.push(
        container(space().width(Length::Fill).height(Length::Fixed(1.0)))
            .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.18), 0.0.into())),
    );

    // Section 2: Native OOXML Comments
    let mut cmt_sec = column![
        text(format!(
            "文档批注 ({} 未解决 / 共 {})",
            unresolved_comments,
            wd.document.comments.len()
        ))
        .size(11.5)
        .font(semibold_font())
        .color(ink2)
        .shaping(text::Shaping::Advanced),
        row![
            text_input("针对当前段落添加批注…", &wd.comment_draft)
                .size(11.5)
                .padding([5, 8])
                .style(paper_input_style(p))
                .on_input(|s| Message::Word(CommentDraftChanged(s)))
                .on_submit(Message::Word(AddComment)),
            button(
                text("添加")
                    .size(11.0)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([5, 9])
            .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 7.0.into()))
            .on_press_maybe((!wd.comment_draft.trim().is_empty()).then_some(Message::Word(AddComment))),
        ]
        .spacing(5)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    ]
    .spacing(7)
    .width(Length::Fill);

    if wd.document.comments.is_empty() {
        cmt_sec = cmt_sec.push(
            container(
                text("暂无批注。批注将以原生 word/comments.xml 随 .docx 保存。")
                    .size(10.5)
                    .color(ink3)
                    .shaping(text::Shaping::Advanced),
            )
            .padding([9, 10])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_paper, 9.0.into())),
        );
    } else {
        for c in &wd.document.comments {
            let resolved = c.resolved;
            let card = column![
                row![
                    text(&c.author)
                        .size(11.0)
                        .font(semibold_font())
                        .color(if resolved { ink3 } else { ink1 })
                        .shaping(text::Shaping::Advanced),
                    container(
                        text(format!("#{}", truncate_display_units(&c.block_id, 10)))
                            .size(9.5)
                            .font(mono_font())
                            .color(ink3),
                    )
                    .padding([1, 5])
                    .style(move |_| flat_surface(p.bg_tint_solid, 5.0.into())),
                    space::horizontal(),
                    button(
                        text("跳转")
                            .size(10.0)
                            .color(brand_deep)
                            .shaping(text::Shaping::Advanced),
                    )
                    .padding([2, 5])
                    .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, brand_deep, 5.0.into()))
                    .on_press(Message::Word(JumpToBlockId(c.block_id.clone()))),
                ]
                .spacing(5)
                .align_y(Alignment::Center)
                .width(Length::Fill),
                text(&c.text)
                    .size(11.5)
                    .font(ui_font())
                    .color(if resolved { ink3 } else { ink2 })
                    .shaping(text::Shaping::Advanced),
                row![
                    button(
                        text(if resolved { "✓ 已解决" } else { "标为已解决" })
                            .size(10.0)
                            .font(if resolved { semibold_font() } else { ui_font() })
                            .shaping(text::Shaping::Advanced)
                            .color(if resolved { ok_green } else { ink3 }),
                    )
                    .padding([2, 7])
                    .style(flat_button(
                        if resolved { ok_green_soft } else { p.bg_tint_solid },
                        p.bg_tint_hover,
                        ink1,
                        5.0.into(),
                    ))
                    .on_press(Message::Word(ToggleCommentResolved(c.id.clone()))),
                    space::horizontal(),
                    button(
                        text("删除")
                            .size(10.0)
                            .color(ink3)
                            .shaping(text::Shaping::Advanced),
                    )
                    .padding([2, 6])
                    .style(flat_button(Color::TRANSPARENT, p.coral_soft, coral, 5.0.into()))
                    .on_press(Message::Word(DeleteComment(c.id.clone()))),
                ]
                .align_y(Alignment::Center)
                .width(Length::Fill),
            ]
            .spacing(6)
            .width(Length::Fill);

            cmt_sec = cmt_sec.push(
                container(card)
                    .padding(10)
                    .width(Length::Fill)
                    .style(move |_| {
                        flat_surface(p.bg_paper, 10.0.into()).border(Border {
                            color: if resolved {
                                rgba(p.ink_4).scale_alpha(0.18)
                            } else {
                                rgba(p.brand).scale_alpha(0.28)
                            },
                            width: 1.0,
                            radius: 10.0.into(),
                        })
                    }),
            );
        }
    }

    content = content.push(cmt_sec);

    let panel = column![
        container(header).padding([10, 12]).width(Length::Fill),
        container(space().width(Length::Fill).height(Length::Fixed(1.0)))
            .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.16), 0.0.into())),
        paper_scroll(content, p).height(Length::Fill),
    ]
    .width(Length::Fill)
    .height(Length::Fill);

    container(panel)
        .width(Length::Fixed(272.0))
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
