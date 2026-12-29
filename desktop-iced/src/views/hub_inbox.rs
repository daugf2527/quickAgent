//! Pure-Paper + Soft-Ceramic UI views for:
//! - Clickable in-app Hub notification cards (jump directly to chat room or Task Inbox)
//! - Hub chat message right-click context menu ("交给我的 AI（带上下文）", "收入任务收件箱", "复制")
//! - Hub right-drawer Task Inbox & Digital Employee Whitelist panel

use crate::{
    app::Hub,
    icons::{UiIcon, ui_icon},
    state::{HubAction as A, Message},
    theme::*,
    views::{bold_font, semibold_font, ui_font},
    widgets::leaf_dot,
};
use quickagent_bridge::hub_inbox::{DelegationPolicy, InboxStatus};
use iced::{
    Alignment, Border, Color, Element, Length, Padding, Shadow, Vector, mouse,
    widget::{button, column, container, mouse_area, opaque, row, space, text, text_input},
};

fn small_pill<'a>(label: impl Into<String>, bg: Color, fg: Color) -> Element<'a, Message> {
    container(
        text(label.into())
            .size(10.0)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([2, 7])
    .style(move |_| flat_surface(bg, 999.0.into()))
    .into()
}

fn action_btn<'a>(
    label: impl Into<String>,
    icon: Option<UiIcon>,
    event: A,
    bg: Color,
    hover: Color,
    fg: Color,
    bordered: bool,
    p: Palette,
) -> Element<'a, Message> {
    let mut inner = row![].spacing(4).align_y(Alignment::Center);
    if let Some(ic) = icon {
        inner = inner.push(ui_icon(ic, 12.0, fg));
    }
    inner = inner.push(
        text(label.into())
            .size(11.5)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    );
    let border_c = rgba(p.ink_4).scale_alpha(0.22);
    button(inner)
        .padding([5, 9])
        .style(move |theme, status| {
            let mut st = flat_button(bg, hover, fg, 8.0.into())(theme, status);
            if bordered {
                st.border.color = border_c;
                st.border.width = 1.0;
            }
            st
        })
        .on_press(Message::Hub(event))
        .into()
}

