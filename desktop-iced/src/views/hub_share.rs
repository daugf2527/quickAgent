//! Pure-Paper + Soft-Ceramic UI views for Hub live session sharing:
//! - Host floating top status & kill-switch bar over main chat
//! - Room live-share discovery banner cards
//! - Guest live collaborative session stage (Observe & Remote Control)

use crate::{
    app::Hub,
    icons::{UiIcon, ui_icon},
    state::{HubAction as A, HubRoom, HubShareMode, Message},
    theme::*,
    views::{bold_font, mono_font, semibold_font},
    widgets::leaf_dot,
};
use iced::{
    Alignment, Border, Color, Element, Length, Padding, Shadow, Vector,
    widget::{button, column, container, opaque, row, scrollable, space, text, text_input},
};

fn share_pill<'a>(label: impl Into<String>, bg: Color, fg: Color) -> Element<'a, Message> {
    container(
        text(label.into())
            .size(10.5)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([2, 8])
    .style(move |_| flat_surface(bg, 999.0.into()))
    .into()
}

fn share_btn<'a>(
    label: impl Into<String>,
    icon: Option<UiIcon>,
    event: A,
    bg: Color,
    hover: Color,
    fg: Color,
    bordered: bool,
    p: Palette,
) -> Element<'a, Message> {
    let mut inner = row![].spacing(5).align_y(Alignment::Center);
    if let Some(ic) = icon {
        inner = inner.push(ui_icon(ic, 13.0, fg));
    }
    inner = inner.push(
        text(label.into())
            .size(12.0)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    );
    let border_c = rgba(p.ink_4).scale_alpha(0.24);
    button(inner)
        .padding([6, 11])
        .style(move |theme, status| {
            let mut st = flat_button(bg, hover, fg, 9.0.into())(theme, status);
            if bordered {
                st.border.color = border_c;
                st.border.width = 1.0;
            }
            st
        })
        .on_press(Message::Hub(event))
        .into()
}

