use crate::{
    app::Hub,
    state::{HubAction as A, Message},
    theme::*,
};
use iced::{
    Alignment, Color, Element, Length,
    widget::{button, column, container, opaque, row, scrollable, space, text, text_input},
};

fn action<'a>(
    label: impl Into<String>,
    event: A,
    enabled: bool,
    primary: bool,
    p: Palette,
) -> Element<'a, Message> {
    let (bg, fg) = if !enabled {
        (p.bg_tint_solid, rgba(p.ink_4))
    } else if primary {
        (p.brand_soft, p.brand_ink)
    } else {
        (p.bg_tint_solid, rgba(p.ink_1))
    };
    button(text(label.into()).size(14))
        .padding([8, 12])
        .style(flat_button(bg, p.bg_tint_hover, fg, 10.0.into()))
        .on_press_maybe(enabled.then_some(Message::Hub(event)))
        .into()
}
fn input<'a>(
    hint: &'a str,
    value: &'a str,
    event: fn(String) -> A,
    enabled: bool,
    p: Palette,
) -> Element<'a, Message> {
    let mut field = text_input(hint, value)
        .size(14)
        .padding(10)
        .style(borderless_input(p));
    if enabled {
        field = field.on_input(move |s| Message::Hub(event(s)));
    }
    container(field)
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into()))
        .into()
}