/// Top-right clickable in-app notification stack when Hub messages, observer suggestions,
/// inbox tasks, or control requests arrive while the user is working outside that chat.
pub(crate) fn view_hub_notifications(h: &Hub, p: Palette) -> Option<Element<'_, Message>> {
    if h.notifications.is_empty() {
        return None;
    }
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let border_c = rgba(p.ink_4).scale_alpha(0.24);

    let mut stack_col = column![].spacing(8).width(Length::Fixed(336.0));
    for notif in h.notifications.iter().take(3) {
        let is_ctrl = notif.control_request.is_some();
        let accent = if is_ctrl { coral } else { brand };

        let header = row![
            leaf_dot(7.0, accent),
            text(&notif.title)
                .size(12.5)
                .font(bold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            space::horizontal(),
            button(
                container(ui_icon(UiIcon::Close, 12.0, ink3))
                    .width(Length::Fixed(20.0))
                    .height(Length::Fixed(20.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .padding(0)
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink2, 6.0.into()))
            .on_press(Message::Hub(A::NotifDismiss(notif.id.clone()))),
        ]
        .spacing(7)
        .align_y(Alignment::Center);

        let mut body_col = column![
            header,
            text(&notif.body)
                .size(12.0)
                .line_height(1.4)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        ]
        .spacing(5)
        .width(Length::Fill);

        if let Some((gid, _)) = &notif.control_request {
            body_col = body_col.push(
                row![
                    action_btn(
                        "同意操控",
                        Some(UiIcon::Check),
                        A::ShareGrantControl {
                            guest_id: gid.clone(),
                            allowed: true,
                        },
                        brand,
                        brand_deep,
                        p.brand_ink,
                        false,
                        p,
                    ),
                    action_btn(
                        "拒绝",
                        None,
                        A::ShareDismissRequest(gid.clone()),
                        p.bg_tint_solid,
                        p.bg_tint_hover,
                        ink2,
                        true,
                        p,
                    ),
                    space::horizontal(),
                    text("点击卡片进入")
                        .size(10.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        } else {
            body_col = body_col.push(
                row![
                    text(if notif.open_inbox {
                        "点击查看任务收件箱 →"
                    } else {
                        "点击进入 Hub 聊天 →"
                    })
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
                ]
                .align_y(Alignment::Center),
            );
        }

        let card = opaque(
            mouse_area(
                container(body_col)
                    .padding([10, 12])
                    .width(Length::Fill)
                    .style(move |_| container::Style {
                        background: Some(p.bg_paper.into()),
                        border: Border {
                            color: if is_ctrl {
                                coral.scale_alpha(0.45)
                            } else {
                                border_c
                            },
                            width: 1.0,
                            radius: 13.0.into(),
                        },
                        shadow: Shadow {
                            color: Color::BLACK.scale_alpha(0.16),
                            offset: Vector::new(0.0, 6.0),
                            blur_radius: 18.0,
                        },
                        ..Default::default()
                    }),
            )
            .on_press(Message::Hub(A::NotifClick(notif.id.clone())))
            .interaction(mouse::Interaction::Pointer),
        );
        stack_col = stack_col.push(card);
    }

    Some(
        container(stack_col)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::End)
            .align_y(Alignment::Start)
            .padding(Padding {
                top: 14.0,
                right: 16.0,
                bottom: 0.0,
                left: 0.0,
            })
            .into(),
    )
}

/// Floating right-click context menu over any Hub chat message.
pub(crate) fn view_msg_context_menu(h: &Hub, p: Palette) -> Option<Element<'_, Message>> {
    if !h.open {
        return None;
    }
    let menu = h.msg_menu.as_ref()?;
    let ink1 = rgba(p.ink_1);
    let brand_deep = rgba(p.brand_deep);
    let border_c = rgba(p.ink_4).scale_alpha(0.24);
    let seq = menu.seq;

    let menu_item = |label: &'static str, icon: UiIcon, fg: Color, event: A| {
        button(
            row![
                ui_icon(icon, 13.5, fg),
                text(label)
                    .size(12.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(fg),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .padding([7, 10])
        .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, fg, 8.0.into()))
        .on_press(Message::Hub(event))
    };

    let popup = opaque(
        container(
            column![
                menu_item(
                    "交给我的 AI（带上下文）",
                    UiIcon::ArrowRight,
                    brand_deep,
                    A::HandToAi(seq),
                ),
                menu_item(
                    "收入任务收件箱",
                    UiIcon::Plus,
                    ink1,
                    A::SaveMsgToInbox(seq),
                ),
                container(space())
                    .width(Length::Fill)
                    .height(Length::Fixed(1.0))
                    .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.16), 0.0.into())),
                menu_item("复制消息内容", UiIcon::Copy, ink1, A::CopyMsg(seq)),
            ]
            .spacing(2)
            .width(Length::Fixed(208.0)),
        )
        .padding(6)
        .style(move |_| container::Style {
            background: Some(p.bg_paper.into()),
            border: Border {
                color: border_c,
                width: 1.0,
                radius: 12.0.into(),
            },
            shadow: Shadow {
                color: Color::BLACK.scale_alpha(0.20),
                offset: Vector::new(0.0, 8.0),
                blur_radius: 24.0,
            },
            ..Default::default()
        }),
    );

    let left = menu.anchor.x.max(12.0);
    let top = menu.anchor.y.max(12.0);
    Some(
        mouse_area(
            container(popup)
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(Padding {
                    top,
                    right: 12.0,
                    bottom: 12.0,
                    left,
                }),
        )
        .on_press(Message::Hub(A::CloseMsgMenu))
        .on_right_press(Message::Hub(A::CloseMsgMenu))
        .into(),
    )
}