/// Always-visible floating top status bar over main chat while Host is actively sharing.
/// Gives the Host live visibility of remote viewers, live typing previews, inline control
/// approval, mode toggle, and a one-click kill-switch even after closing the Hub modal.
pub(crate) fn view_host_share_overlay(h: &Hub, p: Palette) -> Option<Element<'_, Message>> {
    let host = h.host_share.as_ref()?;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let is_control = host.mode == HubShareMode::Control;
    let accent = if is_control { coral } else { brand };
    let badge_bg = if is_control { p.coral_soft } else { p.brand_soft };
    let badge_fg = if is_control { coral } else { brand_deep };

    let mut top_row = row![
        leaf_dot(7.5, accent),
        share_pill(
            if is_control {
                "实时共享 · 协作操控中"
            } else {
                "实时共享 · 仅观看"
            },
            badge_bg,
            badge_fg,
        ),
        text(format!(
            "「{}」· {} 位同事在线",
            host.room_name,
            host.guests.len()
        ))
        .size(12.0)
        .font(semibold_font())
        .shaping(text::Shaping::Advanced)
        .color(ink1),
        space::horizontal(),
        share_btn(
            if is_control { "切回仅观看" } else { "允许协作" },
            None,
            A::ShareSetMode(if is_control {
                HubShareMode::Observe
            } else {
                HubShareMode::Control
            }),
            p.bg_tint_solid,
            p.bg_tint_hover,
            ink1,
            true,
            p,
        ),
        share_btn(
            "结束共享",
            Some(UiIcon::Close),
            A::ShareStop,
            coral,
            coral,
            p.brand_ink,
            false,
            p,
        ),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if host.guests.is_empty() && host.connected {
        top_row = row![
            leaf_dot(7.5, accent),
            share_pill(
                if is_control {
                    "实时共享 · 协作操控中"
                } else {
                    "实时共享 · 仅观看"
                },
                badge_bg,
                badge_fg,
            ),
            text(format!("已共享到「{}」· 等待同事进入", host.room_name))
                .size(12.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            space::horizontal(),
            share_btn(
                if is_control { "切回仅观看" } else { "允许协作" },
                None,
                A::ShareSetMode(if is_control {
                    HubShareMode::Observe
                } else {
                    HubShareMode::Control
                }),
                p.bg_tint_solid,
                p.bg_tint_hover,
                ink1,
                true,
                p,
            ),
            share_btn(
                "结束共享",
                Some(UiIcon::Close),
                A::ShareStop,
                coral,
                coral,
                p.brand_ink,
                false,
                p,
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
    }

    let mut card_col = column![top_row].spacing(7);

    if let Some((_, preview)) = &host.remote_draft {
        card_col = card_col.push(
            container(
                row![
                    leaf_dot(6.0, brand),
                    text(preview)
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([5, 10])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.brand_mist, 8.0.into())),
        );
    }

    for (gid, gname) in &host.pending_requests {
        card_col = card_col.push(
            container(
                row![
                    text(format!("「{gname}」申请协作操控你的当前会话"))
                        .size(12.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    share_btn(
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
                    share_btn(
                        "拒绝",
                        None,
                        A::ShareDismissRequest(gid.clone()),
                        p.bg_tint_solid,
                        p.bg_tint_hover,
                        ink2,
                        true,
                        p,
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([6, 10])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.coral_soft, 9.0.into())),
        );
    }

    let border_c = if is_control {
        coral.scale_alpha(0.45)
    } else {
        brand.scale_alpha(0.35)
    };
    let bar = opaque(
        container(card_col)
            .padding([10, 14])
            .width(Length::Fixed(680.0))
            .style(move |_| container::Style {
                background: Some(p.bg_paper.into()),
                border: Border {
                    color: border_c,
                    width: 1.2,
                    radius: 14.0.into(),
                },
                shadow: Shadow {
                    color: Color::BLACK.scale_alpha(0.14),
                    offset: Vector::new(0.0, 6.0),
                    blur_radius: 18.0,
                },
                ..Default::default()
            }),
    );

    Some(
        container(bar)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Start)
            .padding(Padding {
                top: 10.0,
                right: 16.0,
                bottom: 0.0,
                left: 16.0,
            })
            .into(),
    )
}

/// Live session share strip rendered at the top of a Hub room when members are sharing.
pub(crate) fn view_room_share_cards<'a>(
    h: &'a Hub,
    room: &'a HubRoom,
    p: Palette,
) -> Option<Element<'a, Message>> {
    if room.shares.is_empty() {
        return None;
    }
    let me = h.device.as_ref().map(|d| d.id.as_str()).unwrap_or("");
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let mut list = column![].spacing(6).width(Length::Fill);
    for sh in &room.shares {
        let is_mine = sh.host_id == me;
        let is_control = sh.mode == HubShareMode::Control;
        let mut r = row![
            leaf_dot(7.0, if is_control { coral } else { brand }),
            share_pill(
                if is_control { "可协作操控" } else { "仅观看" },
                if is_control { p.coral_soft } else { p.brand_soft },
                if is_control { coral } else { brand_deep },
            ),
            text(format!("{} 共享了会话「{}」", sh.host_name, sh.title))
                .size(12.5)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill);

        if !sh.workspace.is_empty() {
            r = r.push(
                text(&sh.workspace)
                    .size(11.0)
                    .font(mono_font())
                    .color(ink3),
            );
        }
        r = r.push(space::horizontal());
        if is_mine {
            r = r.push(share_btn(
                "结束共享",
                Some(UiIcon::Close),
                A::ShareStop,
                coral,
                coral,
                p.brand_ink,
                false,
                p,
            ));
        } else {
            r = r.push(share_btn(
                if is_control { "进入协作" } else { "进入观看" },
                Some(UiIcon::ArrowRight),
                A::ShareJoin {
                    room_id: room.id.clone(),
                    share_id: sh.share_id.clone(),
                },
                brand,
                brand_deep,
                p.brand_ink,
                false,
                p,
            ));
        }

        list = list.push(
            container(r)
                .padding([7, 14])
                .width(Length::Fill)
                .style(move |_| flat_surface(p.brand_mist, 0.0.into())),
        );
    }

    Some(list.into())
}

/// Guest live collaborative view rendered inside the Hub center stage.
pub(crate) fn view_guest_share_stage(h: &Hub, p: Palette) -> Element<'_, Message> {
    let Some(guest) = h.guest_share.as_ref() else {
        return space().into();
    };
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let border_c = rgba(p.ink_4).scale_alpha(0.22);

    let running = guest.snapshot.status == "running";
    let header = row![
        share_btn(
            "返回聊天",
            None,
            A::ShareLeave,
            p.bg_tint_solid,
            p.bg_tint_hover,
            ink1,
            true,
            p,
        ),
        share_pill(
            if guest.can_control {
                "协作操控已授权"
            } else {
                "仅观看"
            },
            if guest.can_control {
                p.coral_soft
            } else {
                p.brand_soft
            },
            if guest.can_control { coral } else { brand_deep },
        ),
        container(
            column![
                text(format!("{} · {}", guest.host_name, guest.title))
                    .size(13.5)
                    .font(bold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text(if guest.workspace.is_empty() {
                    guest.status_msg.clone()
                } else {
                    format!("工作区 {} · {}", guest.workspace, guest.status_msg)
                })
                .size(11.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            ]
            .spacing(1)
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .clip(true),
        if running {
            share_pill("AI 执行中", p.brand_soft, brand_deep)
        } else {
            share_pill("实时同步", p.bg_tint_solid, ink2)
        },
    ]
    .spacing(10)
    .padding(Padding::from([10, 16]))
    .align_y(Alignment::Center);

    let mut feed = column![]
        .spacing(12)
        .padding(Padding::from([14, 18]))
        .width(Length::Fill);

    if guest.snapshot.blocks.is_empty() {
        feed = feed.push(
            container(
                text("已接入实时会话，等待对方对话内容同步…")
                    .size(13.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([36, 12])
            .width(Length::Fill)
            .align_x(Alignment::Center),
        );
    }

    for blk in &guest.snapshot.blocks {
        match blk.role.as_str() {
            "user" => {
                let bubble = container(
                    column![
                        text(&blk.label)
                            .size(10.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                        text(&blk.text)
                            .size(13.0)
                            .line_height(1.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                    ]
                    .spacing(4),
                )
                .padding([9, 13])
                .max_width(540.0)
                .style(move |_| container::Style {
                    background: Some(p.brand_mist.into()),
                    border: Border {
                        color: brand.scale_alpha(0.24),
                        width: 1.0,
                        radius: 13.0.into(),
                    },
                    ..Default::default()
                });
                feed = feed.push(row![space::horizontal(), bubble].width(Length::Fill));
            }
            "tool" => {
                let st_bg = if blk.status == "running" {
                    p.brand_soft
                } else if blk.status == "error" || blk.status == "failed" {
                    p.coral_soft
                } else {
                    p.bg_tint_solid
                };
                let st_fg = if blk.status == "running" {
                    brand_deep
                } else if blk.status == "error" || blk.status == "failed" {
                    coral
                } else {
                    ink2
                };
                let mut tcol = column![
                    row![
                        share_pill(&blk.label, st_bg, st_fg),
                        text(&blk.status)
                            .size(10.5)
                            .font(mono_font())
                            .color(ink3),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                ]
                .spacing(4);
                if !blk.text.trim().is_empty() {
                    tcol = tcol.push(
                        text(&blk.text)
                            .size(11.5)
                            .font(mono_font())
                            .color(ink2),
                    );
                }
                feed = feed.push(
                    container(tcol)
                        .padding([7, 11])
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
            "error" => {
                feed = feed.push(
                    container(
                        text(&blk.text)
                            .size(12.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(coral),
                    )
                    .padding([8, 12])
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.coral_soft, 10.0.into())),
                );
            }
            _ => {
                let mut acol = column![
                    row![
                        text(&blk.label)
                            .size(11.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                        if blk.streaming {
                            share_pill("生成中…", p.brand_soft, brand_deep)
                        } else {
                            space().width(0).into()
                        },
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                    text(&blk.text)
                        .size(13.0)
                        .line_height(1.55)
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                ]
                .spacing(5);
                if blk.text.is_empty() {
                    acol = acol.push(text("…").size(12.0).color(ink3));
                }
                feed = feed.push(
                    container(acol)
                        .padding([10, 14])
                        .width(Length::Fill)
                        .style(move |_| container::Style {
                            background: Some(p.bg_tint_solid.into()),
                            border: Border {
                                color: border_c,
                                width: 1.0,
                                radius: 13.0.into(),
                            },
                            ..Default::default()
                        }),
                );
            }
        }
    }

    let mut stage = column![
        header,
        container(space())
            .width(Length::Fill)
            .height(Length::Fixed(1.0))
            .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.16), 0.0.into())),
        scrollable(feed)
            .anchor_bottom()
            .width(Length::Fill)
            .height(Length::Fill),
    ]
    .width(Length::Fill)
    .height(Length::Fill);

    // Live typing indicators from Host or other collaborators.
    let typing_text = if !guest.snapshot.host_draft.trim().is_empty() {
        Some(format!(
            "{} 正在输入：{}",
            guest.host_name, guest.snapshot.host_draft
        ))
    } else {
        guest
            .remote_draft
            .as_ref()
            .map(|(who, t)| format!("{who} 正在输入：{t}"))
    };
    if let Some(typing) = typing_text {
        stage = stage.push(
            container(
                row![
                    leaf_dot(6.0, brand),
                    text(typing)
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([5, 16])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.brand_mist, 0.0.into())),
        );
    }

    // Bottom interaction bar: either Request Control (Observe) or Live Control Composer.
    let footer: Element<'_, Message> = if guest.can_control {
        let mut input = text_input("输入指令，实时同步并发送到对方会话执行…", &guest.draft)
            .size(13.0)
            .padding([9, 12])
            .style(borderless_input(p))
            .on_input(|v| Message::Hub(A::ShareGuestDraft(v)))
            .on_submit(Message::Hub(A::ShareGuestSend));
        let _ = &mut input;
        let can_send = !guest.draft.trim().is_empty();
        let mut bar_row = row![
            container(input)
                .width(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(p.bg_tint_solid.into()),
                    border: Border {
                        color: border_c,
                        width: 1.0,
                        radius: 10.0.into(),
                    },
                    ..Default::default()
                }),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if running {
            bar_row = bar_row.push(share_btn(
                "停止",
                None,
                A::ShareGuestStop,
                coral,
                coral,
                p.brand_ink,
                false,
                p,
            ));
        }
        bar_row = bar_row.push(
            button(
                row![
                    ui_icon(
                        UiIcon::ArrowUp,
                        13.0,
                        if can_send { p.brand_ink } else { rgba(p.ink_4) },
                    ),
                    text(if running { "插话" } else { "发送" })
                        .size(12.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(if can_send { p.brand_ink } else { rgba(p.ink_4) }),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .padding([8, 14])
            .style(flat_button(
                if can_send { brand } else { p.bg_tint_solid },
                if can_send { brand_deep } else { p.bg_tint_solid },
                if can_send { p.brand_ink } else { rgba(p.ink_4) },
                10.0.into(),
            ))
            .on_press_maybe(can_send.then_some(Message::Hub(A::ShareGuestSend))),
        );

        container(
            column![
                bar_row,
                text("你输入的内容会实时同步给分享方查看；高危工具审批权始终保留在分享方本机。")
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(6),
        )
        .padding([10, 16])
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(p.bg_paper.into()),
            border: Border {
                color: border_c,
                width: 1.0,
                radius: 0.0.into(),
            },
            ..Default::default()
        })
        .into()
    } else {
        container(
            column![
                row![
                    container(
                        text_input("仅观看模式：可在此给对方发建议/消息（对方会弹通知窗）…", &guest.observe_draft)
                            .size(12.5)
                            .padding([8, 11])
                            .style(borderless_input(p))
                            .on_input(|v| Message::Hub(A::ShareObserveDraft(v)))
                            .on_submit(Message::Hub(A::ShareObserveSend)),
                    )
                    .width(Length::Fill)
                    .style(move |_| container::Style {
                        background: Some(p.bg_paper.into()),
                        border: Border {
                            color: border_c,
                            width: 1.0,
                            radius: 9.0.into(),
                        },
                        ..Default::default()
                    }),
                    share_btn(
                        "发消息",
                        Some(UiIcon::ArrowUp),
                        A::ShareObserveSend,
                        p.brand_soft,
                        p.bg_tint_hover,
                        brand_deep,
                        false,
                        p,
                    ),
                    share_btn(
                        if guest.requested_control {
                            "已申请操控"
                        } else {
                            "申请操控权"
                        },
                        Some(UiIcon::ArrowRight),
                        A::ShareRequestControl,
                        brand,
                        brand_deep,
                        p.brand_ink,
                        false,
                        p,
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                text("只读模式不会干扰对方执行；发出的消息会以应用内通知弹窗提醒对方，点击即进入聊天。")
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(6),
        )
        .padding([10, 16])
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()))
        .into()
    };

    stage = stage.push(footer);
    stage.into()
}
