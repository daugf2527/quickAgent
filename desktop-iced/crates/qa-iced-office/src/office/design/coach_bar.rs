//! Interactive AI Drawing Coach banner for Design Studio:
//! shows the current lesson step + one-click Demo / Ghost Trace / Red-Pen Critique / Submit Homework controls.

use crate::state::{DesignMessage, DesignStudioState, Message};
use crate::theme::*;
use crate::views::{semibold_font, ui_font};
use iced::widget::{button, container, row, space, text};
use iced::{Alignment, Element, Length, Padding};

pub(super) fn has_coach_layers(st: &DesignStudioState) -> bool {
    st.doc.layers.iter().any(|n| {
        n.name == st.coach.demo_layer_name
            || n.name == st.coach.practice_layer_name
            || n.name == st.coach.critique_layer_name
    })
}

pub(super) fn view_coach_bar<'a>(st: &'a DesignStudioState, p: Palette) -> Option<Element<'a, Message>> {
    if !st.coach.active && !has_coach_layers(st) {
        return None;
    }
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let demo_node = st
        .doc
        .layers
        .iter()
        .rev()
        .find(|n| n.name == st.coach.demo_layer_name);
    let demo_visible = demo_node.is_some_and(|n| n.visible);
    let demo_is_ghost = demo_node.is_some_and(|n| n.visible && n.opacity <= 0.35);
    let critique_visible = st
        .doc
        .layers
        .iter()
        .rev()
        .find(|n| n.name == st.coach.critique_layer_name)
        .is_some_and(|n| n.visible);

    let step_title = if st.coach.step_title.trim().is_empty() {
        "AI 绘画私教模式".to_owned()
    } else {
        st.coach.step_title.clone()
    };
    let instruction = if st.coach.instruction.trim().is_empty() {
        "先看 AI 示范动画，点「隐藏示范 · 我来画」亲手练习，画完点「交作业检查」获取红笔批改。".to_owned()
    } else {
        st.coach.instruction.clone()
    };

    let pill = |label: &'static str, active: bool, msg: Message| {
        button(
            text(label)
                .size(10.8)
                .font(if active { semibold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { brand_deep } else { ink2 }),
        )
        .padding([4, 9])
        .style(flat_button(
            if active { p.brand_soft } else { p.bg_paper },
            p.bg_tint_hover,
            ink1,
            7.0.into(),
        ))
        .on_press(msg)
    };

    let bar = row![
        container(
            text("私教")
                .size(10.5)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(p.brand_ink),
        )
        .padding([2, 7])
        .style(move |_| flat_surface(brand, 6.0.into())),
        text(step_title)
            .size(11.5)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        text(instruction)
            .size(11.0)
            .shaping(text::Shaping::Advanced)
            .color(ink2)
            .width(Length::Fill),
        space::horizontal().width(Length::Fixed(4.0)),
        pill(
            if demo_visible {
                "隐藏示范 · 我来画"
            } else {
                "显示 AI 示范"
            },
            !demo_visible,
            Message::Design(DesignMessage::CoachToggleDemo),
        ),
        pill(
            if demo_is_ghost {
                "关闭描红"
            } else {
                "18% 描红"
            },
            demo_is_ghost,
            Message::Design(DesignMessage::CoachToggleGhost),
        ),
        pill(
            if critique_visible {
                "隐藏红笔"
            } else {
                "看红笔批注"
            },
            critique_visible,
            Message::Design(DesignMessage::CoachToggleCritique),
        ),
        button(
            text("交作业请 AI 检查")
                .size(11.0)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(p.brand_ink),
        )
        .padding([4, 11])
        .style(flat_button(brand, brand_deep, p.brand_ink, 7.0.into()))
        .on_press(Message::Design(DesignMessage::CoachSubmitHomework)),
        button(
            text("×")
                .size(12.0)
                .font(semibold_font())
                .color(rgba(p.ink_3)),
        )
        .padding([2, 6])
        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 6.0.into()))
        .on_press(Message::Design(DesignMessage::CoachDismiss)),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    Some(
        container(bar)
            .height(Length::Fixed(34.0))
            .width(Length::Fill)
            .padding(Padding::from([0, 12]))
            .align_y(Alignment::Center)
            .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()))
            .into(),
    )
}