/// Task Inbox + Digital Employee Whitelist content rendered inside Hub's right drawer.
pub(crate) fn view_inbox_panel<'a>(h: &'a Hub, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let border_c = rgba(p.ink_4).scale_alpha(0.18);

    let card = |inner: Element<'a, Message>| -> Element<'a, Message> {
        container(inner)
            .padding(11)
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(p.bg_paper.into()),
                border: Border {
                    color: border_c,
                    width: 1.0,
                    radius: 12.0.into(),
                },
                ..Default::default()
            })
            .into()
    };

    let active_tasks: Vec<_> = h
        .inbox
        .tasks
        .iter()
        .filter(|t| t.status != InboxStatus::Dismissed)
        .take(20)
        .collect();

    let mut inbox_col = column![
        row![
            text("任务收件箱")
                .size(13.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            space::horizontal(),
            small_pill(
                format!("{} 待处理", h.pending_inbox_count()),
                if h.pending_inbox_count() > 0 {
                    p.brand_soft
                } else {
                    p.bg_tint_solid
                },
                if h.pending_inbox_count() > 0 {
                    brand_deep
                } else {
                    ink3
                },
            ),
        ]
        .align_y(Alignment::Center),
        text("所有外部派单与右键收藏先入箱；可人工确认，也可由白名单数字员工 AI 自动审阅接单。")
            .size(11.0)
            .line_height(1.4)
            .shaping(text::Shaping::Advanced)
            .color(ink3),
    ]
    .spacing(8);

    if active_tasks.is_empty() {
        inbox_col = inbox_col.push(
            container(
                text("收件箱为空。右键任意 Hub 聊天消息可「交给 AI」或「收入收件箱」。")
                    .size(11.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([12, 8])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into())),
        );
    }

    for item in active_tasks {
        let (st_label, st_bg, st_fg) = match item.status {
            InboxStatus::Pending => ("待确认", p.brand_soft, brand_deep),
            InboxStatus::AiReviewing => ("AI 审阅中", p.brand_soft, brand_deep),
            InboxStatus::Running => ("执行中", p.brand_soft, brand_deep),
            InboxStatus::NeedsHuman => ("需人工确认", p.coral_soft, coral),
            InboxStatus::Completed => ("已完成", p.bg_tint_solid, ink2),
            InboxStatus::Dismissed => ("已忽略", p.bg_tint_solid, ink3),
        };
        let mut tcol = column![
            row![
                small_pill(st_label, st_bg, st_fg),
                text(format!("{} · {}", item.sender_name, item.room_name))
                    .size(11.0)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            text(&item.text)
                .size(12.0)
                .line_height(1.45)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        ]
        .spacing(6);

        if let Some(summary) = &item.result_summary
            && !summary.trim().is_empty()
        {
            tcol = tcol.push(
                container(
                    text(summary)
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .padding([5, 8])
                .width(Length::Fill)
                .style(move |_| flat_surface(p.brand_mist, 7.0.into())),
            );
        }

        let mut actions = row![].spacing(6).align_y(Alignment::Center);
        if matches!(item.status, InboxStatus::Pending | InboxStatus::NeedsHuman) {
            actions = actions
                .push(action_btn(
                    "确认交给 AI",
                    Some(UiIcon::ArrowRight),
                    A::InboxExecute {
                        id: item.id.clone(),
                        auto_send: true,
                    },
                    brand,
                    brand_deep,
                    p.brand_ink,
                    false,
                    p,
                ))
                .push(action_btn(
                    "放草稿",
                    None,
                    A::InboxExecute {
                        id: item.id.clone(),
                        auto_send: false,
                    },
                    p.bg_tint_solid,
                    p.bg_tint_hover,
                    ink1,
                    true,
                    p,
                ))
                .push(action_btn(
                    "忽略",
                    None,
                    A::InboxDismiss(item.id.clone()),
                    Color::TRANSPARENT,
                    p.bg_tint_hover,
                    ink3,
                    false,
                    p,
                ));
        } else if item.status == InboxStatus::Completed && !item.replied {
            actions = actions.push(action_btn(
                "回发结论到聊天",
                Some(UiIcon::ArrowUp),
                A::InboxReply(item.id.clone()),
                p.brand_soft,
                p.bg_tint_hover,
                brand_deep,
                false,
                p,
            ));
        }
        tcol = tcol.push(actions);

        inbox_col = inbox_col.push(
            container(tcol)
                .padding(10)
                .width(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(p.bg_tint_panel.into()),
                    border: Border {
                        color: border_c,
                        width: 1.0,
                        radius: 10.0.into(),
                    },
                    ..Default::default()
                }),
        );
    }

    // Digital Employee Whitelist (Human Confirm vs AI Auto-Review)
    let mut policy_col = column![
        text("数字员工授权白名单")
            .size(13.0)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        text("决定同事发来任务时是「人工确认」还是由你的本机 AI「自动审阅接单」（风险操作仍退回人工）。")
            .size(11.0)
            .line_height(1.4)
            .shaping(text::Shaping::Advanced)
            .color(ink3),
        row![
            container(
                text_input("输入同事账号名", &h.policy_input)
                    .size(12.0)
                    .padding([6, 9])
                    .style(borderless_input(p))
                    .on_input(|v| Message::Hub(A::PolicyColleagueInput(v))),
            )
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(p.bg_tint_solid.into()),
                border: Border {
                    color: border_c,
                    width: 1.0,
                    radius: 8.0.into(),
                },
                ..Default::default()
            }),
            action_btn(
                "允许 AI 接单",
                Some(UiIcon::Plus),
                A::PolicySet {
                    colleague: h.policy_input.clone(),
                    ai_auto: true,
                },
                p.brand_soft,
                p.bg_tint_hover,
                brand_deep,
                false,
                p,
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    ]
    .spacing(8);

    if h.policy.colleagues.is_empty() {
        policy_col = policy_col.push(
            text("当前所有同事均为「人工确认」（默认最安全）。")
                .size(11.0)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
    } else {
        for (name, pol) in &h.policy.colleagues {
            let is_ai = *pol == DelegationPolicy::AiAutoReview;
            policy_col = policy_col.push(
                container(
                    row![
                        text(name)
                            .size(12.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        space::horizontal(),
                        action_btn(
                            if is_ai { "AI 自动审阅" } else { "人工确认" },
                            None,
                            A::PolicySet {
                                colleague: name.clone(),
                                ai_auto: !is_ai,
                            },
                            if is_ai { p.brand_soft } else { p.bg_tint_solid },
                            p.bg_tint_hover,
                            if is_ai { brand_deep } else { ink2 },
                            !is_ai,
                            p,
                        ),
                        button(
                            text("×")
                                .size(12.0)
                                .font(ui_font())
                                .color(ink3),
                        )
                        .padding([3, 6])
                        .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink3, 6.0.into()))
                        .on_press(Message::Hub(A::PolicyRemove(name.clone()))),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
            );
        }
    }

    column![card(inbox_col.into()), card(policy_col.into())]
        .spacing(12)
        .width(Length::Fill)
        .into()
}
