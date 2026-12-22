use crate::{
    state::{AppRuntime, Message, NoteAction, Work, reference_only},
    theme::{Palette, flat_surface, paper_scroll, rgba},
    views::{
        right_panel::review::{cmd, line, source},
        semibold_font,
    },
};
use iced::{
    Alignment, Element, Length,
    widget::{column, container, row, rule, space, text},
};

pub(super) fn view(app: &AppRuntime, p: Palette) -> Option<Element<'_, Message>> {
    let d = &app.preview_review.book(&app.active_workspace())?.desk;
    if d.proposals.is_empty() || d.owner.as_ref() != Some(&app.main_draft_key()) {
        return None;
    }
    let action = |label: &str, w: Work, active| cmd(label, NoteAction::Work(w), active, p);
    let mut header = row![
        text("待确认建议")
            .font(semibold_font())
            .size(14.)
            .shaping(text::Shaping::Advanced)
            .color(rgba(p.ink_1)),
        line(format!("{} 条", d.proposals.len()), 12., p.ink_2),
        space::horizontal(),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    if d.proposals.iter().any(|s| s.pending) {
        header = header.push(action("停止生成", Work::Stop, false));
    }
    header = header.push(if d.folded {
        action("展开", Work::Show, false)
    } else {
        action("收起", Work::Fold, false)
    });
    let mut content = column![header].width(Length::Fill).spacing(6);
    if !d.folded {
        let mut items = column![].width(Length::Fill).spacing(7);
        for (i, s) in d.proposals.iter().enumerate() {
            let n = &s.note;
            if i > 0 {
                items = items.push(rule::horizontal(1));
            }
            items = items.push(line(source(n), 12., p.brand_deep));
            if !n.comment.is_empty() {
                items = items.push(line(format!("意见　{}", n.comment), 13., p.ink_1));
            }
            items = items.push(line(format!("原文　{}", n.quote.text), 13., p.ink_2));
            if let Some(v) = &s.replacement {
                items = items.push(line(format!("建议　{v}"), 14., p.brand_deep));
            }
            if s.pending {
                items = items.push(line("正在生成…", 12., p.ink_2))
            } else if !s.reason.is_empty() && s.reason != "手动修改" {
                items = items.push(line(
                    &s.reason,
                    12.,
                    if s.replacement.is_some() {
                        p.ink_2
                    } else {
                        p.ochre
                    },
                ));
            }
            let mut actions = row![
                action(
                    "定位原文",
                    if s.citations.is_empty() {
                        Work::Jump(Box::new(n.clone()))
                    } else {
                        Work::Rag(crate::state::RagAction::Open(
                            Box::new(n.clone()),
                            s.citations.clone(),
                            0,
                        ))
                    },
                    false
                ),
                space::horizontal()
            ]
            .spacing(6);
            if !s.citations.is_empty() {
                actions = actions.push(action("方案原句", Work::Jump(Box::new(n.clone())), false));
            }
            if !s.pending {
                actions = actions.push(action(
                    if s.replacement.is_some() {
                        "拒绝"
                    } else {
                        "移除"
                    },
                    Work::Reject(n.id.clone()),
                    false,
                ));
                if s.replacement.is_some() {
                    actions = actions.push(action(
                        if reference_only(&n.quote.path) {
                            "保存结论"
                        } else {
                            "接受修改"
                        },
                        Work::Accept(n.id.clone()),
                        true,
                    ));
                }
            }
            items = items.push(actions.align_y(Alignment::Center));
        }
        content = content.push(
            container(paper_scroll(items, p).height(Length::Shrink))
                .max_height((app.window_height * 0.28).clamp(100., 212.))
                .width(Length::Fill),
        );
    }
    Some(
        container(content)
            .id("chat-review-proposals")
            .width(Length::Fill)
            .padding([8, 14])
            .style(move |_| flat_surface(p.bg_paper, 8.0.into()))
            .into(),
    )
}