fn meetings(h: &Hub, p: Palette) -> Element<'_, Message> {
    let ready = !h.busy;
    let mut panel = column![].spacing(10).padding(6);
    if let (Some(room), Some(device)) = (
        h.rooms
            .iter()
            .find(|r| r.id == h.selected && r.kind == "meeting"),
        h.device.as_ref(),
    ) {
        if room.host {
            panel = panel
                .push(text("项目群").size(17))
                .push(input(
                    "项目名称（不上传本机路径）",
                    &h.project,
                    A::Project,
                    ready,
                    p,
                ))
                .push(action(
                    if room.project.is_some() {
                        "更新项目名称"
                    } else {
                        "设为项目群"
                    },
                    A::SetProject,
                    ready && !h.project.trim().is_empty(),
                    false,
                    p,
                ));
        }
        panel = panel.push(text(format!("Agent 成员 · {}", room.agents.len())).size(16));
        for a in &room.agents {
            panel = panel.push(action(
                format!("@{} · {}", a.name, a.account),
                A::Mention(a.id.clone()),
                ready,
                h.targets
                    .get(&room.id)
                    .is_some_and(|(id, reply)| id == &a.id && !reply),
                p,
            ));
        }
        let mine = room.agents.iter().any(|a| a.owner == device.id);
        let mut buttons = row![action(
            if mine { "更名" } else { "添加我的 Agent" },
            A::SetAgent(true),
            ready && !h.agent_name.trim().is_empty(),
            true,
            p
        )]
        .spacing(6);
        if mine {
            buttons = buttons.push(action("退出 Agent", A::SetAgent(false), ready, false, p));
        }
        panel = panel
            .push(input(
                "我的 Agent 名称",
                &h.agent_name,
                A::AgentName,
                ready,
                p,
            ))
            .push(buttons)
            .push(
                text("点成员或以 @名称 空格开头提问。仅本人可接收为草稿。 ")
                    .size(12)
                    .color(rgba(p.ink_3)),
            );
    }
    panel = panel.push(text("会议邀请").size(17));
    if let Some(m) = &h.active {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        let minutes = (m.expires_at.saturating_sub(now).max(0) + 59999) / 60000;
        panel = panel
            .push(
                text(format!("会议号  {}", m.code))
                    .size(18)
                    .color(p.brand_ink),
            )
            .push(
                row![
                    action("复制会议号", A::Copy(false), ready, false, p),
                    action("复制链接", A::Copy(true), ready, false, p)
                ]
                .spacing(6),
            )
            .push(
                row![
                    input("同事账号", &h.colleague, A::Colleague, ready, p),
                    action(
                        "发送邀请",
                        A::Invite(m.room_id.clone()),
                        ready && !h.colleague.trim().is_empty(),
                        true,
                        p
                    )
                ]
                .spacing(6),
            )
            .push(
                row![
                    action("停止邀请", A::Stop(m.room_id.clone()), ready, false, p),
                    text(format!("剩余 {minutes} 分钟")).size(12)
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .push(
                text("停止邀请不影响会议聊天。 ")
                    .size(12)
                    .color(rgba(p.ink_3)),
            );
    } else {
        panel = panel.push(
            row![
                action("发起会议", A::Create, ready, true, p),
                text("邀请有效期 30 分钟").size(12)
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }
    panel = panel
        .push(text("加入会议").size(16))
        .push(input(
            "12 位会议号或本服务器会议链接",
            &h.code,
            A::Code,
            ready,
            p,
        ))
        .push(action(
            "预览会议",
            A::Preview,
            ready && !h.code.trim().is_empty(),
            false,
            p,
        ))
        .push(
            text("加入后仅与邀请人成为好友。 ")
                .size(12)
                .color(rgba(p.ink_3)),
        );
    for m in h.preview.iter().chain(
        h.invitations
            .iter()
            .filter(|i| !h.preview.as_ref().is_some_and(|m| m.room_id == i.room_id)),
    ) {
        let card = column![
            text(format!(
                "邀请人：{} · {}",
                m.host,
                m.project.as_deref().unwrap_or("会议")
            ))
            .size(15),
            text(format!("会议号：{}", m.code))
                .size(14)
                .color(p.brand_ink),
            row![
                action(
                    "同意加入并加好友",
                    A::Decide(m.clone(), true),
                    ready,
                    true,
                    p
                ),
                action("拒绝", A::Decide(m.clone(), false), ready, false, p)
            ]
            .spacing(6)
        ]
        .spacing(7);
        panel = panel.push(
            container(card)
                .padding(10)
                .width(Length::Fill)
                .style(move |_| flat_surface(p.brand_mist, 12.0.into())),
        );
    }
    scrollable(panel.width(Length::Fill))
        .width(292)
        .height(Length::Fill)
        .into()
}

pub(crate) fn overlay(h: &Hub, p: Palette) -> Element<'_, Message> {
    let ready = !h.busy;
    let title = row![
        text("Hub · 私聊与会议").size(20),
        space().width(Length::Fill),
        action("关闭", A::Close, true, false, p)
    ]
    .align_y(Alignment::Center);
    let mut body = column![title].spacing(14);
    if let Some(device) = &h.device {
        body = body.push(
            row![
                text(format!(
                    "{}  ·  {}  ·  {}",
                    device.name, device.server, h.status
                ))
                .size(14),
                space().width(Length::Fill),
                action(
                    "退出登录",
                    A::ConfirmLogout,
                    ready && !h.confirming,
                    false,
                    p
                )
            ]
            .align_y(Alignment::Center),
        );
        if h.confirming {
            body = body
                .push(
                    text("仅退出本次登录，未发送的 Hub 草稿将清除。其他登录和服务器记录不受影响。")
                        .size(14),
                )
                .push(
                    row![
                        action("取消", A::CancelLogout, ready, false, p),
                        action("确认退出", A::Logout, ready, true, p)
                    ]
                    .spacing(8),
                );
        } else {
            let mut contacts = column![text("会话").size(17)]
                .spacing(8)
                .width(Length::Fill);
            for room in &h.rooms {
                let dot = if h.unread(&room.id) { "● " } else { "" };
                let detail = if room.kind == "meeting" {
                    format!(
                        "{} · {} 人",
                        if room.project.is_some() {
                            "项目群"
                        } else {
                            "群聊"
                        },
                        room.members
                    )
                } else if room.online {
                    "私聊 · 在线".into()
                } else {
                    "私聊 · 离线".into()
                };
                contacts = contacts.push(action(
                    format!(
                        "{dot}{}\n{detail}{}",
                        room.name,
                        if room.voice.is_empty() {
                            ""
                        } else {
                            " · 语音中"
                        }
                    ),
                    A::Select(room.id.clone()),
                    ready,
                    h.selected == room.id,
                    p,
                ));
            }
            let mut chat = column![]
                .spacing(10)
                .width(Length::Fill)
                .height(Length::Fill);
            if let Some(room) = h.rooms.iter().find(|r| r.id == h.selected) {
                let label = if room.project.is_some() {
                    "项目群"
                } else if room.kind == "meeting" {
                    "群聊"
                } else {
                    "私聊"
                };
                let mut bar = row![
                    text(format!("{label}  /  {}", room.name))
                        .size(17)
                        .color(p.brand_ink)
                        .width(Length::Fill)
                ]
                .spacing(6)
                .align_y(Alignment::Center);
                if let Some(call) = &h.voice {
                    bar = bar
                        .push(
                            text(if call.connected() {
                                "通话中"
                            } else {
                                "连接中…"
                            })
                            .size(13),
                        )
                        .push(action(
                            if call.muted() {
                                "取消静音"
                            } else {
                                "静音"
                            },
                            A::VoiceMute,
                            true,
                            false,
                            p,
                        ))
                        .push(action("挂断", A::VoiceLeave, true, true, p));
                } else {
                    bar = bar.push(action(
                        if room.voice.is_empty() {
                            "发起语音"
                        } else {
                            "加入语音"
                        },
                        A::VoiceJoin,
                        ready,
                        true,
                        p,
                    ));
                }
                chat = chat.push(bar);
                if !room.voice.is_empty() {
                    chat = chat.push(
                        text(format!("语音中 · {}", room.voice.join("、")))
                            .size(12)
                            .color(p.brand_ink),
                    );
                }
                if let Some((id, reply)) = h.targets.get(&room.id) {
                    let name = room
                        .agents
                        .iter()
                        .find(|a| a.id == *id)
                        .map(|a| a.name.as_str())
                        .unwrap_or("已退出");
                    chat = chat.push(
                        text(if *reply {
                            format!("以 {name} 回复 · 点击下方取消")
                        } else {
                            format!("@{name} · 全群可见，点下方取消")
                        })
                        .size(13)
                        .color(p.brand_ink),
                    );
                }
                let mut history = column![].spacing(12).width(Length::Fill).padding(8);
                let mut empty = true;
                for mail in h.mails.iter().filter(|m| m.room_id == h.selected) {
                    empty = false;
                    let own = mail.from == device.id;
                    let who = if own {
                        format!("{}（我）", mail.sender)
                    } else {
                        mail.sender.clone()
                    };
                    let alias = mail.agent_name.as_deref().unwrap_or("Agent");
                    let kind = match mail.kind.as_str() {
                        "mention" if mail.agent_owner.as_ref() == Some(&device.id) => {
                            format!("@{alias} · 提到了我的 Agent")
                        }
                        "mention" => format!("@{alias}"),
                        "agent" => format!("{alias} · Agent 回复"),
                        "task" => "任务".into(),
                        _ => "消息".into(),
                    };
                    let mut entry = column![
                        text(format!("{who} · {kind}"))
                            .size(12)
                            .color(rgba(p.ink_3)),
                        text(&mail.text).size(15)
                    ]
                    .spacing(6);
                    if mail.may_stage(&device.id, room) {
                        entry = entry.push(action(
                            "放入 Agent 新会话草稿",
                            A::Stage(mail.seq),
                            ready,
                            true,
                            p,
                        ));
                    }
                    history = history.push(container(entry).padding(10).style(move |_| {
                        flat_surface(
                            if own { p.brand_mist } else { p.bg_tint_solid },
                            12.0.into(),
                        )
                    }));
                }
                if empty {
                    history = history.push(text("暂无消息").size(14).color(rgba(p.ink_3)));
                }
                chat = chat
                    .push(
                        scrollable(history)
                            .anchor_bottom()
                            .height(Length::Fill)
                            .width(Length::Fill),
                    )
                    .push(
                        row![
                            action(
                                if h.targets.contains_key(&h.selected) {
                                    "取消"
                                } else if h.task {
                                    "任务 ▾"
                                } else {
                                    "文本 ▾"
                                },
                                A::ToggleKind,
                                ready,
                                h.task || h.targets.contains_key(&h.selected),
                                p
                            ),
                            iced::widget::text_editor(&h.editor)
                                .placeholder("输入消息…")
                                .size(14)
                                .height(72)
                                .on_action(move |edit| Message::Hub(A::Draft(
                                    h.selected.clone(),
                                    edit
                                ))),
                            action(
                                "发送",
                                A::Send(h.selected.clone()),
                                ready && !h.draft.trim().is_empty(),
                                true,
                                p
                            )
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    )
                    .push(
                        row![
                            action(
                                "引用主会话的 Agent 回复",
                                A::Quote,
                                ready && h.draft.is_empty(),
                                false,
                                p
                            ),
                            text(if h.voice.is_some() {
                                "切换会话或关闭窗口将挂断"
                            } else {
                                "任务由接收方确认，不会自动执行。"
                            })
                            .size(12)
                            .color(rgba(p.ink_3))
                        ]
                        .align_y(Alignment::Center)
                        .spacing(10),
                    );
            } else {
                chat = chat.push(text("发起会议邀请同事，或粘贴会议链接预览后加入。 ").size(15));
            }
            body = body.push(
                row![
                    scrollable(contacts).width(178).height(Length::Fill),
                    chat,
                    meetings(h, p)
                ]
                .spacing(14)
                .height(Length::Fill),
            );
        }
    } else {
        let mut password = text_input("密码 · 8–128 个字符", &h.password)
            .secure(true)
            .size(14)
            .padding(10)
            .style(borderless_input(p));
        if ready {
            password = password
                .on_input(|v| Message::Hub(A::Password(v)))
                .on_submit(Message::Hub(A::Login));
        }
        let enabled = ready
            && !h.server.trim().is_empty()
            && !h.name.trim().is_empty()
            && !h.password.is_empty();
        body = body
            .push(
                text("同一 Hub 账号可在网页和桌面登录。请仅连接可信内网或 VPN 服务器。 ").size(14),
            )
            .push(input(
                "服务器地址 · http://10.8.0.1:41201",
                &h.server,
                A::Server,
                ready,
                p,
            ))
            .push(input(
                "账号 · 1–32 个汉字、字母、数字或 ._-",
                &h.name,
                A::Name,
                ready,
                p,
            ))
            .push(
                container(password)
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into())),
            )
            .push(
                row![
                    action("登录", A::Login, enabled, true, p),
                    action("注册", A::Register, enabled, false, p)
                ]
                .spacing(8),
            );
        if let Some(server) = h.legacy_server() {
            body = body
                .push(
                    text(format!(
                        "发现旧版记录。请在原服务器 {server} 设置新账号和密码，升级后保留历史。 "
                    ))
                    .size(14),
                )
                .push(action(
                    "升级旧账号",
                    A::Upgrade,
                    enabled && h.can_upgrade(),
                    false,
                    p,
                ));
        }
    }
    if h.busy {
        body = body.push(text("处理中…").size(14));
    } else if !h.error.is_empty() {
        body = body.push(text(&h.error).size(14).color(rgba(p.coral)));
    } else if !h.notice.is_empty() {
        body = body.push(text(&h.notice).size(14).color(p.brand_ink));
    }
    let card = container(body)
        .padding(22)
        .max_width(if h.device.is_some() { 1100 } else { 600 })
        .max_height(714)
        .width(Length::Fill)
        .style(move |_| {
            let mut style = flat_surface(p.bg_paper, 18.0.into());
            style.text_color = Some(rgba(p.ink_1));
            style
        });
    opaque(
        container(card)
            .padding(24)
            .center(Length::Fill)
            .style(|_| flat_surface(Color::from_rgba(0.05, 0.07, 0.09, 0.32), 0.0.into())),
    )
}
