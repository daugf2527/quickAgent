//! QuickAgent Hub v2 — Pure-Paper + Soft-Ceramic collaboration & meeting UI.

use crate::{
    app::Hub,
    icons::{UiIcon, ui_icon},
    state::{HubAction as A, HubMeeting, HubPanelTab, HubRoom, HubShareMode, Message},
    theme::*,
    views::{bold_font, mono_font, semibold_font, ui_font},
    widgets::leaf_dot,
};
use std::time::{SystemTime, UNIX_EPOCH};
use iced::{
    Alignment, Background, Border, Color, Element, Length, Padding, Shadow, Vector, mouse,
    widget::{
        button, column, container, mouse_area, opaque, row, scrollable, space, text, text_editor,
        text_input,
    },
};

#[derive(Clone, Copy)]
enum BtnKind {
    Primary,
    Soft,
    Secondary,
    Danger,
    DangerSoft,
    Ghost,
}

fn btn<'a>(
    label: impl Into<String>,
    icon: Option<UiIcon>,
    event: A,
    enabled: bool,
    kind: BtnKind,
    p: Palette,
) -> Element<'a, Message> {
    let (bg, hover, fg) = if !enabled {
        (p.bg_tint_solid, p.bg_tint_solid, rgba(p.ink_4))
    } else {
        match kind {
            BtnKind::Primary => (rgba(p.brand), rgba(p.brand_deep), p.brand_ink),
            BtnKind::Soft => (p.brand_soft, p.bg_tint_hover, rgba(p.brand_deep)),
            BtnKind::Secondary => (p.bg_tint_solid, p.bg_tint_hover, rgba(p.ink_1)),
            BtnKind::Danger => (rgba(p.coral), rgba(p.coral), p.brand_ink),
            BtnKind::DangerSoft => (p.coral_soft, p.coral_soft, rgba(p.coral)),
            BtnKind::Ghost => (Color::TRANSPARENT, p.bg_tint_hover, rgba(p.ink_2)),
        }
    };
    let font = match kind {
        BtnKind::Primary | BtnKind::Soft | BtnKind::Danger | BtnKind::DangerSoft => semibold_font(),
        BtnKind::Secondary | BtnKind::Ghost => ui_font(),
    };
    let mut content = row![]
        .spacing(6)
        .align_y(Alignment::Center);
    if let Some(ic) = icon {
        content = content.push(ui_icon(ic, 13.5, fg));
    }
    content = content.push(
        text(label.into())
            .size(12.5)
            .font(font)
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    );
    let has_border = enabled && matches!(kind, BtnKind::Secondary);
    let border_c = rgba(p.ink_4).scale_alpha(0.22);
    button(content)
        .padding([7, 12])
        .style(move |_theme, status| {
            let mut st = flat_button(bg, hover, fg, 9.0.into())(_theme, status);
            if has_border {
                st.border.color = border_c;
                st.border.width = 1.0;
            }
            st
        })
        .on_press_maybe(enabled.then_some(Message::Hub(event)))
        .into()
}

fn hairline_v<'a>(p: Palette) -> Element<'a, Message> {
    let c = rgba(p.ink_4).scale_alpha(0.16);
    container(space())
        .width(Length::Fixed(1.0))
        .height(Length::Fill)
        .style(move |_| flat_surface(c, 0.0.into()))
        .into()
}

fn hairline_h<'a>(p: Palette) -> Element<'a, Message> {
    let c = rgba(p.ink_4).scale_alpha(0.16);
    container(space())
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .style(move |_| flat_surface(c, 0.0.into()))
        .into()
}

fn pill<'a>(
    label: impl Into<String>,
    bg: Color,
    fg: Color,
) -> Element<'a, Message> {
    container(
        text(label.into())
            .size(10.5)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([2, 7])
    .style(move |_| flat_surface(bg, 999.0.into()))
    .into()
}

fn avatar<'a>(name: &str, size: f32, active: bool, p: Palette) -> Element<'a, Message> {
    let initial: String = name
        .trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "H".into());
    let (bg, fg) = if active {
        (rgba(p.brand), p.brand_ink)
    } else {
        (p.brand_soft, rgba(p.brand_deep))
    };
    container(
        text(initial)
            .size((size * 0.44).round())
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .width(Length::Fixed(size))
    .height(Length::Fixed(size))
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .style(move |_| flat_surface(bg, (size / 2.0).into()))
    .into()
}

fn section_card<'a>(
    content: impl Into<Element<'a, Message>>,
    p: Palette,
) -> Element<'a, Message> {
    let border_c = rgba(p.ink_4).scale_alpha(0.18);
    container(content)
        .padding(12)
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
}

fn input_field<'a>(
    hint: &'a str,
    value: &'a str,
    event: fn(String) -> A,
    enabled: bool,
    p: Palette,
) -> Element<'a, Message> {
    let border_c = rgba(p.ink_4).scale_alpha(0.22);
    let mut field = text_input(hint, value)
        .size(13.0)
        .padding([8, 10])
        .style(borderless_input(p));
    if enabled {
        field = field.on_input(move |s| Message::Hub(event(s)));
    }
    container(field)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(p.bg_tint_solid.into()),
            border: Border {
                color: border_c,
                width: 1.0,
                radius: 10.0.into(),
            },
            ..Default::default()
        })
        .into()
}

fn labeled_input<'a>(
    label: &'static str,
    hint: &'a str,
    value: &'a str,
    event: fn(String) -> A,
    enabled: bool,
    p: Palette,
) -> Element<'a, Message> {
    column![
        text(label)
            .size(12.0)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(rgba(p.ink_2)),
        input_field(hint, value, event, enabled, p),
    ]
    .spacing(5)
    .width(Length::Fill)
    .into()
}

fn format_mail_time(ms: i64) -> String {
    if ms <= 0 {
        return String::new();
    }
    let ts_secs = if ms > 10_000_000_000 { ms / 1000 } else { ms };
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let delta = now_secs.saturating_sub(ts_secs).max(0);
    if delta < 60 {
        "刚刚".into()
    } else if delta < 3600 {
        format!("{} 分钟前", delta / 60)
    } else if delta < 86400 {
        format!("{} 小时前", delta / 3600)
    } else {
        format!("{} 天前", delta / 86400)
    }
}

fn view_login(h: &Hub, p: Palette) -> Element<'_, Message> {
    let ready = !h.busy;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);
    let border_c = rgba(p.ink_4).scale_alpha(0.22);

    let header = row![
        container(ui_icon(UiIcon::Chat, 20.0, brand_deep))
            .width(Length::Fixed(40.0))
            .height(Length::Fixed(40.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(move |_| flat_surface(p.brand_soft, 12.0.into())),
        column![
            text("登录 QuickAgent Hub")
                .size(17.5)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            text("团队私聊、项目群协作与会议语音")
                .size(12.0)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        ]
        .spacing(2),
        space::horizontal(),
        button(
            container(ui_icon(UiIcon::Close, 15.0, ink2))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .width(Length::Fixed(30.0))
        .height(Length::Fixed(30.0))
        .padding(0)
        .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 8.0.into()))
        .on_press(Message::Hub(A::Close)),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let mut password_input = text_input("8–128 个字符", &h.password)
        .secure(true)
        .size(13.0)
        .padding([8, 10])
        .style(borderless_input(p));
    if ready {
        password_input = password_input
            .on_input(|v| Message::Hub(A::Password(v)))
            .on_submit(Message::Hub(A::Login));
    }
    let password_box = column![
        text("密码")
            .size(12.0)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink2),
        container(password_input)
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
    .spacing(5)
    .width(Length::Fill);

    let enabled = ready
        && !h.server.trim().is_empty()
        && !h.name.trim().is_empty()
        && !h.password.is_empty();

    let login_btn = button(
        container(
            text("登录")
                .size(13.5)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(if enabled { p.brand_ink } else { rgba(p.ink_4) }),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center),
    )
    .width(Length::FillPortion(2))
    .padding([9, 14])
    .style(flat_button(
        if enabled { rgba(p.brand) } else { p.bg_tint_solid },
        if enabled { rgba(p.brand_deep) } else { p.bg_tint_solid },
        if enabled { p.brand_ink } else { rgba(p.ink_4) },
        10.0.into(),
    ))
    .on_press_maybe(enabled.then_some(Message::Hub(A::Login)));

    let register_btn = button(
        container(
            text("注册账号")
                .size(13.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(if enabled { ink1 } else { rgba(p.ink_4) }),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center),
    )
    .width(Length::FillPortion(1))
    .padding([9, 12])
    .style(flat_button(
        p.bg_tint_solid,
        if enabled { p.bg_tint_hover } else { p.bg_tint_solid },
        if enabled { ink1 } else { rgba(p.ink_4) },
        10.0.into(),
    ))
    .on_press_maybe(enabled.then_some(Message::Hub(A::Register)));

    let mut form = column![
        header,
        hairline_h(p),
        text("公网地址必须使用 https:// 加密连接（仅内网或 VPN 允许 http://）。")
            .size(12.0)
            .shaping(text::Shaping::Advanced)
            .color(ink3),
        labeled_input(
            "服务器地址",
            "例如 https://hub.example.com 或内网 http://10.8.0.1:41201",
            &h.server,
            A::Server,
            ready,
            p,
        ),
        labeled_input(
            "账号",
            "1–32 个汉字、字母、数字或 ._-",
            &h.name,
            A::Name,
            ready,
            p,
        ),
        password_box,
        labeled_input(
            "邀请码（公网注册必填，登录留空）",
            "由 Hub 管理员提供的邀请码",
            &h.invite_code,
            A::InviteCode,
            ready,
            p,
        ),
        row![login_btn, register_btn]
            .spacing(10)
            .align_y(Alignment::Center),
    ]
    .spacing(12);

    if let Some(server) = h.legacy_server() {
        form = form.push(
            container(
                column![
                    text(format!(
                        "检测到旧版记录，在原服务器 {server} 设置新账号和密码即可升级保留历史。"
                    ))
                    .size(12.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
                    btn(
                        "升级旧账号",
                        Some(UiIcon::ArrowUp),
                        A::Upgrade,
                        enabled && h.can_upgrade(),
                        BtnKind::Soft,
                        p,
                    ),
                ]
                .spacing(8),
            )
            .padding(12)
            .width(Length::Fill)
            .style(move |_| flat_surface(p.brand_mist, 12.0.into())),
        );
    }

    if let Some(banner) = status_banner(h, p) {
        form = form.push(banner);
    }

    form.into()
}

fn status_banner(h: &Hub, p: Palette) -> Option<Element<'_, Message>> {
    if h.busy {
        Some(
            container(
                row![
                    leaf_dot(6.5, rgba(p.brand)),
                    text("处理中…")
                        .size(12.0)
                        .shaping(text::Shaping::Advanced)
                        .color(rgba(p.ink_2)),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([7, 12])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into()))
            .into(),
        )
    } else if !h.error.is_empty() {
        Some(
            container(
                text(&h.error)
                    .size(12.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.coral)),
            )
            .padding([8, 12])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.coral_soft, 10.0.into()))
            .into(),
        )
    } else if !h.notice.is_empty() {
        Some(
            container(
                text(&h.notice)
                    .size(12.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.brand_deep)),
            )
            .padding([8, 12])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.brand_mist, 10.0.into()))
            .into(),
        )
    } else {
        None
    }
}

fn view_room_list(h: &Hub, p: Palette) -> Element<'_, Message> {
    let ready = !h.busy;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let list_header = row![
        text(format!("会话 ({})", h.rooms.len()))
            .size(12.5)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink2),
        space::horizontal(),
        button(
            row![
                ui_icon(UiIcon::Plus, 12.0, brand_deep),
                text("会议")
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding([4, 9])
        .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 999.0.into()))
        .on_press_maybe(ready.then_some(Message::Hub(if h.active.is_some() {
            A::SetPanelTab(HubPanelTab::Meetings)
        } else {
            A::Create
        }))),
    ]
    .padding(Padding::from([12, 12]))
    .align_y(Alignment::Center);

    let mut rows = column![].spacing(4).padding(Padding {
        top: 2.0,
        right: 8.0,
        bottom: 12.0,
        left: 8.0,
    });

    if h.rooms.is_empty() {
        rows = rows.push(
            container(
                column![
                    text("暂无会话")
                        .size(13.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    text("点击右上角「+ 会议」发起邀请，或在右侧输入会议号加入。")
                        .size(11.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(6),
            )
            .padding(14)
            .width(Length::Fill),
        );
    }

    for room in &h.rooms {
        let selected = h.selected == room.id;
        let unread = h.unread(&room.id);
        let subtitle = if room.kind == "meeting" {
            format!(
                "{} · {} 人",
                if room.project.is_some() { "项目群" } else { "群聊" },
                room.members
            )
        } else if room.online {
            "私聊 · 在线".into()
        } else {
            "私聊 · 离线".into()
        };

        let mut meta_row = row![
            text(subtitle)
                .size(11.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if room.kind != "meeting" && room.online {
                    brand_deep
                } else {
                    ink3
                }),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        if !room.voice.is_empty() {
            meta_row = meta_row.push(pill("语音中", p.brand_soft, brand_deep));
        }
        if !room.shares.is_empty() {
            meta_row = meta_row.push(pill("共享中", p.coral_soft, rgba(p.coral)));
        }

        let accent_bar: Element<'_, Message> = container(space())
            .width(Length::Fixed(3.0))
            .height(Length::Fixed(24.0))
            .style(move |_| {
                flat_surface(
                    if selected { brand } else { Color::TRANSPARENT },
                    999.0.into(),
                )
            })
            .into();

        let mut item_row = row![
            accent_bar,
            avatar(&room.name, 32.0, selected, p),
            container(
                column![
                    container(
                        text(&room.name)
                            .size(13.0)
                            .font(if selected || unread {
                                semibold_font()
                            } else {
                                ui_font()
                            })
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                    )
                    .width(Length::Fill)
                    .clip(true),
                    meta_row,
                ]
                .spacing(2)
                .width(Length::Fill),
            )
            .width(Length::Fill)
            .clip(true),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill);

        if unread && !selected {
            item_row = item_row.push(leaf_dot(7.0, brand));
        }

        rows = rows.push(
            button(item_row)
                .width(Length::Fill)
                .padding([8, 8])
                .style(flat_button(
                    if selected {
                        p.brand_soft
                    } else {
                        Color::TRANSPARENT
                    },
                    if selected {
                        p.brand_soft
                    } else {
                        p.bg_tint_hover
                    },
                    ink1,
                    11.0.into(),
                ))
                .on_press_maybe(ready.then_some(Message::Hub(A::Select(room.id.clone())))),
        );
    }

    container(
        column![
            list_header,
            hairline_h(p),
            scrollable(rows.width(Length::Fill)).height(Length::Fill),
        ]
        .height(Length::Fill),
    )
    .width(Length::Fixed(248.0))
    .height(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()))
    .into()
}

fn view_chat_stage<'a>(h: &'a Hub, room: Option<&'a HubRoom>, p: Palette) -> Element<'a, Message> {
    if h.guest_share.is_some() {
        return crate::views::hub_share::view_guest_share_stage(h, p);
    }
    let ready = !h.busy;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let border_c = rgba(p.ink_4).scale_alpha(0.20);

    let Some(room) = room else {
        return container(
            column![
                container(ui_icon(UiIcon::Chat, 26.0, brand_deep))
                    .width(Length::Fixed(54.0))
                    .height(Length::Fixed(54.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(move |_| flat_surface(p.brand_soft, 16.0.into())),
                text("欢迎来到 QuickAgent Hub")
                    .size(16.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text("发起会议邀请同事加入，或在右侧输入会议号预览并加入群聊。")
                    .size(12.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
                btn(
                    "发起会议邀请",
                    Some(UiIcon::Plus),
                    A::Create,
                    ready,
                    BtnKind::Primary,
                    p,
                ),
            ]
            .spacing(12)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into();
    };

    let device = h.device.as_ref();
    let kind_label = if room.project.is_some() {
        "项目群"
    } else if room.kind == "meeting" {
        "群聊"
    } else {
        "私聊"
    };

    let mut top_bar = row![
        container(
            column![
                row![
                    pill(kind_label, p.brand_soft, brand_deep),
                    text(&room.name)
                        .size(14.5)
                        .font(bold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                ]
                .spacing(7)
                .align_y(Alignment::Center),
                text(if room.kind == "meeting" {
                    format!("{} 人 · {} 个 Agent", room.members, room.agents.len())
                } else if room.online {
                    "在线".into()
                } else {
                    "离线".into()
                })
                .size(11.0)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            ]
            .spacing(2)
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .clip(true),
    ]
    .spacing(6)
    .padding(Padding::from([10, 14]))
    .align_y(Alignment::Center);

    let sharing_here = h
        .host_share
        .as_ref()
        .is_some_and(|s| s.room_id == room.id);
    if sharing_here {
        top_bar = top_bar.push(btn(
            "结束共享",
            Some(UiIcon::Close),
            A::ShareStop,
            true,
            BtnKind::Danger,
            p,
        ));
    } else {
        top_bar = top_bar
            .push(btn(
                "共享仅看",
                None,
                A::ShareStart {
                    room_id: room.id.clone(),
                    mode: HubShareMode::Observe,
                },
                ready && h.host_share.is_none(),
                BtnKind::Secondary,
                p,
            ))
            .push(btn(
                "共享协作",
                None,
                A::ShareStart {
                    room_id: room.id.clone(),
                    mode: HubShareMode::Control,
                },
                ready && h.host_share.is_none(),
                BtnKind::Soft,
                p,
            ));
    }

    if let Some(call) = &h.voice {
        top_bar = top_bar
            .push(
                container(
                    row![
                        leaf_dot(7.0, brand),
                        text(if call.connected() { "语音通话中" } else { "正在连接…" })
                            .size(12.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([5, 10])
                .style(move |_| flat_surface(p.brand_mist, 999.0.into())),
            )
            .push(btn(
                if call.muted() { "取消静音" } else { "静音" },
                None,
                A::VoiceMute,
                true,
                BtnKind::Secondary,
                p,
            ))
            .push(btn("挂断", None, A::VoiceLeave, true, BtnKind::Danger, p));
    } else {
        let has_voice = !room.voice.is_empty();
        top_bar = top_bar.push(btn(
            if has_voice { "加入语音" } else { "发起语音" },
            None,
            A::VoiceJoin,
            ready,
            if has_voice {
                BtnKind::Primary
            } else {
                BtnKind::Soft
            },
            p,
        ));
    }

    let mut stage = column![top_bar, hairline_h(p)]
        .width(Length::Fill)
        .height(Length::Fill);

    if !room.voice.is_empty() {
        stage = stage.push(
            container(
                row![
                    leaf_dot(6.5, brand),
                    text(format!("当前语音成员：{}", room.voice.join("、")))
                        .size(12.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([6, 16])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.brand_mist, 0.0.into())),
        );
    }

    if let Some(share_cards) = crate::views::hub_share::view_room_share_cards(h, room, p) {
        stage = stage.push(share_cards);
    }

    let mut history = column![].spacing(14).padding(Padding::from([16, 18])).width(Length::Fill);
    let mut empty = true;
    for mail in h.mails.iter().filter(|m| m.room_id == room.id) {
        empty = false;
        let own = device.is_some_and(|d| mail.from == d.id);
        let time_str = format_mail_time(mail.created_at);
        let alias = mail.agent_name.as_deref().unwrap_or("Agent");
        let badge: Option<(String, Color, Color)> = match mail.kind.as_str() {
            "mention" if device.is_some_and(|d| mail.agent_owner.as_deref() == Some(d.id.as_str())) => {
                Some((format!("@{alias} · 提到我的 Agent"), p.brand_soft, brand_deep))
            }
            "mention" => Some((format!("@{alias}"), p.brand_soft, brand_deep)),
            "agent" => Some((format!("{alias} · Agent 回复"), p.brand_soft, brand_deep)),
            "task" => Some(("任务".into(), p.coral_soft, rgba(p.coral))),
            _ => None,
        };

        let mut meta = row![
            text(if own { "我".into() } else { mail.sender.clone() })
                .size(11.5)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        if !time_str.is_empty() {
            meta = meta.push(text(time_str).size(10.5).font(mono_font()).color(ink3));
        }
        if let Some((b_txt, b_bg, b_fg)) = badge {
            meta = meta.push(pill(b_txt, b_bg, b_fg));
        }

        let mut bubble_col = column![
            meta,
            text(&mail.text)
                .size(13.5)
                .line_height(1.5)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        ]
        .spacing(6);

        if device.is_some_and(|d| mail.may_stage(&d.id, room)) {
            bubble_col = bubble_col.push(
                container(btn(
                    "放入 Agent 新会话草稿",
                    Some(UiIcon::ArrowRight),
                    A::Stage(mail.seq),
                    ready,
                    BtnKind::Primary,
                    p,
                ))
                .padding(Padding {
                    top: 4.0,
                    right: 0.0,
                    bottom: 0.0,
                    left: 0.0,
                }),
            );
        }

        let bubble_bg = if own { p.brand_mist } else { p.bg_tint_solid };
        let bubble = mouse_area(
            container(bubble_col)
                .padding([10, 14])
                .max_width(540.0)
                .style(move |_| container::Style {
                    background: Some(bubble_bg.into()),
                    border: Border {
                        color: if own {
                            rgba(p.brand).scale_alpha(0.22)
                        } else {
                            border_c
                        },
                        width: 1.0,
                        radius: 14.0.into(),
                    },
                    ..Default::default()
                }),
        )
        .on_right_press(Message::Hub(A::OpenMsgMenu(mail.seq)));

        if own {
            history = history.push(
                row![space::horizontal(), bubble]
                    .width(Length::Fill)
                    .align_y(Alignment::Start),
            );
        } else {
            history = history.push(
                row![avatar(&mail.sender, 28.0, false, p), bubble, space::horizontal()]
                    .spacing(10)
                    .width(Length::Fill)
                    .align_y(Alignment::Start),
            );
        }
    }

    if empty {
        history = history.push(
            container(
                column![
                    text("暂无消息")
                        .size(13.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    text("在下方输入内容开始对话，或通过右上角邀请更多同事。")
                        .size(12.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(5)
                .align_x(Alignment::Center),
            )
            .padding([40, 12])
            .width(Length::Fill)
            .align_x(Alignment::Center),
        );
    }

    stage = stage.push(
        scrollable(history)
            .anchor_bottom()
            .height(Length::Fill)
            .width(Length::Fill),
    );

    if let Some((id, reply)) = h.targets.get(&room.id) {
        let name = room
            .agents
            .iter()
            .find(|a| a.id == *id)
            .map(|a| a.name.as_str())
            .unwrap_or("已退出");
        stage = stage.push(
            container(
                row![
                    pill(
                        if *reply {
                            format!("以 {name} 回复")
                        } else {
                            format!("@{name}")
                        },
                        p.brand_soft,
                        brand_deep,
                    ),
                    text(if *reply {
                        "消息将以该 Agent 身份发到群里"
                    } else {
                        "全群可见，仅该 Agent 主人可一键放入草稿"
                    })
                    .size(11.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
                    space::horizontal(),
                    btn("取消", None, A::ToggleKind, ready, BtnKind::Ghost, p),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([6, 16])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.brand_mist, 0.0.into())),
        );
    }

    let can_send = ready && !h.draft.trim().is_empty();
    let mode_label = if h.targets.contains_key(&room.id) {
        "取消 @"
    } else if h.task {
        "任务模式"
    } else {
        "普通消息"
    };
    let composer_card = container(
        column![
            text_editor(&h.editor)
                .placeholder("输入消息…")
                .size(13.5)
                .height(66)
                .on_action(move |edit| Message::Hub(A::Draft(h.selected.clone(), edit)))
                .style(move |_theme, _status| text_editor::Style {
                    background: Background::Color(Color::TRANSPARENT),
                    border: Border {
                        color: Color::TRANSPARENT,
                        width: 0.0,
                        radius: 0.0.into(),
                    },
                    placeholder: rgba(p.ink_3),
                    value: rgba(p.ink_1),
                    selection: p.brand_soft,
                }),
            row![
                btn(
                    mode_label,
                    None,
                    A::ToggleKind,
                    ready,
                    if h.task || h.targets.contains_key(&room.id) {
                        BtnKind::Soft
                    } else {
                        BtnKind::Secondary
                    },
                    p,
                ),
                btn(
                    "引用主会话回复",
                    Some(UiIcon::Copy),
                    A::Quote,
                    ready && h.draft.is_empty(),
                    BtnKind::Ghost,
                    p,
                ),
                space::horizontal(),
                text(if h.voice.is_some() {
                    "切会话或关窗将挂断"
                } else {
                    "任务需接收方确认，不自动执行"
                })
                .size(11.0)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
                btn(
                    "发送",
                    Some(UiIcon::ArrowUp),
                    A::Send(room.id.clone()),
                    can_send,
                    BtnKind::Primary,
                    p,
                ),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(8),
    )
    .padding([10, 12])
    .width(Length::Fill)
    .style(move |_| container::Style {
        background: Some(p.bg_paper.into()),
        border: Border {
            color: rgba(p.ink_4).scale_alpha(0.28),
            width: 1.0,
            radius: 14.0.into(),
        },
        shadow: Shadow {
            color: Color::BLACK.scale_alpha(0.06),
            offset: Vector::new(0.0, 2.0),
            blur_radius: 10.0,
        },
        ..Default::default()
    });

    stage = stage.push(
        container(composer_card)
            .padding(Padding {
                top: 8.0,
                right: 16.0,
                bottom: 14.0,
                left: 16.0,
            })
            .width(Length::Fill),
    );

    stage.into()
}

fn view_right_panel<'a>(h: &'a Hub, room: Option<&'a HubRoom>, p: Palette) -> Element<'a, Message> {
    let ready = !h.busy;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let is_meeting_room = room.is_some_and(|r| r.kind == "meeting");
    let active_tab = if !is_meeting_room && h.panel_tab == HubPanelTab::Room {
        HubPanelTab::Meetings
    } else {
        h.panel_tab
    };

    let tab_btn = |label: String, tab: HubPanelTab| -> Element<'a, Message> {
        let on = active_tab == tab;
        button(
            container(
                text(label)
                    .size(11.5)
                    .font(if on { semibold_font() } else { ui_font() })
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if on { brand_deep } else { ink2 }),
            )
            .width(Length::Fill)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([6, 6])
        .style(flat_button(
            if on { p.bg_paper } else { Color::TRANSPARENT },
            if on { p.bg_paper } else { p.bg_tint_hover },
            if on { brand_deep } else { ink1 },
            8.0.into(),
        ))
        .on_press(Message::Hub(A::SetPanelTab(tab)))
        .into()
    };

    let invite_label = if h.invitations.is_empty() {
        "会议".to_owned()
    } else {
        format!("会议 ({})", h.invitations.len())
    };
    let inbox_count = h.pending_inbox_count();
    let inbox_label = if inbox_count == 0 {
        "收件箱".to_owned()
    } else {
        format!("收件箱 ({inbox_count})")
    };
    let mut tab_row = row![
        tab_btn(invite_label, HubPanelTab::Meetings),
        tab_btn(inbox_label, HubPanelTab::Inbox),
    ]
    .spacing(3);
    if is_meeting_room {
        tab_row = tab_row.push(tab_btn("群/Agent".to_owned(), HubPanelTab::Room));
    }
    let tabs = container(tab_row)
        .padding(4)
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into()));

    let mut content = column![].spacing(12).padding(Padding {
        top: 10.0,
        right: 12.0,
        bottom: 14.0,
        left: 12.0,
    });

    match active_tab {
        HubPanelTab::Inbox => {
            content = content.push(crate::views::hub_inbox::view_inbox_panel(h, p));
        }
        HubPanelTab::Room => {
            if let (Some(room), Some(device)) = (room, h.device.as_ref()) {
                if room.host {
                    content = content.push(section_card(
                        column![
                            text("项目群设置")
                                .size(13.0)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            input_field(
                                "项目名称（不上传本机路径）",
                                &h.project,
                                A::Project,
                                ready,
                                p,
                            ),
                            btn(
                                if room.project.is_some() {
                                    "更新项目名称"
                                } else {
                                    "设为项目群"
                                },
                                Some(UiIcon::Folder),
                                A::SetProject,
                                ready && !h.project.trim().is_empty(),
                                BtnKind::Soft,
                                p,
                            ),
                        ]
                        .spacing(8),
                        p,
                    ));
                }

                let mut agent_list = column![
                    row![
                        text("Agent 成员")
                            .size(13.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        space::horizontal(),
                        pill(format!("{} 位", room.agents.len()), p.brand_soft, brand_deep),
                    ]
                    .align_y(Alignment::Center),
                ]
                .spacing(8);

                if room.agents.is_empty() {
                    agent_list = agent_list.push(
                        text("暂无 Agent 加入，可在下方添加你的专属 Agent。")
                            .size(11.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    );
                }
                for a in &room.agents {
                    let selected = h
                        .targets
                        .get(&room.id)
                        .is_some_and(|(id, reply)| id == &a.id && !reply);
                    agent_list = agent_list.push(
                        button(
                            row![
                                avatar(&a.name, 24.0, selected, p),
                                column![
                                    text(format!("@{}", a.name))
                                        .size(12.5)
                                        .font(semibold_font())
                                        .shaping(text::Shaping::Advanced)
                                        .color(if selected { brand_deep } else { ink1 }),
                                    text(&a.account)
                                        .size(10.5)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink3),
                                ]
                                .spacing(1),
                                space::horizontal(),
                                text(if selected { "已选" } else { "点此 @" })
                                    .size(11.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(brand_deep),
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center)
                            .width(Length::Fill),
                        )
                        .width(Length::Fill)
                        .padding([7, 8])
                        .style(flat_button(
                            if selected { p.brand_soft } else { p.bg_tint_solid },
                            p.bg_tint_hover,
                            ink1,
                            10.0.into(),
                        ))
                        .on_press_maybe(ready.then_some(Message::Hub(A::Mention(a.id.clone())))),
                    );
                }

                let mine = room.agents.iter().any(|a| a.owner == device.id);
                let mut my_btns = row![btn(
                    if mine { "更名" } else { "添加我的 Agent" },
                    Some(UiIcon::Plus),
                    A::SetAgent(true),
                    ready && !h.agent_name.trim().is_empty(),
                    BtnKind::Primary,
                    p,
                )]
                .spacing(6);
                if mine {
                    my_btns = my_btns.push(btn(
                        "退出 Agent",
                        None,
                        A::SetAgent(false),
                        ready,
                        BtnKind::DangerSoft,
                        p,
                    ));
                }

                content = content.push(section_card(agent_list, p)).push(section_card(
                    column![
                        text("我的 Agent")
                            .size(13.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        input_field("输入 Agent 名称", &h.agent_name, A::AgentName, ready, p),
                        my_btns,
                        text("点击成员或以 @名称 空格开头提问；仅 Agent 主人可一键放入草稿。")
                            .size(11.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    ]
                    .spacing(8),
                    p,
                ));
            }
        }
        HubPanelTab::Meetings => {
            if let Some(m) = &h.active {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as i64;
                let minutes = (m.expires_at.saturating_sub(now).max(0) + 59999) / 60000;
                content = content.push(section_card(
                    column![
                        row![
                            text("当前会议邀请")
                                .size(13.0)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            space::horizontal(),
                            pill(format!("剩余 {minutes} 分钟"), p.brand_soft, brand_deep),
                        ]
                        .align_y(Alignment::Center),
                        container(
                            text(&m.code)
                                .size(17.0)
                                .font(mono_font())
                                .color(brand_deep),
                        )
                        .padding([8, 10])
                        .width(Length::Fill)
                        .align_x(Alignment::Center)
                        .style(move |_| flat_surface(p.brand_mist, 10.0.into())),
                        row![
                            btn("复制会议号", Some(UiIcon::Copy), A::Copy(false), ready, BtnKind::Secondary, p),
                            btn("复制链接", Some(UiIcon::Copy), A::Copy(true), ready, BtnKind::Secondary, p),
                        ]
                        .spacing(6),
                        hairline_h(p),
                        row![
                            input_field("输入同事账号", &h.colleague, A::Colleague, ready, p),
                            btn(
                                "邀请",
                                None,
                                A::Invite(m.room_id.clone()),
                                ready && !h.colleague.trim().is_empty(),
                                BtnKind::Primary,
                                p,
                            ),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                        row![
                            btn(
                                "停止邀请",
                                None,
                                A::Stop(m.room_id.clone()),
                                ready,
                                BtnKind::DangerSoft,
                                p,
                            ),
                            text("不影响已有群聊")
                                .size(11.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    ]
                    .spacing(9),
                    p,
                ));
            } else {
                content = content.push(section_card(
                    column![
                        text("发起会议邀请")
                            .size(13.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        text("生成 12 位临时会议号与邀请链接（有效期 30 分钟），邀请同事即时协作。")
                            .size(11.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                        btn("发起新会议", Some(UiIcon::Plus), A::Create, ready, BtnKind::Primary, p),
                    ]
                    .spacing(8),
                    p,
                ));
            }

            content = content.push(section_card(
                column![
                    text("加入会议")
                        .size(13.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    input_field("12 位会议号或会议链接", &h.code, A::Code, ready, p),
                    row![
                        btn(
                            "预览会议",
                            Some(UiIcon::Search),
                            A::Preview,
                            ready && !h.code.trim().is_empty(),
                            BtnKind::Soft,
                            p,
                        ),
                        text("加入后仅与邀请人加好友")
                            .size(10.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                ]
                .spacing(8),
                p,
            ));

            let pending: Vec<&HubMeeting> = h
                .preview
                .iter()
                .chain(
                    h.invitations
                        .iter()
                        .filter(|i| !h.preview.as_ref().is_some_and(|m| m.room_id == i.room_id)),
                )
                .collect();
            for m in pending {
                content = content.push(
                    container(
                        column![
                            row![
                                pill(
                                    m.project.as_deref().unwrap_or("会议邀请"),
                                    p.brand_soft,
                                    brand_deep,
                                ),
                                space::horizontal(),
                                text(&m.code).size(11.5).font(mono_font()).color(brand_deep),
                            ]
                            .align_y(Alignment::Center),
                            text(format!("邀请人：{}", m.host))
                                .size(13.0)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            row![
                                btn(
                                    "同意并加好友",
                                    Some(UiIcon::Check),
                                    A::Decide(m.clone(), true),
                                    ready,
                                    BtnKind::Primary,
                                    p,
                                ),
                                btn(
                                    "拒绝",
                                    None,
                                    A::Decide(m.clone(), false),
                                    ready,
                                    BtnKind::DangerSoft,
                                    p,
                                ),
                            ]
                            .spacing(6),
                        ]
                        .spacing(8),
                    )
                    .padding(12)
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.brand_mist, 12.0.into())),
                );
            }
        }
    }

    container(
        column![
            container(tabs).padding(Padding {
                top: 10.0,
                right: 12.0,
                bottom: 4.0,
                left: 12.0,
            }),
            scrollable(content.width(Length::Fill)).height(Length::Fill),
        ]
        .height(Length::Fill),
    )
    .width(Length::Fixed(302.0))
    .height(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()))
    .into()
}

pub(crate) fn overlay(h: &Hub, p: Palette) -> Element<'_, Message> {
    let ready = !h.busy;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let border_c = rgba(p.ink_4).scale_alpha(0.24);

    let card_inner: Element<'_, Message> = if let Some(device) = &h.device {
        let selected_room = h.rooms.iter().find(|r| r.id == h.selected);
        let online_ok = h.status == "已连接";
        let badge_total = h.invitations.len() + h.pending_inbox_count();
        let panel_label = if badge_total > 0 {
            format!("会议与收件箱 ({badge_total})")
        } else {
            "会议与收件箱".into()
        };

        let header = row![
            container(ui_icon(UiIcon::Chat, 16.0, brand_deep))
                .width(Length::Fixed(30.0))
                .height(Length::Fixed(30.0))
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| flat_surface(p.brand_soft, 9.0.into())),
            text("Hub")
                .size(16.0)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            container(
                row![
                    leaf_dot(6.5, if online_ok { brand } else { rgba(p.ink_4) }),
                    text(format!("{} · {}", device.name, h.status))
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(if online_ok { brand_deep } else { ink3 }),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([4, 10])
            .style(move |_| {
                flat_surface(
                    if online_ok { p.brand_mist } else { p.bg_tint_solid },
                    999.0.into(),
                )
            }),
            text(&device.server)
                .size(11.0)
                .font(mono_font())
                .color(ink3),
            space::horizontal(),
            btn(
                panel_label,
                Some(UiIcon::RightPanel),
                A::TogglePanel,
                !h.confirming,
                if h.panel_open {
                    BtnKind::Soft
                } else {
                    BtnKind::Secondary
                },
                p,
            ),
            btn(
                "退出登录",
                None,
                A::ConfirmLogout,
                ready && !h.confirming,
                BtnKind::Ghost,
                p,
            ),
            button(
                container(ui_icon(UiIcon::Close, 15.0, ink2))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .width(Length::Fixed(30.0))
            .height(Length::Fixed(30.0))
            .padding(0)
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 8.0.into()))
            .on_press(Message::Hub(A::Close)),
        ]
        .spacing(10)
        .padding(Padding::from([12, 16]))
        .align_y(Alignment::Center);

        let mut root_col = column![header, hairline_h(p)]
            .width(Length::Fill)
            .height(Length::Fill);

        if h.confirming {
            root_col = root_col.push(
                container(
                    container(
                        column![
                            row![
                                container(ui_icon(UiIcon::Chat, 18.0, rgba(p.coral)))
                                    .width(Length::Fixed(36.0))
                                    .height(Length::Fixed(36.0))
                                    .align_x(Alignment::Center)
                                    .align_y(Alignment::Center)
                                    .style(move |_| flat_surface(p.coral_soft, 11.0.into())),
                                text("确认退出 Hub 登录？")
                                    .size(16.0)
                                    .font(bold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink1),
                            ]
                            .spacing(12)
                            .align_y(Alignment::Center),
                            text("仅退出本机当前登录，未发送的 Hub 草稿将被清除；服务器记录和其他设备不受影响。")
                                .size(13.0)
                                .line_height(1.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                            row![
                                space::horizontal(),
                                btn("取消", None, A::CancelLogout, ready, BtnKind::Secondary, p),
                                btn("确认退出", None, A::Logout, ready, BtnKind::Danger, p),
                            ]
                            .spacing(10),
                        ]
                        .spacing(14),
                    )
                    .padding(24)
                    .max_width(430.0)
                    .style(move |_| container::Style {
                        background: Some(p.bg_tint_panel.into()),
                        border: Border {
                            color: border_c,
                            width: 1.0,
                            radius: 16.0.into(),
                        },
                        shadow: Shadow {
                            color: Color::BLACK.scale_alpha(0.08),
                            offset: Vector::new(0.0, 6.0),
                            blur_radius: 18.0,
                        },
                        ..Default::default()
                    }),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
            );
        } else {
            let mut workspace = row![
                view_room_list(h, p),
                hairline_v(p),
                view_chat_stage(h, selected_room, p),
            ]
            .width(Length::Fill)
            .height(Length::Fill);
            if h.panel_open {
                workspace = workspace
                    .push(hairline_v(p))
                    .push(view_right_panel(h, selected_room, p));
            }
            root_col = root_col.push(workspace);
        }

        if let Some(banner) = status_banner(h, p) {
            root_col = root_col.push(hairline_h(p)).push(
                container(banner)
                    .padding([8, 16])
                    .width(Length::Fill),
            );
        }

        root_col.into()
    } else {
        container(view_login(h, p)).padding(24).into()
    };

    let logged_in = h.device.is_some();
    let card = opaque(
        container(card_inner)
            .max_width(if logged_in { 1160.0 } else { 460.0 })
            .max_height(if logged_in { 740.0 } else { 620.0 })
            .width(Length::Fill)
            .height(if logged_in { Length::Fill } else { Length::Shrink })
            .clip(true)
            .style(move |_| container::Style {
                background: Some(p.bg_paper.into()),
                text_color: Some(ink1),
                border: Border {
                    color: border_c,
                    width: 1.0,
                    radius: 18.0.into(),
                },
                shadow: Shadow {
                    color: Color::BLACK.scale_alpha(0.22),
                    offset: Vector::new(0.0, 12.0),
                    blur_radius: 32.0,
                },
                ..Default::default()
            }),
    );

    let backdrop = container(card)
        .padding(24)
        .center(Length::Fill)
        .style(|_| flat_surface(Color::from_rgba(0.05, 0.07, 0.09, 0.34), 0.0.into()));

    if h.confirming || h.voice.is_some() {
        opaque(backdrop)
    } else {
        mouse_area(backdrop)
            .on_press(Message::Hub(A::Close))
            .interaction(mouse::Interaction::Idle)
            .into()
    }
}
