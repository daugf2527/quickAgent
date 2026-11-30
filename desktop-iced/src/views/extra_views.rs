//! SSH Workbench, Office Studio Hub, Skills & Plugins Workbench,
//! plus all Modal overlays (`Settings`, `ChatHistory`, `Workspace`, `Memory`,
//! `ProjectNotes`, `ConfirmDialog`, and floating `Toasts`) in Pure-Paper Flat Poster style.

use crate::icons::{DockIcon, UiIcon, dock_icon, ui_icon};
use crate::kernel::{build_calendar_month_cells, join_remote_posix, parent_remote_posix};
use crate::state::*;
use crate::theme::*;
use crate::views::{bold_font, leaf_primary_btn, mono_font, semibold_font, status_color, ui_font};
use crate::widgets::leaf_dot;
use iced::widget::{button, column, container, image as iced_image, row, space, text, text_input};
use iced::{Alignment, Color, ContentFit, Element, Length, Padding};

// =========================================================================
// PHASE 7 (T33–T35) · SSH WORKBENCH (Aligned to `builtin_plugins/ssh/page.tsx`)
// =========================================================================

pub fn view_ssh<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let tab = app.ssh.tab.unwrap_or(SshTab::Terminal);

    // 1. Left Full-Height Server Rail (272px, Pure-Paper tonal panel)
    let mut slist = column![].spacing(6);
    if app.ssh.servers.is_empty() {
        slist = slist.push(
            container(
                column![
                    text("尚未配置 SSH 主机")
                        .size(12.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    text("点击右上角「+ 添加」新建服务器连接配置。")
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(4),
            )
            .padding(14)
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
        );
    }
    for srv in &app.ssh.servers {
        let sel = app.ssh.selected_id.as_deref() == Some(srv.id.as_str());
        let tier_bg = if srv.env_tier == "prod" {
            p.coral_soft
        } else if sel {
            p.brand_soft
        } else {
            p.bg_tint_solid
        };
        let tier_fg = if srv.env_tier == "prod" {
            coral
        } else if sel {
            brand_deep
        } else {
            ink3
        };
        slist = slist.push(
            container(
                column![
                    button(
                        row![
                            leaf_dot(7.0, if sel { brand } else { rgba(p.ink_4) }),
                            text(srv.name.clone())
                                .size(12.5)
                                .font(if sel { bold_font() } else { semibold_font() })
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(if sel { ink1 } else { ink2 }),
                            space::horizontal(),
                            if !srv.env_tier.is_empty() {
                                Element::from(
                                    container(
                                        text(srv.env_tier.clone())
                                            .size(9.5)
                                            .font(mono_font())
                                            .color(tier_fg),
                                    )
                                    .padding([1, 6])
                                    .style(move |_| flat_surface(tier_bg, 999.0.into())),
                                )
                            } else {
                                space().into()
                            },
                        ]
                        .spacing(7)
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                    )
                    .width(Length::Fill)
                    .padding([2, 0])
                    .style(ghost_button(ink2, ink1))
                    .on_press(Message::SelectSshServer(srv.id.clone())),
                    text(format!("{}@{}:{}", srv.username, srv.host, srv.port))
                        .size(11.0)
                        .font(mono_font())
                        .color(ink3),
                    row![
                        button(
                            text("测试")
                                .size(10.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(brand_deep),
                        )
                        .padding([3, 8])
                        .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 6.0.into()))
                        .on_press(Message::SshTestServer(srv.id.clone())),
                        button(
                            text("编辑")
                                .size(10.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                        )
                        .padding([3, 8])
                        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 6.0.into()))
                        .on_press(Message::SshOpenServerModal(Some(srv.id.clone()))),
                        space::horizontal(),
                        button(
                            text("删除")
                                .size(10.5)
                                .shaping(text::Shaping::Advanced)
                                .color(coral),
                        )
                        .padding([3, 7])
                        .style(flat_button(Color::TRANSPARENT, p.coral_soft, coral, 6.0.into()))
                        .on_press(Message::RequestConfirm(ConfirmDialogState {
                            title: "删除 SSH 主机？".into(),
                            body: format!("确认移除主机「{}」({})？", srv.name, srv.host),
                            confirm_label: "删除".into(),
                            action: ConfirmAction::DeleteSshServer(srv.id.clone()),
                        })),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                ]
                .spacing(5),
            )
            .padding(Padding::from([10, 12]))
            .width(Length::Fill)
            .style(move |_| {
                flat_surface(
                    if sel { p.bg_paper } else { p.bg_tint_solid },
                    12.0.into(),
                )
            }),
        );
    }

    let left_rail = container(
        column![
            container(
                row![
                    dock_icon(DockIcon::Ssh, 16.0, brand),
                    text("SSH 主机")
                        .size(14.0)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    button(
                        row![
                            ui_icon(UiIcon::Plus, 12.0, brand_deep),
                            text("添加")
                                .size(11.0)
                                .font(semibold_font())
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(brand_deep),
                        ]
                        .spacing(3)
                        .align_y(Alignment::Center),
                    )
                    .padding([4, 9])
                    .style(flat_button(
                        p.brand_soft,
                        p.bg_tint_hover,
                        brand_deep,
                        capsule_cut_radius(),
                    ))
                    .on_press(Message::SshOpenServerModal(None)),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .height(Length::Fixed(52.0))
            .align_y(Alignment::Center),
            paper_scroll(slist, p).height(Length::Fill),
        ]
        .spacing(8)
        .height(Length::Fill),
    )
    .width(Length::Fixed(272.0))
    .height(Length::Fill)
    .padding(Padding {
        top: 0.0,
        right: 12.0,
        bottom: 14.0,
        left: 14.0,
    })
    .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()));

    // 2. Right Top 52px Header (4 tabs: 终端 | SFTP | AI 实时终端 | 审计历史)
    let seg_btn = |target: SshTab, label: &'static str| {
        let active = tab == target;
        button(
            text(label)
                .size(11.5)
                .font(if active { semibold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { ink1 } else { ink3 }),
        )
        .padding([4, 11])
        .style(flat_button(
            if active { p.bg_paper } else { Color::TRANSPARENT },
            if active { p.bg_paper } else { p.bg_tint_hover },
            ink1,
            7.0.into(),
        ))
        .on_press(Message::SelectSshTab(target))
    };

    let tab_switch = container(
        row![
            seg_btn(SshTab::Terminal, "终端"),
            seg_btn(SshTab::Sftp, "SFTP"),
            seg_btn(SshTab::AiStreams, "AI 实时终端"),
            seg_btn(SshTab::Overview, "审计历史"),
        ]
        .spacing(2),
    )
    .padding(3)
    .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into()));

    let active_srv = app
        .ssh
        .servers
        .iter()
        .find(|s| app.ssh.selected_id.as_deref() == Some(s.id.as_str()));
    let active_host_lbl = active_srv
        .map(|s| format!("{} · {}@{}", s.name, s.username, s.host))
        .unwrap_or_else(|| "未选择主机".into());

    let top_header = container(
        row![
            container(
                text(active_host_lbl)
                    .size(12.0)
                    .font(mono_font())
                    .wrapping(text::Wrapping::None)
                    .color(brand_deep),
            )
            .padding([4, 10])
            .style(move |_| flat_surface(p.brand_soft, capsule_cut_radius())),
            tab_switch,
            space::horizontal(),
            leaf_primary_btn("刷新", p, Message::LoadSsh),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .height(Length::Fixed(52.0))
    .width(Length::Fill)
    .padding(Padding::from([0, 18]))
    .align_y(Alignment::Center);

    let right_body: Element<'a, Message> = match tab {
        SshTab::Terminal => {
            let prompt_prefix = active_srv
                .map(|s| format!("{}@{}:~$", s.username, s.host))
                .unwrap_or_else(|| "ssh:~$".into());

            let term_toolbar = row![
                leaf_dot(7.0, if active_srv.is_some() { brand } else { rgba(p.ink_4) }),
                text(if app.ssh.term_running {
                    "正在执行远端命令…"
                } else if active_srv.is_some() {
                    "交互式 SSH 命令终端"
                } else {
                    "请先在左侧选择一台服务器"
                })
                .size(11.5)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink2),
                space::horizontal(),
                button(
                    text("↑ 历史")
                        .size(10.8)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .padding([3, 8])
                .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 7.0.into()))
                .on_press(Message::SshTermHistoryStep(-1)),
                button(
                    text("↓ 下一条")
                        .size(10.8)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .padding([3, 8])
                .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 7.0.into()))
                .on_press(Message::SshTermHistoryStep(1)),
                button(
                    text("清屏")
                        .size(10.8)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .padding([3, 8])
                .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 7.0.into()))
                .on_press(Message::SshTermClear),
                button(
                    text("Web PTY ↗")
                        .size(10.8)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .padding([3, 9])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, capsule_cut_radius()))
                .on_press(Message::SshOpenWebTerminal),
            ]
            .spacing(6)
            .align_y(Alignment::Center);

            let mut out_col = column![].spacing(4);
            if app.ssh.term_lines.is_empty() {
                out_col = out_col.push(
                    text("输入命令并回车执行（支持历史命令上下切换、ANSI 转义清理与清屏）。\n常用示例：uname -a · df -h · systemctl status · ls -la")
                        .size(12.0)
                        .font(mono_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                );
            } else {
                for line in &app.ssh.term_lines {
                    let (fg, is_bold) = match line.kind {
                        SshTermLineKind::Prompt => (brand_deep, true),
                        SshTermLineKind::Output => (ink1, false),
                        SshTermLineKind::Error => (coral, false),
                        SshTermLineKind::Info => (ink3, false),
                    };
                    out_col = out_col.push(
                        text(line.text.clone())
                            .size(12.0)
                            .font(if is_bold { bold_font() } else { mono_font() })
                            .shaping(text::Shaping::Advanced)
                            .color(fg),
                    );
                }
            }

            let cmd_bar_inner = container(
                row![
                    text(prompt_prefix)
                        .size(12.0)
                        .font(mono_font())
                        .wrapping(text::Wrapping::None)
                        .color(brand_deep),
                    text_input("输入远程命令并回车执行…", &app.ssh.term_input)
                        .on_input(Message::SshTermInputChanged)
                        .on_submit(Message::SshTermRun)
                        .font(mono_font())
                        .size(12.5)
                        .padding([6, 6])
                        .style(borderless_input(p)),
                    leaf_primary_btn(
                        if app.ssh.term_running { "执行中…" } else { "执行" },
                        p,
                        Message::SshTermRun,
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([6, 12])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 14.0.into()));

            // Reserve space on the right for the floating CodeChatDock launcher when collapsed
            let cmd_bar = container(cmd_bar_inner)
                .width(Length::Fill)
                .padding(Padding {
                    right: if app.code_chat.open { 0.0 } else { 62.0 },
                    ..Padding::ZERO
                });

            column![
                term_toolbar,
                container(paper_scroll(out_col, p).width(Length::Fill).height(Length::Fill))
                    .padding(16)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .style(move |_| flat_surface(p.bg_code, 16.0.into())),
                cmd_bar,
            ]
            .spacing(10)
            .height(Length::Fill)
            .into()
        }
        SshTab::Overview => {
            let mut hcol = column![].spacing(8);
            if app.ssh.history.is_empty() {
                hcol = hcol.push(
                    container(
                        column![
                            ui_icon(UiIcon::Doc, 24.0, ink3),
                            text("选择左侧 SSH 主机查看命令审计轨迹")
                                .size(12.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        ]
                        .spacing(8)
                        .align_x(Alignment::Center),
                    )
                    .padding(44)
                    .width(Length::Fill)
                    .align_x(Alignment::Center)
                    .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into())),
                );
            } else {
                for item in app.ssh.history.iter().take(40) {
                    hcol = hcol.push(
                        container(
                            column![
                                row![
                                    text(item.action.clone())
                                        .size(12.0)
                                        .font(mono_font())
                                        .color(ink1)
                                        .width(Length::Fill),
                                    text(item.remote_path.clone().unwrap_or_default())
                                        .size(11.0)
                                        .font(mono_font())
                                        .color(brand_deep),
                                ],
                                text(item.summary.clone())
                                    .size(11.5)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                            ]
                            .spacing(4),
                        )
                        .padding(Padding::from([10, 14]))
                        .style(move |_| flat_surface(p.bg_tint_solid, 13.0.into())),
                    );
                }
            }
            paper_scroll(hcol, p).width(Length::Fill).height(Length::Fill).into()
        }
        SshTab::AiStreams => {
            let mut col = column![].spacing(10);
            if app.ssh.ai_streams.is_empty() {
                col = col.push(
                    container(
                        column![
                            dock_icon(DockIcon::Ssh, 24.0, ink3),
                            text("当前没有正在运行远程 SSH 命令的 AI 会话")
                                .size(12.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        ]
                        .spacing(8)
                        .align_x(Alignment::Center),
                    )
                    .padding(44)
                    .width(Length::Fill)
                    .align_x(Alignment::Center)
                    .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into())),
                );
            } else {
                for st in &app.ssh.ai_streams {
                    col = col.push(
                        container(
                            row![
                                leaf_dot(7.5, brand),
                                column![
                                    text(format!("任务 {} · 主机 {}", st.task_id, st.server_id))
                                        .size(12.5)
                                        .font(semibold_font())
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink1),
                                    text(format!("缓冲 {} bytes", st.buffered_bytes))
                                        .size(11.0)
                                        .font(mono_font())
                                        .color(ink3),
                                ],
                                space::horizontal(),
                                leaf_primary_btn(
                                    "跳转到会话 →",
                                    p,
                                    Message::SelectTask(st.task_id.clone()),
                                ),
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                        )
                        .padding(Padding::from([12, 16]))
                        .style(move |_| flat_surface(p.bg_tint_solid, 14.0.into())),
                    );
                }
            }
            paper_scroll(col, p).width(Length::Fill).height(Length::Fill).into()
        }
        SshTab::Sftp => {
            let dir_now = if app.ssh.sftp_dir.is_empty() {
                "/"
            } else {
                app.ssh.sftp_dir.as_str()
            };
            let srv_id = app.ssh.selected_id.clone().unwrap_or_default();
            let mut entries_col = column![
                row![
                    ui_icon(UiIcon::Folder, 13.5, brand_deep),
                    text(dir_now)
                        .size(12.0)
                        .font(mono_font())
                        .color(ink1),
                    space::horizontal(),
                    button(
                        text("上传文件")
                            .size(10.8)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(p.brand_ink),
                    )
                    .padding([3, 9])
                    .style(flat_button(brand, brand_deep, p.brand_ink, capsule_cut_radius()))
                    .on_press(Message::SshSftpUploadPick),
                    button(
                        text("返回上级")
                            .size(10.8)
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([3, 8])
                    .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 7.0.into()))
                    .on_press(Message::SshSftpList(parent_remote_posix(dir_now))),
                    button(
                        text("刷新")
                            .size(10.8)
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                    )
                    .padding([3, 8])
                    .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 7.0.into()))
                    .on_press(Message::SshSftpList(dir_now.to_string())),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                // Inline mkdir bar
                container(
                    row![
                        text_input("新建远端目录名…", &app.ssh.sftp_mkdir_draft)
                            .on_input(Message::SshSftpMkdirDraftChanged)
                            .on_submit(Message::SshSftpMkdirSubmit)
                            .size(11.5)
                            .padding([4, 6])
                            .style(borderless_input(p)),
                        button(
                            text("+ 新建目录")
                                .size(10.8)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(brand_deep),
                        )
                        .padding([4, 9])
                        .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 7.0.into()))
                        .on_press(Message::SshSftpMkdirSubmit),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([3, 6])
                .width(Length::Fill)
                .style(move |_| flat_surface(p.bg_paper, 9.0.into())),
            ]
            .spacing(6);

            for e in &app.ssh.sftp_entries {
                let next_path = join_remote_posix(dir_now, &e.name);
                let is_dir = e.kind == "dir" || e.kind == "directory";
                let mut item_row = row![
                    button(
                        row![
                            ui_icon(
                                if is_dir { UiIcon::Folder } else { UiIcon::Doc },
                                12.5,
                                if is_dir { brand } else { ink3 },
                            ),
                            text(e.name.clone())
                                .size(11.5)
                                .font(mono_font())
                                .wrapping(text::Wrapping::None)
                                .color(if is_dir { ink1 } else { ink2 })
                                .width(Length::Fill),
                            text(e.size.map(|s| format!("{s} B")).unwrap_or_default())
                                .size(10.2)
                                .font(mono_font())
                                .color(ink3),
                        ]
                        .spacing(7)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([4, 6])
                    .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 7.0.into()))
                    .on_press(if is_dir {
                        Message::SshSftpList(next_path.clone())
                    } else {
                        Message::SshSftpPreview(next_path.clone())
                    }),
                ]
                .spacing(4)
                .align_y(Alignment::Center);

                if !is_dir {
                    item_row = item_row.push(
                        button(
                            text("下载")
                                .size(10.2)
                                .shaping(text::Shaping::Advanced)
                                .color(brand_deep),
                        )
                        .padding([3, 6])
                        .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 6.0.into()))
                        .on_press(Message::SshSftpDownload(next_path.clone())),
                    );
                }
                if !srv_id.is_empty() {
                    item_row = item_row.push(
                        button(
                            text("删除")
                                .size(10.2)
                                .shaping(text::Shaping::Advanced)
                                .color(coral),
                        )
                        .padding([3, 6])
                        .style(flat_button(Color::TRANSPARENT, p.coral_soft, coral, 6.0.into()))
                        .on_press(Message::RequestConfirm(ConfirmDialogState {
                            title: format!("删除远端{}？", if is_dir { "目录" } else { "文件" }),
                            body: format!("将永久删除远端路径：{next_path}"),
                            confirm_label: "确认删除".into(),
                            action: ConfirmAction::DeleteSshSftp(srv_id.clone(), next_path),
                        })),
                    );
                }
                entries_col = entries_col.push(item_row);
            }

            row![
                container(paper_scroll(entries_col, p))
                    .width(Length::FillPortion(5))
                    .height(Length::Fill)
                    .padding(14)
                    .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into())),
                container(paper_scroll(
                    text(if app.ssh.sftp_preview.is_empty() {
                        "点击左侧远端文件预览文本内容，或使用上方按钮上传 / 下载 / 新建目录"
                    } else {
                        app.ssh.sftp_preview.as_str()
                    })
                    .size(11.5)
                    .font(mono_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                    p,
                ))
                .width(Length::FillPortion(5))
                .height(Length::Fill)
                .padding(14)
                .style(move |_| flat_surface(p.bg_paper, 16.0.into())),
            ]
            .spacing(12)
            .height(Length::Fill)
            .into()
        }
    };

    let right_col = column![
        top_header,
        container(right_body)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding {
                top: 4.0,
                right: 18.0,
                bottom: 14.0,
                left: 18.0,
            }),
    ]
    .spacing(0)
    .width(Length::Fill)
    .height(Length::Fill);

    row![left_rail, right_col]
        .spacing(0)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// G11 · Pure-Paper `ServerModal` overlay (create & edit SSH server, masked password/key).
pub fn view_ssh_server_modal_overlay<'a>(
    app: &'a AppRuntime,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let modal = app.ssh.server_modal.as_ref()?;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);
    let is_edit = modal.editing_id.is_some();

    let field_box = |label: &'static str,
                     placeholder: &'static str,
                     val: &'a str,
                     field: SshField,
                     secure: bool| {
        let mut ti = text_input(placeholder, val)
            .on_input(move |v| Message::SshModalFieldChanged(field, v))
            .size(12.5)
            .padding([7, 10])
            .style(borderless_input(p));
        if secure {
            ti = ti.secure(true);
        }
        column![
            text(label)
                .size(11.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink2),
            container(ti)
                .width(Length::Fill)
                .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into())),
        ]
        .spacing(4)
        .width(Length::Fill)
    };

    let auth_pill = |val: &'static str, label: &'static str| {
        let active = modal.auth_type == val;
        button(
            text(label)
                .size(11.5)
                .font(if active { semibold_font() } else { ui_font() })
                .shaping(text::Shaping::Advanced)
                .color(if active { brand_deep } else { ink2 }),
        )
        .padding([5, 11])
        .style(flat_button(
            if active { p.brand_soft } else { p.bg_tint_solid },
            p.bg_tint_hover,
            ink1,
            capsule_cut_radius(),
        ))
        .on_press(Message::SshModalFieldChanged(SshField::AuthType, val.into()))
    };

    let tier_pill = |val: &'static str, label: &'static str| {
        let active = modal.env_tier == val;
        button(
            text(label)
                .size(11.5)
                .font(if active { semibold_font() } else { ui_font() })
                .shaping(text::Shaping::Advanced)
                .color(if active { brand_deep } else { ink2 }),
        )
        .padding([5, 11])
        .style(flat_button(
            if active { p.brand_soft } else { p.bg_tint_solid },
            p.bg_tint_hover,
            ink1,
            capsule_cut_radius(),
        ))
        .on_press(Message::SshModalFieldChanged(SshField::EnvTier, val.into()))
    };

    let mut form = column![
        row![
            dock_icon(DockIcon::Ssh, 18.0, rgba(p.brand)),
            text(if is_edit { "编辑 SSH 服务器" } else { "添加 SSH 服务器" })
                .size(15.5)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            space::horizontal(),
            button(ui_icon(UiIcon::Close, 15.0, ink2))
                .padding(5)
                .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 8.0.into()))
                .on_press(Message::SshCloseServerModal),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        row![
            field_box("服务器名称", "例如 prod-gpu-201", &modal.name, SshField::Name, false),
            field_box("主机地址 / IP", "192.168.1.201", &modal.host, SshField::Host, false),
        ]
        .spacing(10),
        row![
            field_box("端口", "22", &modal.port, SshField::Port, false),
            field_box("用户名", "root", &modal.username, SshField::Username, false),
        ]
        .spacing(10),
        column![
            text("认证方式")
                .size(11.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink2),
            row![
                auth_pill("agent", "SSH Agent"),
                auth_pill("key_file", "私钥文件"),
                auth_pill("password", "密码认证"),
            ]
            .spacing(8),
        ]
        .spacing(5),
    ]
    .spacing(12);

    if modal.auth_type == "key_file" {
        form = form.push(field_box(
            "私钥文件路径",
            "~/.ssh/id_ed25519 或 C:/Users/Admin/.ssh/id_ed25519",
            &modal.key_path,
            SshField::KeyPath,
            false,
        ));
    }
    if modal.auth_type != "agent" {
        form = form.push(field_box(
            if modal.auth_type == "password" {
                "登录密码（掩码保护）"
            } else {
                "私钥口令（选填，掩码保护）"
            },
            if is_edit {
                "留空则保持已保存凭据不变"
            } else {
                "输入密码或口令"
            },
            &modal.secret,
            SshField::Secret,
            true,
        ));
    }

    form = form.push(
        column![
            text("环境级别")
                .size(11.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink2),
            row![
                tier_pill("dev", "Dev"),
                tier_pill("staging", "Staging"),
                tier_pill("prod", "Prod（强制审批）"),
            ]
            .spacing(8),
        ]
        .spacing(5),
    );

    form = form.push(
        row![
            field_box("默认目录", "/workspace", &modal.default_dir, SshField::DefaultDir, false),
            field_box("备注", "用途或集群说明", &modal.notes, SshField::Notes, false),
        ]
        .spacing(10),
    );

    form = form.push(
        row![
            text(if is_edit {
                "提示：密码与私钥口令仅通过安全凭据接口更新。"
            } else {
                "提示：首次连接将自动校验并记录主机指纹。"
            })
            .size(11.0)
            .shaping(text::Shaping::Advanced)
            .color(ink3),
            space::horizontal(),
            button(
                text("取消")
                    .size(12.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([8, 16])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
            .on_press(Message::SshCloseServerModal),
            leaf_primary_btn(
                if modal.saving { "保存中…" } else { "保存配置" },
                p,
                Message::SshSaveServerModal,
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    );

    let card = container(form)
        .width(Length::Fixed(560.0))
        .padding(Padding::from([22, 24]))
        .style(move |_| flat_surface(p.bg_paper, 22.0.into()));

    Some(
        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(|_| flat_surface(Color::from_rgba(0.05, 0.08, 0.07, 0.36), 0.0.into()))
            .into(),
    )
}

// =========================================================================
// PHASE 8 (T36) · OFFICE STUDIO HUB
// =========================================================================

pub fn view_office_studio<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let top_header = container(
        row![
            dock_icon(DockIcon::Office, 18.0, brand),
            text("Office 创作台")
                .size(14.5)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            text("原生优先 · 系统应用打开 / 内置 Web 编辑器 / 定位目录")
                .size(11.8)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            space::horizontal(),
            button(
                text("+ 打开本地文档")
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([6, 12])
            .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, capsule_cut_radius()))
            .on_press(Message::PickLocalOfficeFile),
            leaf_primary_btn("刷新文档", p, Message::LoadOfficeRecents),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .height(Length::Fixed(52.0))
    .width(Length::Fill)
    .padding(Padding::from([0, 22]))
    .align_y(Alignment::Center);

    let mut modules_row = row![].spacing(10);
    for card in app.studio_catalog.iter().take(6) {
        let formats = card.formats.join(" / ");
        let mut ccol = column![
            row![
                leaf_dot(7.5, if card.ready { brand } else { rgba(p.ink_4) }),
                text(card.title.clone())
                    .size(13.5)
                    .font(bold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            ]
            .spacing(7)
            .align_y(Alignment::Center),
            text(card.subtitle.clone())
                .size(11.2)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        ]
        .spacing(6);
        if !formats.is_empty() {
            ccol = ccol.push(
                container(
                    text(formats)
                        .size(10.0)
                        .font(mono_font())
                        .color(if card.ready { brand_deep } else { ink3 }),
                )
                .padding([2, 7])
                .style(move |_| {
                    flat_surface(
                        if card.ready { p.brand_soft } else { p.bg_paper },
                        999.0.into(),
                    )
                }),
            );
        }
        if card.ready
            && let (Some(owner), Some(page)) = (card.owner.clone(), card.page.clone())
        {
            ccol = ccol.push(
                button(
                    text("Web 编辑器 ↗")
                        .size(10.5)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .padding([3, 8])
                .style(flat_button(
                    p.bg_paper,
                    p.bg_tint_hover,
                    brand_deep,
                    capsule_cut_radius(),
                ))
                .on_press(Message::OpenPluginWebPage { owner, page }),
            );
        }
        modules_row = modules_row.push(
            container(ccol)
                .width(Length::Fill)
                .padding(Padding::from([13, 15]))
                .style(move |_| flat_surface(p.bg_tint_solid, 16.0.into())),
        );
    }

    let mut recents_col = column![
        text(format!("工作区最近文档 ({})", app.office_recents.len()))
            .size(13.0)
            .font(bold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
    ]
    .spacing(8);

    if app.office_recents.is_empty() {
        recents_col = recents_col.push(
            container(
                column![
                    ui_icon(UiIcon::Doc, 24.0, ink3),
                    text("当前工作区暂未扫描到 Office / Markdown / SQLite 文档")
                        .size(12.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(8)
                .align_x(Alignment::Center),
            )
            .padding(44)
            .width(Length::Fill)
            .align_x(Alignment::Center)
            .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into())),
        );
    } else {
        for doc in app.office_recents.iter().take(30) {
            recents_col = recents_col.push(
                container(
                    row![
                        container(ui_icon(UiIcon::Doc, 14.0, brand_deep))
                            .width(Length::Fixed(28.0))
                            .height(Length::Fixed(28.0))
                            .align_x(Alignment::Center)
                            .align_y(Alignment::Center)
                            .style(move |_| flat_surface(p.brand_soft, leaf_stamp_radius())),
                        column![
                            text(doc.name.clone())
                                .size(12.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            text(doc.path.clone())
                                .size(10.5)
                                .font(mono_font())
                                .color(ink3),
                        ]
                        .spacing(1)
                        .width(Length::Fill),
                        button(
                            text("Web 编辑器 ↗")
                                .size(11.0)
                                .font(semibold_font())
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(brand_deep),
                        )
                        .padding([4, 10])
                        .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, capsule_cut_radius()))
                        .on_press(Message::OpenOfficeInWebEditor {
                            path: doc.path.clone(),
                            slot_id: doc.slot_id.clone(),
                        }),
                        button(
                            text("定位目录")
                                .size(11.0)
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                        )
                        .padding([4, 10])
                        .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, capsule_cut_radius()))
                        .on_press(Message::RevealOfficeFolder(doc.path.clone())),
                        leaf_primary_btn("系统打开 ↗", p, Message::OpenOfficePath(doc.path.clone())),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .padding(Padding::from([10, 14]))
                .style(move |_| flat_surface(p.bg_tint_solid, 14.0.into())),
            );
        }
    }

    column![
        top_header,
        container(
            column![modules_row, paper_scroll(recents_col, p).height(Length::Fill)]
                .spacing(16)
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding {
            top: 4.0,
            right: 22.0,
            bottom: 16.0,
            left: 22.0,
        }),
    ]
    .spacing(0)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

// =========================================================================
// PHASE 8 (T37–T38) · SKILLS, PLUGINS & PLUGIN PAGE HOST (INCLUDING DAILY REPORT)
// =========================================================================

pub fn view_skills<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    // G02 · Mounted built-in plugin page host (`daily-report/page.tsx`) — owns its unified 52px header
    if app.active_plugin_page.as_deref() == Some("daily-report") {
        return crate::views::workbenches::view_daily_report(app, p);
    }

    let top_header = container(
        row![
            dock_icon(DockIcon::Plugins, 18.0, brand),
            text("技能与插件")
                .size(14.5)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            space::horizontal(),
            container(
                row![
                    text_input("输入本地技能包路径或远端 URL…", &app.skill_install_path)
                        .on_input(Message::SkillInstallPathChanged)
                        .on_submit(Message::InstallSkillPackage)
                        .size(12.0)
                        .width(Length::Fixed(230.0))
                        .style(borderless_input(p)),
                    leaf_primary_btn("安装", p, Message::InstallSkillPackage),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([3, 9])
            .style(move |_| flat_surface(p.bg_tint_solid, composer_radius())),
            button(
                text("刷新")
                    .size(11.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([6, 12])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
            .on_press(Message::LoadPluginsInventory),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .height(Length::Fixed(52.0))
    .width(Length::Fill)
    .padding(Padding::from([0, 22]))
    .align_y(Alignment::Center);

    // Built-in & External HTML Plugin Pages Strip (G12 Scheme A: native Daily Report + browser launch for HTML plugins)
    let mut pages_section = column![
        text("扩展页面")
            .size(13.0)
            .font(bold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        container(
            row![
                container(ui_icon(UiIcon::Doc, 15.0, brand_deep))
                    .width(Length::Fixed(32.0))
                    .height(Length::Fixed(32.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(move |_| flat_surface(p.brand_soft, leaf_stamp_radius())),
                column![
                    text("工作日报 (Daily Report)")
                        .size(13.0)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    text("原生纯纸实现 · 日历回顾、昨日内容继承、三段式表单编辑与远端提交")
                        .size(11.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(2)
                .width(Length::Fill),
                leaf_primary_btn(
                    "打开页面 →",
                    p,
                    Message::OpenPluginPage(Some("daily-report".into())),
                ),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        )
        .padding(Padding::from([12, 16]))
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 16.0.into())),
    ]
    .spacing(8);

    if let Some(inv) = &app.plugins_inventory {
        for pkg in &inv.packages {
            if !pkg.enabled || pkg.pages.is_empty() || pkg.id == "daily-report" {
                continue;
            }
            for pg in &pkg.pages {
                pages_section = pages_section.push(
                    container(
                        row![
                            container(ui_icon(UiIcon::Doc, 14.0, ink2))
                                .width(Length::Fixed(30.0))
                                .height(Length::Fixed(30.0))
                                .align_x(Alignment::Center)
                                .align_y(Alignment::Center)
                                .style(move |_| flat_surface(p.bg_paper, leaf_stamp_radius())),
                            column![
                                text(format!("{} · {}", pkg.title, pg.title))
                                    .size(12.5)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink1),
                                text(format!("外部 HTML 插件页 · {} / {}", pkg.id, pg.id))
                                    .size(10.8)
                                    .font(mono_font())
                                    .color(ink3),
                            ]
                            .spacing(2)
                            .width(Length::Fill),
                            button(
                                text("浏览器打开 Web 页 ↗")
                                    .size(11.0)
                                    .font(semibold_font())
                                    .wrapping(text::Wrapping::None)
                                    .shaping(text::Shaping::Advanced)
                                    .color(brand_deep),
                            )
                            .padding([5, 11])
                            .style(flat_button(
                                p.brand_soft,
                                p.bg_tint_hover,
                                brand_deep,
                                capsule_cut_radius(),
                            ))
                            .on_press(Message::OpenPluginWebPage {
                                owner: pkg.id.clone(),
                                page: pg.id.clone(),
                            }),
                        ]
                        .spacing(12)
                        .align_y(Alignment::Center),
                    )
                    .padding(Padding::from([10, 14]))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_tint_solid, 14.0.into())),
                );
            }
        }
    }

    let mut content = column![pages_section].spacing(16);

    if let Some(inv) = &app.plugins_inventory {
        let mut pcol = column![
            text(format!("已安装技能包 ({})", inv.packages.len()))
                .size(13.0)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        ]
        .spacing(8);

        for pkg in &inv.packages {
            pcol = pcol.push(
                container(
                    row![
                        leaf_dot(7.5, if pkg.enabled { brand } else { rgba(p.ink_4) }),
                        column![
                            text(format!("{} ({})", pkg.title, pkg.name))
                                .size(12.5)
                                .font(bold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            text(pkg.description.clone())
                                .size(11.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                            text(format!(
                                "工具 {} · 页面 {} · 来源 {}",
                                pkg.tools.len(),
                                pkg.pages.len(),
                                pkg.origin
                            ))
                            .size(10.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                        ]
                        .width(Length::Fill)
                        .spacing(2),
                        button(
                            text(if pkg.enabled { "停用" } else { "启用" })
                                .size(11.0)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(if pkg.enabled { ink2 } else { brand_deep }),
                        )
                        .padding([5, 11])
                        .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, capsule_cut_radius()))
                        .on_press(Message::ToggleSkillPackage(pkg.id.clone(), !pkg.enabled)),
                        button(
                            text("重载")
                                .size(11.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                        )
                        .padding([5, 9])
                        .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, capsule_cut_radius()))
                        .on_press(Message::ReloadSkillPackage(pkg.id.clone())),
                        button(
                            text("卸载")
                                .size(11.0)
                                .shaping(text::Shaping::Advanced)
                                .color(coral),
                        )
                        .padding([5, 9])
                        .style(flat_button(Color::TRANSPARENT, p.coral_soft, coral, capsule_cut_radius()))
                        .on_press(Message::RequestConfirm(ConfirmDialogState {
                            title: "卸载技能包？".into(),
                            body: format!("确认移除技能包「{}」？", pkg.title),
                            confirm_label: "卸载".into(),
                            action: ConfirmAction::RemoveSkillPackage(pkg.id.clone()),
                        })),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding(Padding::from([11, 15]))
                .style(move |_| flat_surface(p.bg_tint_solid, 14.0.into())),
            );
        }
        content = content.push(pcol);

        let mut mcp_col = column![
            text(format!("MCP 服务 ({})", inv.mcp_servers.len()))
                .size(13.0)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        ]
        .spacing(6);
        for m in &inv.mcp_servers {
            mcp_col = mcp_col.push(
                container(
                    row![
                        leaf_dot(7.0, status_color(&m.status, p)),
                        text(format!("{} · {} ({} tools)", m.name, m.transport, m.tool_count))
                            .size(11.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink1)
                            .width(Length::Fill),
                        text(m.status.clone()).size(10.5).color(ink3),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding([8, 12])
                .style(move |_| flat_surface(p.bg_tint_solid, 11.0.into())),
            );
        }

        let mut cordis_col = column![
            text(format!("Cordis 运行时插件 ({})", inv.plugins.len()))
                .size(13.0)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        ]
        .spacing(6);
        for pl in &inv.plugins {
            cordis_col = cordis_col.push(
                container(
                    column![
                        row![
                            leaf_dot(6.5, status_color(&pl.status, p)),
                            text(pl.name.clone())
                                .size(11.5)
                                .font(semibold_font())
                                .color(ink1),
                            space::horizontal(),
                            text(pl.status.clone()).size(10.5).color(brand_deep),
                        ]
                        .spacing(6),
                        text(format!(
                            "依赖: [{}]  插槽: [{}]",
                            pl.dependencies.join(", "),
                            pl.slots.join(", ")
                        ))
                        .size(10.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                    ]
                    .spacing(3),
                )
                .padding([8, 12])
                .style(move |_| flat_surface(p.bg_tint_solid, 11.0.into())),
            );
        }

        content = content.push(
            row![
                container(mcp_col).width(Length::FillPortion(5)),
                container(cordis_col).width(Length::FillPortion(5)),
            ]
            .spacing(12),
        );
    }

    column![
        top_header,
        container(paper_scroll(content, p).height(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding {
                top: 4.0,
                right: 22.0,
                bottom: 16.0,
                left: 22.0,
            }),
    ]
    .spacing(0)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

// =========================================================================
// T18–T23 · REACT-ALIGNED MODALS (`SettingsModal`, `ChatHistoryModal`, `WorkspaceModal`, `Confirm`, `Toasts`)
// =========================================================================

pub fn view_modal_overlay<'a>(app: &'a AppRuntime, p: Palette) -> Option<Element<'a, Message>> {
    let kind = app.active_modal?;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let card: Element<'a, Message> = match kind {
        // -----------------------------------------------------------------
        // T18–T20 · SettingsModal (Exact React 2-Column Nav Rail + 4 Tabs)
        // -----------------------------------------------------------------
        ModalKind::Settings => {
            let nav_item = |tab: SettingsTab, label: &'static str, icon: Element<'a, Message>| {
                let active = app.settings_tab == tab;
                button(
                    row![
                        icon,
                        text(label)
                            .size(13.0)
                            .font(if active { semibold_font() } else { ui_font() })
                            .shaping(text::Shaping::Advanced)
                            .color(if active { ink1 } else { ink2 }),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
                )
                .width(Length::Fill)
                .padding(Padding::from([9, 12]))
                .style(flat_button(
                    if active { p.bg_paper } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink1,
                    11.0.into(),
                ))
                .on_press(Message::SelectSettingsTab(tab))
            };

            let nav_rail = container(
                column![
                    text("设置")
                        .size(15.5)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    column![
                        nav_item(
                            SettingsTab::General,
                            "通用",
                            dock_icon(
                                DockIcon::Settings,
                                16.0,
                                if app.settings_tab == SettingsTab::General { brand } else { ink3 },
                            ),
                        ),
                        nav_item(
                            SettingsTab::Models,
                            "模型与提供商",
                            ui_icon(
                                UiIcon::Doc,
                                16.0,
                                if app.settings_tab == SettingsTab::Models { brand } else { ink3 },
                            ),
                        ),
                        nav_item(
                            SettingsTab::SpecialModels,
                            "专用模型",
                            ui_icon(
                                UiIcon::Code,
                                16.0,
                                if app.settings_tab == SettingsTab::SpecialModels { brand } else { ink3 },
                            ),
                        ),
                        nav_item(
                            SettingsTab::PluginsAndMcp,
                            "插件状态",
                            dock_icon(
                                DockIcon::Plugins,
                                16.0,
                                if app.settings_tab == SettingsTab::PluginsAndMcp { brand } else { ink3 },
                            ),
                        ),
                    ]
                    .spacing(4),
                    space::vertical(),
                    text(format!("DPI {:.2}×", app.scale_factor))
                        .size(10.5)
                        .font(mono_font())
                        .color(ink3),
                ]
                .spacing(16)
                .height(Length::Fill),
            )
            .width(Length::Fixed(186.0))
            .height(Length::Fill)
            .padding(Padding::from([20, 14]))
            .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()));

            let right_content: Element<'a, Message> = match app.settings_tab {
                // T18 · General tab with user-approved 3-way Paper Tone selector + Watermark + Shell + Workspace
                SettingsTab::General => {
                    let shell_section: Element<'a, Message> = if let Some(sh) = &app.shell_status {
                        row![
                            column![
                                row![
                                    leaf_dot(7.0, if sh.available { brand } else { coral }),
                                    text(if sh.available {
                                        "命令运行环境可用"
                                    } else {
                                        "命令运行环境需要配置"
                                    })
                                    .size(12.5)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink1),
                                ]
                                .spacing(7)
                                .align_y(Alignment::Center),
                                text(format!(
                                    "{} · {}",
                                    sh.os,
                                    if sh.executable.is_empty() {
                                        "未检测到可执行文件"
                                    } else {
                                        &sh.executable
                                    }
                                ))
                                .size(11.5)
                                .font(mono_font())
                                .color(ink3),
                                if !sh.version.is_empty() {
                                    Element::from(
                                        text(format!("版本 {}", sh.version))
                                            .size(11.0)
                                            .font(mono_font())
                                            .color(ink3),
                                    )
                                } else {
                                    space().into()
                                },
                            ]
                            .spacing(3)
                            .width(Length::Fill),
                            button(
                                text("重新检测")
                                    .size(11.5)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(brand_deep),
                            )
                            .padding([6, 12])
                            .style(flat_button(
                                p.brand_soft,
                                p.bg_tint_hover,
                                brand_deep,
                                capsule_cut_radius(),
                            ))
                            .on_press(Message::DetectShellNow),
                        ]
                        .spacing(12)
                        .align_y(Alignment::Center)
                        .into()
                    } else {
                        row![
                            text("尚未检测本地 Shell 环境")
                                .size(12.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3)
                                .width(Length::Fill),
                            button(
                                text("检测环境")
                                    .size(11.5)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(brand_deep),
                            )
                            .padding([6, 12])
                            .style(flat_button(
                                p.brand_soft,
                                p.bg_tint_hover,
                                brand_deep,
                                capsule_cut_radius(),
                            ))
                            .on_press(Message::DetectShellNow),
                        ]
                        .align_y(Alignment::Center)
                        .into()
                    };

                    let ws_raw = app.active_workspace();
                    let ws_display = if ws_raw.is_empty() {
                        "尚未选择工作区".to_string()
                    } else {
                        ws_raw
                    };
                    let general_col = column![
                        column![
                            text("通用设置")
                                .size(17.5)
                                .font(bold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            text("自定义纸面主题、纸面水印、命令运行环境，并查看当前工作区。")
                                .size(12.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        ]
                        .spacing(4),
                        // Appearance Block: 3-way Paper Tone Swatch Cards (PureWhite / WarmCotton / FlatInk)
                        column![
                            text("纸面主题")
                                .size(12.0)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                            row![
                                paper_swatch_card(
                                    "纯白纸",
                                    "#FFFFFF",
                                    Color::from_rgb8(255, 255, 255),
                                    Color::from_rgb8(242, 246, 244),
                                    PaperTone::PureWhite,
                                    app.tone,
                                    p,
                                ),
                                paper_swatch_card(
                                    "暖棉纸",
                                    "#FAF8F3",
                                    Color::from_rgb8(250, 248, 243),
                                    Color::from_rgb8(240, 236, 228),
                                    PaperTone::WarmCotton,
                                    app.tone,
                                    p,
                                ),
                                paper_swatch_card(
                                    "墨松夜",
                                    "#121716",
                                    Color::from_rgb8(18, 23, 22),
                                    Color::from_rgb8(28, 37, 34),
                                    PaperTone::FlatInk,
                                    app.tone,
                                    p,
                                ),
                            ]
                            .spacing(10),
                        ]
                        .spacing(8),
                        // Botanical Watermark Controls
                        container(
                            column![
                                row![
                                    column![
                                        text("四叶纸面水印")
                                            .size(12.5)
                                            .font(semibold_font())
                                            .shaping(text::Shaping::Advanced)
                                            .color(ink1),
                                        text("调节对角出血水印排布、印染浓度与叶脉绘制方式")
                                            .size(11.0)
                                            .shaping(text::Shaping::Advanced)
                                            .color(ink3),
                                    ]
                                    .spacing(2),
                                ],
                                row![
                                    button(
                                        text(app.stamp_layout.label())
                                            .size(11.5)
                                            .shaping(text::Shaping::Advanced)
                                            .color(ink1),
                                    )
                                    .padding([6, 12])
                                    .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, capsule_cut_radius()))
                                    .on_press(Message::CycleStampLayout),
                                    button(
                                        text(app.art_intensity.label())
                                            .size(11.5)
                                            .shaping(text::Shaping::Advanced)
                                            .color(ink1),
                                    )
                                    .padding([6, 12])
                                    .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, capsule_cut_radius()))
                                    .on_press(Message::CycleArtIntensity),
                                    button(
                                        text(if app.veined_logo {
                                            "叶纹: 发丝羽脉版"
                                        } else {
                                            "叶纹: 经典单脉"
                                        })
                                        .size(11.5)
                                        .font(semibold_font())
                                        .shaping(text::Shaping::Advanced)
                                        .color(brand_deep),
                                    )
                                    .padding([6, 12])
                                    .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, capsule_cut_radius()))
                                    .on_press(Message::ToggleVeinedLogo),
                                ]
                                .spacing(8),
                            ]
                            .spacing(10),
                        )
                        .padding(Padding::from([12, 14]))
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_tint_solid, 14.0.into())),
                        // Shell Environment Block (exact React SettingsModal -> General placement + editable paths)
                        column![
                            row![
                                text("命令运行环境")
                                    .size(12.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink2),
                                space::horizontal(),
                                button(
                                    text("打开 Shell 引导")
                                        .size(11.0)
                                        .font(semibold_font())
                                        .shaping(text::Shaping::Advanced)
                                        .color(brand_deep),
                                )
                                .padding([3, 10])
                                .style(flat_button(
                                    p.brand_soft,
                                    p.bg_tint_hover,
                                    brand_deep,
                                    999.0.into(),
                                ))
                                .on_press(Message::OpenModal(ModalKind::ShellSetup)),
                            ]
                            .align_y(Alignment::Center),
                            container(
                                column![
                                    shell_section,
                                    row![
                                        column![
                                            text("Bash 路径（Linux / macOS / Git Bash）")
                                                .size(10.5)
                                                .shaping(text::Shaping::Advanced)
                                                .color(ink3),
                                            container(
                                                text_input("留空自动检测（如 /bin/bash）", &app.settings_draft.bash_path)
                                                    .on_input(|v| Message::SettingsShellPathChanged(false, v))
                                                    .size(11.5)
                                                    .font(mono_font())
                                                    .padding([6, 9])
                                                    .style(borderless_input(p)),
                                            )
                                            .width(Length::Fill)
                                            .style(move |_| flat_surface(p.bg_paper, 9.0.into())),
                                        ]
                                        .spacing(4)
                                        .width(Length::Fill),
                                        column![
                                            text("PowerShell 7 路径（Windows pwsh.exe）")
                                                .size(10.5)
                                                .shaping(text::Shaping::Advanced)
                                                .color(ink3),
                                            container(
                                                text_input("留空自动检测（如 pwsh.exe）", &app.settings_draft.pwsh_path)
                                                    .on_input(|v| Message::SettingsShellPathChanged(true, v))
                                                    .size(11.5)
                                                    .font(mono_font())
                                                    .padding([6, 9])
                                                    .style(borderless_input(p)),
                                            )
                                            .width(Length::Fill)
                                            .style(move |_| flat_surface(p.bg_paper, 9.0.into())),
                                        ]
                                        .spacing(4)
                                        .width(Length::Fill),
                                    ]
                                    .spacing(10),
                                ]
                                .spacing(10),
                            )
                            .padding(Padding::from([12, 14]))
                            .width(Length::Fill)
                            .style(move |_| flat_surface(p.bg_tint_solid, 14.0.into())),
                        ]
                        .spacing(8),
                        // Workspace Block
                        column![
                            text("当前工作区")
                                .size(12.0)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                            container(
                                row![
                                    ui_icon(UiIcon::Folder, 15.0, brand_deep),
                                    text(ws_display)
                                        .size(11.5)
                                        .font(mono_font())
                                        .color(ink1),
                                ]
                                .spacing(8)
                                .align_y(Alignment::Center),
                            )
                            .padding(Padding::from([11, 14]))
                            .width(Length::Fill)
                            .style(move |_| flat_surface(p.bg_tint_solid, 14.0.into())),
                        ]
                        .spacing(8),
                    ]
                    .spacing(16);

                    paper_scroll(general_col, p).height(Length::Fill).into()
                }
                // G05 (T19) · Editable Models & Providers
                SettingsTab::Models => {
                    let mut mcol = column![
                        row![
                            column![
                                text("模型与提供商")
                                    .size(17.5)
                                    .font(bold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink1),
                                text("点击模型标签切换默认编排模型，或展开卡片编辑提供商 URL、协议、API Key 与模型清单。")
                                    .size(12.0)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                            ]
                            .spacing(4)
                            .width(Length::Fill),
                            button(
                                text("+ 新增提供商")
                                    .size(11.5)
                                    .font(semibold_font())
                                    .wrapping(text::Wrapping::None)
                                    .shaping(text::Shaping::Advanced)
                                    .color(brand_deep),
                            )
                            .padding([6, 12])
                            .style(flat_button(
                                p.brand_soft,
                                p.bg_tint_hover,
                                brand_deep,
                                capsule_cut_radius(),
                            ))
                            .on_press(Message::SettingsAddProvider),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    ]
                    .spacing(12);

                    if let Some(fs) = &app.full_settings {
                        mcol = mcol.push(
                            container(
                                row![
                                    leaf_dot(7.5, brand),
                                    column![
                                        text("当前默认编排模型")
                                            .size(11.0)
                                            .shaping(text::Shaping::Advanced)
                                            .color(ink3),
                                        text(format!("{} · {}", fs.orchestrator_provider, fs.orchestrator_model))
                                            .size(13.0)
                                            .font(bold_font())
                                            .color(ink1),
                                    ]
                                    .spacing(1),
                                    space::horizontal(),
                                    container(
                                        text(format!("思考 {}", fs.reasoning_effort))
                                            .size(11.0)
                                            .font(semibold_font())
                                            .shaping(text::Shaping::Advanced)
                                            .color(brand_deep),
                                    )
                                    .padding([3, 10])
                                    .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
                                ]
                                .spacing(10)
                                .align_y(Alignment::Center),
                            )
                            .padding(Padding::from([11, 14]))
                            .width(Length::Fill)
                            .style(move |_| flat_surface(p.brand_mist, 14.0.into())),
                        );

                        for (idx, pr) in app.settings_draft.providers.iter().enumerate() {
                            let is_editing = app.settings_draft.editing_provider_idx == Some(idx);
                            let proto = match pr.api_type.as_str() {
                                "anthropic-messages" => "Anthropic",
                                "openai-responses" => "Responses",
                                _ => "Chat",
                            };
                            let parsed_models: Vec<String> = pr
                                .models_csv
                                .split([',', '\n', ';'])
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                                .collect();
                            let mut model_chips = row![].spacing(6).align_y(Alignment::Center);
                            for mid in parsed_models.iter().take(8) {
                                let is_cur = pr.id == fs.orchestrator_provider
                                    && *mid == fs.orchestrator_model;
                                model_chips = model_chips.push(
                                    button(
                                        text(mid.clone())
                                            .size(11.0)
                                            .font(if is_cur { semibold_font() } else { mono_font() })
                                            .color(if is_cur { p.brand_ink } else { ink2 }),
                                    )
                                    .padding([4, 9])
                                    .style(flat_button(
                                        if is_cur { brand } else { p.bg_paper },
                                        p.bg_tint_hover,
                                        ink1,
                                        capsule_cut_radius(),
                                    ))
                                    .on_press(Message::SelectModel(pr.id.clone(), mid.clone())),
                                );
                            }

                            let mut card_col = column![
                                row![
                                    text(if pr.display_name.is_empty() {
                                        pr.id.clone()
                                    } else {
                                        pr.display_name.clone()
                                    })
                                    .size(13.0)
                                    .font(bold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink1),
                                    container(
                                        text(proto)
                                            .size(10.0)
                                            .font(mono_font())
                                            .color(ink2),
                                    )
                                    .padding([2, 7])
                                    .style(move |_| flat_surface(p.bg_paper, 999.0.into())),
                                    space::horizontal(),
                                    container(
                                        text(if pr.has_api_key || !pr.api_key_input.is_empty() {
                                            "Key 已配置"
                                        } else {
                                            "未配置 Key"
                                        })
                                        .size(10.5)
                                        .font(semibold_font())
                                        .shaping(text::Shaping::Advanced)
                                        .color(if pr.has_api_key || !pr.api_key_input.is_empty() {
                                            brand_deep
                                        } else {
                                            ink3
                                        }),
                                    )
                                    .padding([2, 8])
                                    .style(move |_| {
                                        flat_surface(
                                            if pr.has_api_key || !pr.api_key_input.is_empty() {
                                                p.brand_soft
                                            } else {
                                                p.bg_paper
                                            },
                                            999.0.into(),
                                        )
                                    }),
                                    button(
                                        text(if is_editing { "收起" } else { "编辑" })
                                            .size(11.0)
                                            .font(semibold_font())
                                            .shaping(text::Shaping::Advanced)
                                            .color(if is_editing { brand_deep } else { ink2 }),
                                    )
                                    .padding([3, 9])
                                    .style(flat_button(
                                        if is_editing { p.brand_soft } else { p.bg_paper },
                                        p.bg_tint_hover,
                                        ink1,
                                        999.0.into(),
                                    ))
                                    .on_press(Message::SettingsEditProvider(if is_editing {
                                        None
                                    } else {
                                        Some(idx)
                                    })),
                                ]
                                .spacing(8)
                                .align_y(Alignment::Center),
                                text(pr.url.clone())
                                    .size(11.0)
                                    .font(mono_font())
                                    .color(ink3),
                                paper_scroll_x(model_chips, p),
                            ]
                            .spacing(7);

                            if is_editing {
                                let proto_pill = |label: &'static str, code: &'static str| {
                                    let active = pr.api_type == code;
                                    button(
                                        text(label)
                                            .size(11.0)
                                            .font(if active { bold_font() } else { semibold_font() })
                                            .shaping(text::Shaping::Advanced)
                                            .color(if active { brand_deep } else { ink3 }),
                                    )
                                    .padding([4, 9])
                                    .style(flat_button(
                                        if active { p.brand_soft } else { p.bg_paper },
                                        p.bg_tint_hover,
                                        ink1,
                                        999.0.into(),
                                    ))
                                    .on_press(Message::SettingsProviderField(
                                        idx,
                                        ProviderField::ApiType,
                                        code.into(),
                                    ))
                                };

                                card_col = card_col.push(
                                    container(
                                        column![
                                            row![
                                                column![
                                                    text("显示名称").size(10.5).shaping(text::Shaping::Advanced).color(ink3),
                                                    container(
                                                        text_input("例如：OpenAI / DeepSeek", &pr.display_name)
                                                            .on_input(move |v| Message::SettingsProviderField(idx, ProviderField::DisplayName, v))
                                                            .size(12.0)
                                                            .padding([6, 9])
                                                            .style(borderless_input(p)),
                                                    )
                                                    .width(Length::Fill)
                                                    .style(move |_| flat_surface(p.bg_paper, 9.0.into())),
                                                ]
                                                .spacing(3)
                                                .width(Length::Fill),
                                                column![
                                                    text("提供商 ID").size(10.5).shaping(text::Shaping::Advanced).color(ink3),
                                                    container(
                                                        text_input("provider_id", &pr.id)
                                                            .on_input(move |v| Message::SettingsProviderField(idx, ProviderField::Id, v))
                                                            .size(12.0)
                                                            .font(mono_font())
                                                            .padding([6, 9])
                                                            .style(borderless_input(p)),
                                                    )
                                                    .width(Length::Fill)
                                                    .style(move |_| flat_surface(p.bg_paper, 9.0.into())),
                                                ]
                                                .spacing(3)
                                                .width(Length::Fill),
                                            ]
                                            .spacing(8),
                                            row![
                                                text("接口协议").size(11.0).font(semibold_font()).shaping(text::Shaping::Advanced).color(ink3),
                                                proto_pill("OpenAI Chat", "openai_compatible"),
                                                proto_pill("OpenAI Responses", "openai-responses"),
                                                proto_pill("Anthropic Messages", "anthropic-messages"),
                                            ]
                                            .spacing(6)
                                            .align_y(Alignment::Center),
                                            column![
                                                text("Base URL").size(10.5).shaping(text::Shaping::Advanced).color(ink3),
                                                container(
                                                    text_input("https://api.openai.com/v1", &pr.url)
                                                        .on_input(move |v| Message::SettingsProviderField(idx, ProviderField::Url, v))
                                                        .size(12.0)
                                                        .font(mono_font())
                                                        .padding([6, 9])
                                                        .style(borderless_input(p)),
                                                )
                                                .width(Length::Fill)
                                                .style(move |_| flat_surface(p.bg_paper, 9.0.into())),
                                            ]
                                            .spacing(3),
                                            column![
                                                text(if pr.has_api_key {
                                                    "API Key（已配置，留空保持原 Key 不变）"
                                                } else {
                                                    "API Key"
                                                })
                                                .size(10.5)
                                                .shaping(text::Shaping::Advanced)
                                                .color(ink3),
                                                container(
                                                    text_input("sk-...", &pr.api_key_input)
                                                        .on_input(move |v| Message::SettingsProviderField(idx, ProviderField::ApiKey, v))
                                                        .secure(true)
                                                        .size(12.0)
                                                        .font(mono_font())
                                                        .padding([6, 9])
                                                        .style(borderless_input(p)),
                                                )
                                                .width(Length::Fill)
                                                .style(move |_| flat_surface(p.bg_paper, 9.0.into())),
                                            ]
                                            .spacing(3),
                                            column![
                                                text("模型列表（逗号分隔）").size(10.5).shaping(text::Shaping::Advanced).color(ink3),
                                                container(
                                                    text_input("gpt-4o, claude-3-7-sonnet, deepseek-chat", &pr.models_csv)
                                                        .on_input(move |v| Message::SettingsProviderField(idx, ProviderField::ModelsCsv, v))
                                                        .size(12.0)
                                                        .font(mono_font())
                                                        .padding([6, 9])
                                                        .style(borderless_input(p)),
                                                )
                                                .width(Length::Fill)
                                                .style(move |_| flat_surface(p.bg_paper, 9.0.into())),
                                            ]
                                            .spacing(3),
                                            row![
                                                space::horizontal(),
                                                button(
                                                    text("删除此提供商")
                                                        .size(11.5)
                                                        .font(semibold_font())
                                                        .shaping(text::Shaping::Advanced)
                                                        .color(coral),
                                                )
                                                .padding([5, 11])
                                                .style(flat_button(p.coral_soft, p.bg_tint_hover, coral, 999.0.into()))
                                                .on_press(Message::SettingsDeleteProvider(idx)),
                                            ],
                                        ]
                                        .spacing(8),
                                    )
                                    .width(Length::Fill)
                                    .padding(Padding::from([10, 12]))
                                    .style(move |_| flat_surface(p.bg_tint_panel, 12.0.into())),
                                );
                            }

                            mcol = mcol.push(
                                container(card_col)
                                    .padding(Padding::from([12, 14]))
                                    .width(Length::Fill)
                                    .style(move |_| flat_surface(p.bg_tint_solid, 14.0.into())),
                            );
                        }
                    } else {
                        mcol = mcol.push(
                            text("正在读取模型与提供商配置…")
                                .size(12.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        );
                    }
                    paper_scroll(mcol, p).height(Length::Fill).into()
                }
                // G05 (T20) · Editable Special Models (`专用模型`)
                SettingsTab::SpecialModels => {
                    let mut scol = column![
                        column![
                            text("专用模型")
                                .size(17.5)
                                .font(bold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            text("为视觉理解、子代理委派与联网搜索选择专用模型或服务，修改后点击底部保存生效。")
                                .size(12.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        ]
                        .spacing(4),
                    ]
                    .spacing(12);

                    if app.full_settings.is_some() {
                        let all_models: Vec<(String, String)> = app
                            .settings_draft
                            .providers
                            .iter()
                            .flat_map(|pr| {
                                pr.models_csv
                                    .split([',', '\n', ';'])
                                    .map(|s| s.trim().to_string())
                                    .filter(|s| !s.is_empty())
                                    .map(|m| (pr.id.clone(), m))
                                    .collect::<Vec<_>>()
                            })
                            .collect();

                        let special_picker = |title: &'static str,
                                              desc: &'static str,
                                              role: SpecialModelRole,
                                              cur_prov: &str,
                                              cur_model: &str| {
                            let is_follow = cur_model.is_empty();
                            let mut chips = row![
                                button(
                                    text("跟随主模型")
                                        .size(11.0)
                                        .font(if is_follow { bold_font() } else { semibold_font() })
                                        .shaping(text::Shaping::Advanced)
                                        .color(if is_follow { p.brand_ink } else { ink2 }),
                                )
                                .padding([4, 10])
                                .style(flat_button(
                                    if is_follow { brand } else { p.bg_paper },
                                    p.bg_tint_hover,
                                    ink1,
                                    999.0.into(),
                                ))
                                .on_press(Message::SettingsSetSpecialModel(
                                    role,
                                    String::new(),
                                    String::new(),
                                )),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center);

                            for (pid, mid) in all_models.iter().take(12) {
                                let active = cur_prov == pid && cur_model == mid;
                                chips = chips.push(
                                    button(
                                        text(format!("{pid}/{mid}"))
                                            .size(11.0)
                                            .font(if active { semibold_font() } else { mono_font() })
                                            .color(if active { p.brand_ink } else { ink2 }),
                                    )
                                    .padding([4, 9])
                                    .style(flat_button(
                                        if active { brand } else { p.bg_paper },
                                        p.bg_tint_hover,
                                        ink1,
                                        999.0.into(),
                                    ))
                                    .on_press(Message::SettingsSetSpecialModel(
                                        role,
                                        pid.clone(),
                                        mid.clone(),
                                    )),
                                );
                            }

                            container(
                                column![
                                    row![
                                        column![
                                            text(title)
                                                .size(13.0)
                                                .font(semibold_font())
                                                .shaping(text::Shaping::Advanced)
                                                .color(ink1),
                                            text(desc)
                                                .size(11.5)
                                                .shaping(text::Shaping::Advanced)
                                                .color(ink3),
                                        ]
                                        .spacing(2)
                                        .width(Length::Fill),
                                        container(
                                            text(if is_follow {
                                                "跟随主编排模型".into()
                                            } else {
                                                format!("{cur_prov} · {cur_model}")
                                            })
                                            .size(11.0)
                                            .font(mono_font())
                                            .color(if is_follow { ink3 } else { brand_deep }),
                                        )
                                        .padding([3, 9])
                                        .style(move |_| {
                                            flat_surface(
                                                if is_follow { p.bg_paper } else { p.brand_soft },
                                                999.0.into(),
                                            )
                                        }),
                                    ]
                                    .align_y(Alignment::Center),
                                    paper_scroll_x(chips, p),
                                ]
                                .spacing(8),
                            )
                            .padding(Padding::from([12, 14]))
                            .width(Length::Fill)
                            .style(move |_| flat_surface(p.bg_tint_solid, 14.0.into()))
                        };

                        let mut search_chips = row![].spacing(6).align_y(Alignment::Center);
                        for (val, label) in [
                            ("", "关闭"),
                            ("tavily", "Tavily"),
                            ("exa", "Exa"),
                            ("serper", "Serper"),
                            ("brave", "Brave"),
                            ("bocha", "博查 Bocha"),
                        ] {
                            let active = app.settings_draft.web_search_provider == val;
                            search_chips = search_chips.push(
                                button(
                                    text(label)
                                        .size(11.5)
                                        .font(if active { bold_font() } else { semibold_font() })
                                        .shaping(text::Shaping::Advanced)
                                        .color(if active { p.brand_ink } else { ink2 }),
                                )
                                .padding([5, 11])
                                .style(flat_button(
                                    if active { brand } else { p.bg_paper },
                                    p.bg_tint_hover,
                                    ink1,
                                    999.0.into(),
                                ))
                                .on_press(Message::SettingsSetWebSearch(val.into())),
                            );
                        }

                        scol = scol
                            .push(special_picker(
                                "视觉理解模型",
                                "用于分析截图、设计稿与图片附件",
                                SpecialModelRole::Visual,
                                &app.settings_draft.visual_provider,
                                &app.settings_draft.visual_model,
                            ))
                            .push(special_picker(
                                "子代理委派模型",
                                "用于独立子代理任务执行与代码审查",
                                SpecialModelRole::Delegate,
                                &app.settings_draft.delegate_provider,
                                &app.settings_draft.delegate_model,
                            ))
                            .push(
                                container(
                                    column![
                                        text("联网搜索服务")
                                            .size(13.0)
                                            .font(semibold_font())
                                            .shaping(text::Shaping::Advanced)
                                            .color(ink1),
                                        text("用于实时网页检索与外部文档查询")
                                            .size(11.5)
                                            .shaping(text::Shaping::Advanced)
                                            .color(ink3),
                                        search_chips,
                                    ]
                                    .spacing(7),
                                )
                                .padding(Padding::from([12, 14]))
                                .width(Length::Fill)
                                .style(move |_| flat_surface(p.bg_tint_solid, 14.0.into())),
                            );
                    } else {
                        scol = scol.push(
                            text("正在读取专用模型配置…")
                                .size(12.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        );
                    }
                    paper_scroll(scol, p).height(Length::Fill).into()
                }
                // T20 · Plugins Status (`插件状态`)
                SettingsTab::PluginsAndMcp => {
                    let mut pcol = column![
                        row![
                            column![
                                text("插件状态")
                                    .size(17.5)
                                    .font(bold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink1),
                                text("查看已安装的技能包、MCP 服务连接与 Cordis 运行时插件状态。")
                                    .size(12.0)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                            ]
                            .spacing(4)
                            .width(Length::Fill),
                            leaf_primary_btn(
                                "打开插件工作台 →",
                                p,
                                Message::SelectDock(ActiveDock::Plugins),
                            ),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    ]
                    .spacing(12);

                    if let Some(inv) = &app.plugins_inventory {
                        pcol = pcol.push(
                            row![
                                stat_pill("技能包", inv.packages.len(), p),
                                stat_pill("MCP 服务", inv.mcp_servers.len(), p),
                                stat_pill("运行时插件", inv.plugins.len(), p),
                            ]
                            .spacing(10),
                        );

                        if !inv.mcp_servers.is_empty() {
                            pcol = pcol.push(
                                text("MCP 服务")
                                    .size(12.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink2),
                            );
                            for m in &inv.mcp_servers {
                                pcol = pcol.push(
                                    container(
                                        row![
                                            leaf_dot(7.0, status_color(&m.status, p)),
                                            text(format!("{} · {}", m.name, m.transport))
                                                .size(12.0)
                                                .font(semibold_font())
                                                .color(ink1)
                                                .width(Length::Fill),
                                            text(format!("{} tools", m.tool_count))
                                                .size(11.0)
                                                .font(mono_font())
                                                .color(ink3),
                                            text(m.status.clone())
                                                .size(11.0)
                                                .color(brand_deep),
                                        ]
                                        .spacing(8)
                                        .align_y(Alignment::Center),
                                    )
                                    .padding(Padding::from([9, 12]))
                                    .width(Length::Fill)
                                    .style(move |_| flat_surface(p.bg_tint_solid, 12.0.into())),
                                );
                            }
                        }
                    } else {
                        pcol = pcol.push(
                            text("正在加载插件与 MCP 清单…")
                                .size(12.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        );
                    }
                    paper_scroll(pcol, p).height(Length::Fill).into()
                }
            };

            let mut right_col = column![
                row![
                    space::horizontal(),
                    button(
                        container(ui_icon(UiIcon::Close, 15.0, ink2))
                            .width(Length::Fill)
                            .height(Length::Fill)
                            .align_x(Alignment::Center)
                            .align_y(Alignment::Center),
                    )
                    .width(Length::Fixed(28.0))
                    .height(Length::Fixed(28.0))
                    .padding(0)
                    .style(flat_button(
                        Color::TRANSPARENT,
                        p.bg_tint_solid,
                        ink1,
                        8.0.into(),
                    ))
                    .on_press(Message::CloseModal),
                ],
                right_content,
            ]
            .spacing(8)
            .height(Length::Fill);

            if app.settings_draft.dirty {
                right_col = right_col.push(
                    container(
                        row![
                            leaf_dot(7.0, brand),
                            text("有未保存的设置更改")
                                .size(12.0)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(brand_deep),
                            space::horizontal(),
                            button(
                                text("放弃修改")
                                    .size(12.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink2),
                            )
                            .padding([6, 12])
                            .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 999.0.into()))
                            .on_press(Message::SettingsDiscard),
                            leaf_primary_btn(
                                if app.settings_draft.saving {
                                    "保存中…"
                                } else {
                                    "保存设置"
                                },
                                p,
                                Message::SettingsSave,
                            ),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding(Padding::from([9, 14]))
                    .style(move |_| flat_surface(p.brand_mist, 14.0.into())),
                );
            }

            let right_pane = container(right_col)
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(Padding::from([14, 22]));

            container(
                row![nav_rail, right_pane]
                    .spacing(0)
                    .width(Length::Fill)
                    .height(Length::Fill),
            )
            .width(Length::Fixed(820.0))
            .height(Length::Fixed(580.0))
            .clip(true)
            .style(move |_| flat_surface(p.bg_paper, 22.0.into()))
            .into()
        }

        // -----------------------------------------------------------------
        // T21 · ChatHistoryModal (Exact React `查找聊天内容` with Scope + 4 Tabs)
        // -----------------------------------------------------------------
        ModalKind::History => {
            let scope_btn = |sc: HistoryScope, label: &'static str| {
                let active = app.history_scope == sc;
                button(
                    text(label)
                        .size(11.5)
                        .font(if active { semibold_font() } else { ui_font() })
                        .shaping(text::Shaping::Advanced)
                        .color(if active { ink1 } else { ink3 }),
                )
                .padding([4, 10])
                .style(flat_button(
                    if active { p.bg_paper } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink1,
                    7.0.into(),
                ))
                .on_press(Message::SelectHistoryScope(sc))
            };

            let scope_seg = container(
                row![
                    scope_btn(HistoryScope::Session, "当前会话"),
                    scope_btn(HistoryScope::All, "全部会话"),
                ]
                .spacing(2),
            )
            .padding(3)
            .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into()));

            let tab_btn = |tb: HistoryTab, label: &'static str| {
                let active = app.history_tab == tb;
                button(
                    text(label)
                        .size(12.0)
                        .font(if active { semibold_font() } else { ui_font() })
                        .shaping(text::Shaping::Advanced)
                        .color(if active { brand_deep } else { ink2 }),
                )
                .padding([5, 13])
                .style(flat_button(
                    if active { p.brand_soft } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink1,
                    capsule_cut_radius(),
                ))
                .on_press(Message::SelectHistoryTab(tb))
            };

            let search_bar = row![
                container(
                    row![
                        ui_icon(UiIcon::Search, 14.0, ink3),
                        text_input("检索聊天内容、代码片段或文件名…", &app.history_query)
                            .on_input(Message::HistoryQueryChanged)
                            .on_submit(Message::SearchHistorySubmit)
                            .size(13.0)
                            .padding([4, 0])
                            .style(borderless_input(p)),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding([5, 12])
                .width(Length::Fill)
                .style(move |_| flat_surface(p.bg_tint_solid, 12.0.into())),
                leaf_primary_btn("搜索", p, Message::SearchHistorySubmit),
            ]
            .spacing(10)
            .align_y(Alignment::Center);

            let tabs_row = row![
                tab_btn(HistoryTab::All, "全部"),
                tab_btn(HistoryTab::Images, "图片"),
                tab_btn(HistoryTab::Files, "文件"),
                tab_btn(HistoryTab::Dates, "日期"),
                space::horizontal(),
                scope_seg,
            ]
            .spacing(6)
            .align_y(Alignment::Center);

            let results_body: Element<'a, Message> = match app.history_tab {
                HistoryTab::All => {
                    let mut list = column![].spacing(7);
                    let active_id = app.active_task_id.as_deref();
                    let filtered: Vec<_> = app
                        .history_messages
                        .iter()
                        .filter(|m| {
                            app.history_scope == HistoryScope::All
                                || active_id.is_none_or(|id| m.task_id == id)
                        })
                        .take(40)
                        .collect();
                    if filtered.is_empty() {
                        list = list.push(
                            container(
                                column![
                                    ui_icon(UiIcon::Search, 22.0, ink3),
                                    text("输入关键词按回车搜索历史消息与记录")
                                        .size(12.5)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink3),
                                ]
                                .spacing(8)
                                .align_x(Alignment::Center),
                            )
                            .padding(36)
                            .width(Length::Fill)
                            .align_x(Alignment::Center),
                        );
                    } else {
                        for m in filtered {
                            let is_user = m.role == "user";
                            let title_one_line: String = {
                                let clean = m
                                    .task_title
                                    .split_whitespace()
                                    .collect::<Vec<_>>()
                                    .join(" ");
                                if clean.chars().count() > 44 {
                                    format!("{}…", clean.chars().take(44).collect::<String>())
                                } else if clean.is_empty() {
                                    "会话记录".into()
                                } else {
                                    clean
                                }
                            };
                            let snippet_clean: String = {
                                let clean = m
                                    .text
                                    .split_whitespace()
                                    .collect::<Vec<_>>()
                                    .join(" ");
                                if clean.chars().count() > 130 {
                                    format!("{}…", clean.chars().take(130).collect::<String>())
                                } else {
                                    clean
                                }
                            };
                            list = list.push(
                                button(
                                    column![
                                        row![
                                            container(
                                                text(if is_user { "你" } else { "AI" })
                                                    .size(10.0)
                                                    .font(semibold_font())
                                                    .wrapping(text::Wrapping::None)
                                                    .color(if is_user { brand_deep } else { ink2 }),
                                            )
                                            .padding([2, 7])
                                            .style(move |_| {
                                                flat_surface(
                                                    if is_user { p.brand_soft } else { p.bg_paper },
                                                    999.0.into(),
                                                )
                                            }),
                                            text(title_one_line)
                                                .size(12.0)
                                                .font(semibold_font())
                                                .wrapping(text::Wrapping::None)
                                                .shaping(text::Shaping::Advanced)
                                                .color(ink1),
                                        ]
                                        .spacing(7)
                                        .align_y(Alignment::Center),
                                        text(snippet_clean)
                                            .size(11.5)
                                            .shaping(text::Shaping::Advanced)
                                            .color(ink2),
                                    ]
                                    .spacing(4),
                                )
                                .width(Length::Fill)
                                .padding(Padding::from([10, 12]))
                                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 12.0.into()))
                                .on_press(Message::JumpToHistoryTask(m.task_id.clone())),
                            );
                        }
                    }
                    paper_scroll(list, p).height(Length::Fixed(370.0)).into()
                }
                // G06 · Real Monthly Calendar Grid (`日期` Tab) with per-day message counts + click-to-filter
                HistoryTab::Dates => {
                    let month = if !app.history_month.is_empty() {
                        app.history_month.clone()
                    } else if !app.history_calendar.month.is_empty() {
                        app.history_calendar.month.clone()
                    } else {
                        "2026-11".to_string()
                    };
                    let cells = build_calendar_month_cells(&month, &app.history_calendar.days);
                    let active_days = cells.iter().filter(|c| c.day > 0 && c.count > 0).count();
                    let month_label = if let Some((y, m)) = month.split_once('-') {
                        format!("{y} 年 {m} 月")
                    } else {
                        month.clone()
                    };

                    let mut wk_hdr = row![].spacing(3);
                    for w in ["一", "二", "三", "四", "五", "六", "日"] {
                        wk_hdr = wk_hdr.push(
                            container(
                                text(w)
                                    .size(10.5)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(rgba(p.ink_4)),
                            )
                            .width(Length::Fill)
                            .align_x(Alignment::Center),
                        );
                    }

                    let mut cal_col = column![
                        row![
                            text(month_label)
                                .size(13.5)
                                .font(bold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            space::horizontal(),
                            button(text("‹").size(14.0).font(bold_font()).color(ink2))
                                .padding([2, 8])
                                .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 8.0.into()))
                                .on_press(Message::HistoryShiftMonth(-1)),
                            button(text("›").size(14.0).font(bold_font()).color(ink2))
                                .padding([2, 8])
                                .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 8.0.into()))
                                .on_press(Message::HistoryShiftMonth(1)),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center),
                        text(format!("本月 {active_days} 天有对话记录 · 点击日期筛选"))
                            .size(11.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                        wk_hdr,
                    ]
                    .spacing(7);

                    for week in cells.chunks(7) {
                        let mut wrow = row![].spacing(3);
                        for cell in week {
                            if cell.day > 0 {
                                let has_msg = cell.count > 0;
                                let is_sel =
                                    app.history_selected_date.as_deref() == Some(cell.date.as_str());
                                let (bg, fg, cnt_fg) = if is_sel {
                                    (brand, p.brand_ink, p.brand_ink)
                                } else if has_msg {
                                    (p.brand_soft, brand_deep, brand_deep)
                                } else {
                                    (p.bg_paper, ink3, Color::TRANSPARENT)
                                };
                                let next_date = if is_sel {
                                    None
                                } else {
                                    Some(cell.date.clone())
                                };
                                wrow = wrow.push(
                                    button(
                                        container(
                                            column![
                                                text(format!("{}", cell.day))
                                                    .size(11.5)
                                                    .font(if is_sel || has_msg {
                                                        bold_font()
                                                    } else {
                                                        ui_font()
                                                    })
                                                    .color(fg),
                                                text(if has_msg {
                                                    format!("{}条", cell.count)
                                                } else {
                                                    String::new()
                                                })
                                                .size(8.5)
                                                .shaping(text::Shaping::Advanced)
                                                .color(cnt_fg),
                                            ]
                                            .spacing(1)
                                            .align_x(Alignment::Center),
                                        )
                                        .width(Length::Fill)
                                        .height(Length::Fill)
                                        .align_x(Alignment::Center)
                                        .align_y(Alignment::Center),
                                    )
                                    .width(Length::Fill)
                                    .height(Length::Fixed(38.0))
                                    .padding(0)
                                    .style(flat_button(bg, p.bg_tint_hover, fg, 9.0.into()))
                                    .on_press(Message::HistorySelectDate(next_date)),
                                );
                            } else {
                                wrow = wrow.push(space().width(Length::Fill));
                            }
                        }
                        for _ in week.len()..7 {
                            wrow = wrow.push(space().width(Length::Fill));
                        }
                        cal_col = cal_col.push(wrow);
                    }

                    let cal_card = container(cal_col)
                        .width(Length::Fixed(296.0))
                        .padding(14)
                        .style(move |_| flat_surface(p.bg_tint_solid, 16.0.into()));

                    // Right side: filtered messages for selected date (or month overview)
                    let active_id = app.active_task_id.as_deref();
                    let filtered: Vec<_> = app
                        .history_messages
                        .iter()
                        .filter(|m| {
                            app.history_scope == HistoryScope::All
                                || active_id.is_none_or(|id| m.task_id == id)
                        })
                        .take(36)
                        .collect();

                    let mut day_list = column![].spacing(6);
                    let mut day_hdr = row![
                        text(if let Some(d) = &app.history_selected_date {
                            format!("{d} · {} 条消息", filtered.len())
                        } else {
                            format!("全部日期 · {} 条结果", filtered.len())
                        })
                        .size(12.0)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                        space::horizontal(),
                    ]
                    .align_y(Alignment::Center);

                    if app.history_selected_date.is_some() {
                        day_hdr = day_hdr.push(
                            button(
                                text("清除日期")
                                    .size(11.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(brand_deep),
                            )
                            .padding([3, 9])
                            .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 999.0.into()))
                            .on_press(Message::HistorySelectDate(None)),
                        );
                    }
                    day_list = day_list.push(day_hdr);

                    if filtered.is_empty() {
                        day_list = day_list.push(
                            container(
                                text("该日期暂无匹配的对话记录")
                                    .size(12.0)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                            )
                            .padding([28, 12]),
                        );
                    } else {
                        for m in filtered {
                            let is_user = m.role == "user";
                            let title_short: String = {
                                let clean = m
                                    .task_title
                                    .split_whitespace()
                                    .collect::<Vec<_>>()
                                    .join(" ");
                                if clean.chars().count() > 26 {
                                    format!("{}…", clean.chars().take(25).collect::<String>())
                                } else if clean.is_empty() {
                                    "会话记录".into()
                                } else {
                                    clean
                                }
                            };
                            let snip: String = {
                                let clean =
                                    m.text.split_whitespace().collect::<Vec<_>>().join(" ");
                                if clean.chars().count() > 76 {
                                    format!("{}…", clean.chars().take(75).collect::<String>())
                                } else {
                                    clean
                                }
                            };
                            day_list = day_list.push(
                                button(
                                    column![
                                        row![
                                            container(
                                                text(if is_user { "你" } else { "AI" })
                                                    .size(9.5)
                                                    .font(semibold_font())
                                                    .color(if is_user { brand_deep } else { ink2 }),
                                            )
                                            .padding([1, 6])
                                            .style(move |_| {
                                                flat_surface(
                                                    if is_user { p.brand_soft } else { p.bg_paper },
                                                    999.0.into(),
                                                )
                                            }),
                                            text(title_short)
                                                .size(11.5)
                                                .font(semibold_font())
                                                .wrapping(text::Wrapping::None)
                                                .shaping(text::Shaping::Advanced)
                                                .color(ink1),
                                        ]
                                        .spacing(6)
                                        .align_y(Alignment::Center),
                                        text(snip)
                                            .size(11.0)
                                            .shaping(text::Shaping::Advanced)
                                            .color(ink2),
                                    ]
                                    .spacing(3),
                                )
                                .width(Length::Fill)
                                .padding([8, 10])
                                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 10.0.into()))
                                .on_press(Message::JumpToHistoryTask(m.task_id.clone())),
                            );
                        }
                    }

                    row![
                        cal_card,
                        paper_scroll(day_list, p)
                            .width(Length::Fill)
                            .height(Length::Fixed(370.0)),
                    ]
                    .spacing(12)
                    .height(Length::Fixed(370.0))
                    .into()
                }
                // G06 · Visual Thumbnail Grid (`图片` Tab) -> clicks open shared global `ImageLightbox`
                HistoryTab::Images => {
                    let items: Vec<_> = app
                        .history_media
                        .iter()
                        .filter(|it| {
                            let lower = it.name.to_lowercase();
                            !it.thumb_url.is_empty()
                                || lower.ends_with(".png")
                                || lower.ends_with(".jpg")
                                || lower.ends_with(".jpeg")
                                || lower.ends_with(".webp")
                                || lower.ends_with(".gif")
                        })
                        .take(36)
                        .collect();

                    let gallery_items: Vec<LightboxItem> = items
                        .iter()
                        .filter_map(|it| {
                            let path = it
                                .local_thumb_path
                                .clone()
                                .or_else(|| it.path.as_ref().map(std::path::PathBuf::from))?;
                            Some(LightboxItem {
                                title: it.name.clone(),
                                subtitle: if it.bytes > 0 {
                                    format!("{} KB · {}", (it.bytes / 1024).max(1), it.source)
                                } else {
                                    it.source.clone()
                                },
                                path,
                                task_id: Some(it.task_id.clone()),
                            })
                        })
                        .collect();

                    let mut grid = column![].spacing(10);
                    if items.is_empty() {
                        grid = grid.push(
                            container(
                                column![
                                    ui_icon(UiIcon::Paperclip, 22.0, ink3),
                                    text("暂无匹配的历史图片记录")
                                        .size(12.5)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink3),
                                ]
                                .spacing(8)
                                .align_x(Alignment::Center),
                            )
                            .padding(36)
                            .width(Length::Fill)
                            .align_x(Alignment::Center),
                        );
                    } else {
                        for row_chunk in items.chunks(3) {
                            let mut r = row![].spacing(10);
                            for it in row_chunk {
                                let thumb_path = it
                                    .local_thumb_path
                                    .as_ref()
                                    .filter(|p| p.exists())
                                    .cloned()
                                    .or_else(|| {
                                        it.path
                                            .as_ref()
                                            .map(std::path::PathBuf::from)
                                            .filter(|p| p.exists())
                                    });
                                let preview: Element<'a, Message> = if let Some(tp) = &thumb_path {
                                    container(
                                        iced_image(iced_image::Handle::from_path(tp))
                                            .content_fit(ContentFit::Cover)
                                            .width(Length::Fill)
                                            .height(Length::Fixed(108.0)),
                                    )
                                    .width(Length::Fill)
                                    .height(Length::Fixed(108.0))
                                    .clip(true)
                                    .style(move |_| flat_surface(p.bg_paper, 10.0.into()))
                                    .into()
                                } else {
                                    container(ui_icon(UiIcon::Paperclip, 20.0, ink3))
                                        .width(Length::Fill)
                                        .height(Length::Fixed(108.0))
                                        .align_x(Alignment::Center)
                                        .align_y(Alignment::Center)
                                        .style(move |_| flat_surface(p.bg_paper, 10.0.into()))
                                        .into()
                                };
                                let short_name: String = if it.name.chars().count() > 20 {
                                    format!("{}…", it.name.chars().take(19).collect::<String>())
                                } else {
                                    it.name.clone()
                                };
                                let lb_idx = gallery_items
                                    .iter()
                                    .position(|g| g.title == it.name && g.task_id.as_deref() == Some(it.task_id.as_str()))
                                    .unwrap_or(0);
                                let click_msg = if !gallery_items.is_empty() && thumb_path.is_some() {
                                    Message::OpenLightbox {
                                        items: gallery_items.clone(),
                                        index: lb_idx,
                                    }
                                } else {
                                    Message::JumpToHistoryTask(it.task_id.clone())
                                };
                                r = r.push(
                                    button(
                                        column![
                                            preview,
                                            text(short_name)
                                                .size(11.5)
                                                .font(semibold_font())
                                                .wrapping(text::Wrapping::None)
                                                .shaping(text::Shaping::Advanced)
                                                .color(ink1),
                                        ]
                                        .spacing(6),
                                    )
                                    .width(Length::Fill)
                                    .padding(8)
                                    .style(flat_button(
                                        p.bg_tint_solid,
                                        p.bg_tint_hover,
                                        ink1,
                                        14.0.into(),
                                    ))
                                    .on_press(click_msg),
                                );
                            }
                            for _ in row_chunk.len()..3 {
                                r = r.push(space().width(Length::Fill));
                            }
                            grid = grid.push(r);
                        }
                    }
                    paper_scroll(grid, p).height(Length::Fixed(370.0)).into()
                }
                HistoryTab::Files => {
                    let mut list = column![].spacing(7);
                    let items: Vec<_> = app
                        .history_media
                        .iter()
                        .filter(|it| {
                            let lower = it.name.to_lowercase();
                            let is_img = !it.thumb_url.is_empty()
                                || lower.ends_with(".png")
                                || lower.ends_with(".jpg")
                                || lower.ends_with(".jpeg")
                                || lower.ends_with(".webp")
                                || lower.ends_with(".gif");
                            !is_img
                        })
                        .take(36)
                        .collect();
                    if items.is_empty() {
                        list = list.push(
                            container(
                                column![
                                    ui_icon(UiIcon::Paperclip, 22.0, ink3),
                                    text("暂无匹配的历史文件记录")
                                        .size(12.5)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink3),
                                ]
                                .spacing(8)
                                .align_x(Alignment::Center),
                            )
                            .padding(36)
                            .width(Length::Fill)
                            .align_x(Alignment::Center),
                        );
                    } else {
                        for it in items {
                            let meta_txt = if it.bytes > 0 {
                                format!("{} KB", (it.bytes / 1024).max(1))
                            } else {
                                it.source.clone()
                            };
                            list = list.push(
                                button(
                                    row![
                                        ui_icon(UiIcon::Paperclip, 14.0, brand_deep),
                                        text(it.name.clone())
                                            .size(12.5)
                                            .font(semibold_font())
                                            .shaping(text::Shaping::Advanced)
                                            .color(ink1)
                                            .width(Length::Fill),
                                        text(meta_txt)
                                            .size(11.0)
                                            .font(mono_font())
                                            .color(ink3),
                                    ]
                                    .spacing(8)
                                    .align_y(Alignment::Center),
                                )
                                .width(Length::Fill)
                                .padding(Padding::from([10, 12]))
                                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 12.0.into()))
                                .on_press(Message::JumpToHistoryTask(it.task_id.clone())),
                            );
                        }
                    }
                    paper_scroll(list, p).height(Length::Fixed(370.0)).into()
                }
            };

            container(
                column![
                    row![
                        text("查找聊天内容")
                            .size(16.0)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        space::horizontal(),
                        button(
                            container(ui_icon(UiIcon::Close, 15.0, ink2))
                                .width(Length::Fill)
                                .height(Length::Fill)
                                .align_x(Alignment::Center)
                                .align_y(Alignment::Center),
                        )
                        .width(Length::Fixed(28.0))
                        .height(Length::Fixed(28.0))
                        .padding(0)
                        .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink1, 8.0.into()))
                        .on_press(Message::CloseModal),
                    ]
                    .align_y(Alignment::Center),
                    search_bar,
                    tabs_row,
                    results_body,
                ]
                .spacing(12),
            )
            .width(Length::Fixed(680.0))
            .padding(Padding::from([20, 24]))
            .style(move |_| flat_surface(p.bg_paper, 22.0.into()))
            .into()
        }

        // -----------------------------------------------------------------
        // T22 · WorkspaceModal (Exact React `创建项目` + Cross-Platform Folder Picker)
        // -----------------------------------------------------------------
        ModalKind::Workspace => {
            let mut list = column![].spacing(6);
            for prj in &app.projects {
                let is_cur = app.active_workspace() == prj.path;
                list = list.push(
                    container(
                        row![
                            ui_icon(UiIcon::Folder, 14.5, if is_cur { brand } else { ink3 }),
                            button(
                                column![
                                    text(prj.title.clone())
                                        .size(12.5)
                                        .font(semibold_font())
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink1),
                                    text(prj.path.clone())
                                        .size(10.5)
                                        .font(mono_font())
                                        .color(ink3),
                                ]
                                .spacing(1),
                            )
                            .width(Length::Fill)
                            .padding([2, 0])
                            .style(ghost_button(ink1, brand))
                            .on_press(Message::SelectWorkspace(Some(prj.path.clone()))),
                            button(
                                text("移除")
                                    .size(11.0)
                                    .shaping(text::Shaping::Advanced)
                                    .color(coral),
                            )
                            .padding([4, 8])
                            .style(flat_button(Color::TRANSPARENT, p.coral_soft, coral, 7.0.into()))
                            .on_press(Message::RequestConfirm(ConfirmDialogState {
                                title: "移除工作区项目？".into(),
                                body: format!("仅从列表移除「{}」，不会删除本地磁盘文件。", prj.title),
                                confirm_label: "移除".into(),
                                action: ConfirmAction::RemoveProject(prj.path.clone()),
                            })),
                        ]
                        .spacing(9)
                        .align_y(Alignment::Center),
                    )
                    .padding(Padding::from([9, 12]))
                    .style(move |_| {
                        flat_surface(
                            if is_cur { p.brand_mist } else { p.bg_tint_solid },
                            12.0.into(),
                        )
                    }),
                );
            }

            let source_box = container(
                column![
                    row![
                        text("源文件夹")
                            .size(11.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                        space::horizontal(),
                        button(
                            row![
                                ui_icon(UiIcon::Folder, 13.0, brand_deep),
                                text("浏览文件夹")
                                    .size(11.5)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(brand_deep),
                            ]
                            .spacing(5)
                            .align_y(Alignment::Center),
                        )
                        .padding([5, 11])
                        .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, capsule_cut_radius()))
                        .on_press(Message::PickWorkspaceFolder),
                    ]
                    .align_y(Alignment::Center),
                    container(
                        text_input(
                            "点击「浏览文件夹」或直接输入绝对路径 (如 /path/to/repo 或 C:\\repo)",
                            &app.new_project_path,
                        )
                        .on_input(Message::NewProjectPathChanged)
                        .on_submit(Message::AddProjectSubmit)
                        .size(12.5)
                        .padding([6, 10])
                        .style(borderless_input(p)),
                    )
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
                ]
                .spacing(8),
            )
            .padding(Padding::from([12, 14]))
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 14.0.into()));

            let name_field = container(
                row![
                    ui_icon(UiIcon::Folder, 15.0, ink2),
                    text_input("项目名称（留空自动取文件夹名）", &app.new_project_title)
                        .on_input(Message::NewProjectTitleChanged)
                        .on_submit(Message::AddProjectSubmit)
                        .size(13.0)
                        .padding([5, 0])
                        .style(borderless_input(p)),
                ]
                .spacing(9)
                .align_y(Alignment::Center),
            )
            .padding([5, 12])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 12.0.into()));

            container(
                column![
                    row![
                        text("创建项目")
                            .size(16.0)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        space::horizontal(),
                        button(
                            container(ui_icon(UiIcon::Close, 15.0, ink2))
                                .width(Length::Fill)
                                .height(Length::Fill)
                                .align_x(Alignment::Center)
                                .align_y(Alignment::Center),
                        )
                        .width(Length::Fixed(28.0))
                        .height(Length::Fixed(28.0))
                        .padding(0)
                        .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink1, 8.0.into()))
                        .on_press(Message::CloseModal),
                    ]
                    .align_y(Alignment::Center),
                    name_field,
                    source_box,
                    row![
                        space::horizontal(),
                        button(
                            text("取消")
                                .size(12.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                        )
                        .padding([8, 16])
                        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
                        .on_press(Message::CloseModal),
                        leaf_primary_btn("创建项目", p, Message::AddProjectSubmit),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                    if !app.projects.is_empty() {
                        Element::from(
                            column![
                                text(format!("已注册工作区 ({})", app.projects.len()))
                                    .size(11.5)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                                paper_scroll(list, p).height(Length::Fixed(156.0)),
                            ]
                            .spacing(7),
                        )
                    } else {
                        space().into()
                    },
                ]
                .spacing(13),
            )
            .width(Length::Fixed(540.0))
            .padding(Padding::from([20, 24]))
            .style(move |_| flat_surface(p.bg_paper, 22.0.into()))
            .into()
        }
        // G05 (T22) · Standalone `ShellSetupDialog` (exact React `ShellSetupDialog.tsx` parity)
        ModalKind::ShellSetup => {
            let st = app.shell_status.as_ref();
            let avail = st.map(|s| s.available).unwrap_or(false);
            let shell_name = st
                .map(|s| s.version.as_str())
                .filter(|s| !s.is_empty())
                .or_else(|| st.map(|s| s.os.as_str()).filter(|s| !s.is_empty()))
                .unwrap_or("Shell");
            let shell_path = st.map(|s| s.executable.as_str()).unwrap_or("");
            let install_cmd = "winget install --id 9MZ1SNWT0N5D --source msstore";

            let mut scol = column![
                row![
                    leaf_dot(8.0, if avail { brand } else { rgba(p.ochre) }),
                    text(if avail {
                        format!("Shell 运行环境已就绪 · {shell_name}")
                    } else {
                        "代码任务需要配置 Shell 运行环境".into()
                    })
                    .size(16.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                    space::horizontal(),
                    button(
                        container(ui_icon(UiIcon::Close, 15.0, ink2))
                            .width(Length::Fill)
                            .height(Length::Fill)
                            .align_x(Alignment::Center)
                            .align_y(Alignment::Center),
                    )
                    .width(Length::Fixed(28.0))
                    .height(Length::Fixed(28.0))
                    .padding(0)
                    .style(flat_button(Color::TRANSPARENT, p.bg_tint_solid, ink1, 8.0.into()))
                    .on_press(Message::CloseModal),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
                text(if avail {
                    format!("当前检测到可执行路径：{shell_path}。你仍可在此重新检测或手动切换路径。")
                } else {
                    "安装或配置 Shell 后即可执行命令、启动服务和验证代码。未安装前仍可使用文件读取与编辑工具。".into()
                })
                .size(12.5)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
                container(
                    column![
                        text("Windows PowerShell 7 推荐安装命令（Linux / macOS 默认使用系统 Bash）")
                            .size(11.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                        text(install_cmd)
                            .size(12.0)
                            .font(mono_font())
                            .color(ink1),
                    ]
                    .spacing(4),
                )
                .width(Length::Fill)
                .padding([10, 14])
                .style(move |_| flat_surface(p.bg_tint_solid, 12.0.into())),
                row![
                    leaf_primary_btn(
                        if app.shell_setup.busy {
                            "正在执行…"
                        } else {
                            "一键安装 / 修复"
                        },
                        p,
                        Message::ShellSetupStartInstall,
                    ),
                    button(
                        text("重新检测")
                            .size(12.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                    )
                    .padding([8, 14])
                    .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
                    .on_press(Message::DetectShellNow),
                    button(
                        text(if app.shell_setup.manual_open {
                            "收起手动路径"
                        } else {
                            "手动指定路径"
                        })
                        .size(12.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                    )
                    .padding([8, 14])
                    .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, capsule_cut_radius()))
                    .on_press(Message::ShellSetupToggleManual),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(12);

            if app.shell_setup.manual_open {
                scol = scol.push(
                    container(
                        column![
                            text("指定 Bash 或 PowerShell 7（pwsh.exe）可执行路径")
                                .size(11.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                            row![
                                container(
                                    text_input(
                                        "例如 C:/Program Files/PowerShell/7/pwsh.exe 或 /bin/bash",
                                        &app.shell_setup.manual_path,
                                    )
                                    .on_input(Message::ShellSetupManualPathChanged)
                                    .on_submit(Message::ShellSetupDetectManual)
                                    .size(12.0)
                                    .font(mono_font())
                                    .padding([7, 10])
                                    .style(borderless_input(p)),
                                )
                                .width(Length::Fill)
                                .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
                                leaf_primary_btn("保存并检测", p, Message::ShellSetupDetectManual),
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center),
                            text("留空将恢复自动查找；支持 Microsoft Store 版本，无需重启应用。")
                                .size(11.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        ]
                        .spacing(8),
                    )
                    .width(Length::Fill)
                    .padding(12)
                    .style(move |_| flat_surface(p.bg_tint_solid, 14.0.into())),
                );
            }

            if !app.shell_setup.log_text.is_empty() {
                scol = scol.push(
                    container(
                        column![
                            row![
                                text("安装 / 检测输出")
                                    .size(11.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                                space::horizontal(),
                                if app.shell_setup.busy {
                                    Element::from(
                                        button(
                                            text("取消安装")
                                                .size(11.0)
                                                .shaping(text::Shaping::Advanced)
                                                .color(coral),
                                        )
                                        .padding([2, 8])
                                        .style(flat_button(p.coral_soft, p.bg_tint_hover, coral, 999.0.into()))
                                        .on_press(Message::ShellSetupCancelInstall),
                                    )
                                } else {
                                    Element::from(space().width(0))
                                },
                            ],
                            text(app.shell_setup.log_text.clone())
                                .size(11.5)
                                .font(mono_font())
                                .color(ink2),
                        ]
                        .spacing(6),
                    )
                    .width(Length::Fill)
                    .padding(12)
                    .style(move |_| flat_surface(p.bg_code, 12.0.into())),
                );
            }

            if !app.shell_setup.error.is_empty() {
                scol = scol.push(
                    container(
                        text(app.shell_setup.error.clone())
                            .size(12.0)
                            .shaping(text::Shaping::Advanced)
                            .color(coral),
                    )
                    .width(Length::Fill)
                    .padding([8, 12])
                    .style(move |_| flat_surface(p.coral_soft, 10.0.into())),
                );
            }

            scol = scol.push(
                row![
                    space::horizontal(),
                    button(
                        text("暂不安装，继续使用文件工具")
                            .size(12.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    )
                    .padding([6, 10])
                    .style(ghost_button(ink3, ink1))
                    .on_press(Message::CloseModal),
                ],
            );

            container(scol)
                .width(Length::Fixed(580.0))
                .padding(Padding::from([20, 24]))
                .style(move |_| flat_surface(p.bg_paper, 22.0.into()))
                .into()
        }
    };

    let scrim = container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(|_| flat_surface(Color::from_rgba8(14, 24, 21, 0.36), 0.0.into()));

    Some(scrim.into())
}

fn paper_swatch_card<'a>(
    label: &'static str,
    hex: &'static str,
    paper_c: Color,
    tint_c: Color,
    target: PaperTone,
    current: PaperTone,
    p: Palette,
) -> Element<'a, Message> {
    let active = target == current;
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);

    // Visual miniature paper preview chip (zero border, tonal contrast)
    let preview = container(
        column![
            container(space())
                .width(Length::Fill)
                .height(Length::Fixed(10.0))
                .style(move |_| flat_surface(tint_c, 4.0.into())),
            row![
                container(space())
                    .width(Length::Fixed(18.0))
                    .height(Length::Fixed(6.0))
                    .style(move |_| flat_surface(brand, 999.0.into())),
                container(space())
                    .width(Length::Fill)
                    .height(Length::Fixed(6.0))
                    .style(move |_| flat_surface(tint_c, 999.0.into())),
            ]
            .spacing(5),
        ]
        .spacing(6),
    )
    .width(Length::Fill)
    .height(Length::Fixed(42.0))
    .padding(8)
    .style(move |_| flat_surface(paper_c, 10.0.into()));

    let mut title_row = row![
        text(label)
            .size(12.5)
            .font(if active { bold_font() } else { semibold_font() })
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        space::horizontal(),
    ]
    .align_y(Alignment::Center);

    if active {
        title_row = title_row.push(ui_icon(UiIcon::Check, 13.5, brand));
    }

    button(
        column![
            preview,
            title_row,
            text(hex).size(10.5).font(mono_font()).color(ink3),
        ]
        .spacing(6)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(10)
    .style(flat_button(
        if active { p.brand_soft } else { p.bg_tint_solid },
        p.bg_tint_hover,
        ink1,
        14.0.into(),
    ))
    .on_press(Message::SetTone(target))
    .into()
}

fn stat_pill<'a>(label: &'static str, count: usize, p: Palette) -> Element<'a, Message> {
    container(
        column![
            text(count.to_string())
                .size(18.0)
                .font(bold_font())
                .color(rgba(p.ink_1)),
            text(label)
                .size(11.0)
                .shaping(text::Shaping::Advanced)
                .color(rgba(p.ink_3)),
        ]
        .spacing(2),
    )
    .width(Length::Fill)
    .padding(Padding::from([10, 14]))
    .style(move |_| flat_surface(p.bg_tint_solid, 14.0.into()))
    .into()
}

pub fn view_confirm_overlay<'a>(app: &'a AppRuntime, p: Palette) -> Option<Element<'a, Message>> {
    let dlg = app.confirm_dialog.as_ref()?;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let coral = rgba(p.coral);

    let card = container(
        column![
            row![
                text(dlg.title.clone())
                    .size(16.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                space::horizontal(),
                button(ui_icon(UiIcon::Close, 15.0, ink3))
                    .padding(4)
                    .style(ghost_button(ink3, ink1))
                    .on_press(Message::CancelConfirm),
            ]
            .align_y(Alignment::Center),
            text(dlg.body.clone())
                .size(13.0)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
            row![
                space::horizontal(),
                button(
                    text("取消")
                        .size(12.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .padding([8, 16])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
                .on_press(Message::CancelConfirm),
                button(
                    text(dlg.confirm_label.clone())
                        .size(12.5)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(Color::WHITE),
                )
                .padding([8, 18])
                .style(flat_button(coral, ink1, Color::WHITE, leaf_dual_radius()))
                .on_press(Message::ExecuteConfirm),
            ]
            .spacing(10),
        ]
        .spacing(14),
    )
    .width(Length::Fixed(420.0))
    .padding(Padding::from([20, 24]))
    .style(move |_| flat_surface(p.bg_paper, 22.0.into()));

    Some(
        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(|_| flat_surface(Color::from_rgba8(14, 24, 21, 0.36), 0.0.into()))
            .into(),
    )
}

pub fn view_toasts<'a>(app: &'a AppRuntime, p: Palette) -> Option<Element<'a, Message>> {
    if app.toasts.is_empty() {
        return None;
    }
    let mut col = column![].spacing(8).align_x(Alignment::End);
    for t in &app.toasts {
        let bg = if t.is_error { p.coral_soft } else { p.brand_soft };
        let fg = if t.is_error {
            rgba(p.coral)
        } else {
            rgba(p.brand_deep)
        };
        col = col.push(
            button(
                row![
                    leaf_dot(6.0, fg),
                    text(t.text.clone())
                        .size(12.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(fg),
                ]
                .spacing(7)
                .align_y(Alignment::Center),
            )
            .padding([9, 15])
            .style(flat_button(bg, p.bg_tint_hover, fg, leaf_dual_radius()))
            .on_press(Message::DismissToast(t.id)),
        );
    }

    Some(
        container(col)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding {
                bottom: 24.0,
                right: 24.0,
                ..Padding::ZERO
            })
            .align_x(Alignment::End)
            .align_y(Alignment::End)
            .into(),
    )
}

/// G06 · Full-screen shared `ImageLightbox` overlay (zoom / prev / next / jump-to-task / Esc close).
pub fn view_image_lightbox_overlay<'a>(
    app: &'a AppRuntime,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let lb = app.lightbox.as_ref()?;
    let item = lb.items.get(lb.index)?;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let total = lb.items.len();
    let zoom_pct = (lb.zoom * 100.0).round() as i32;
    let img_w = (760.0 * lb.zoom).clamp(320.0, (app.window_width - 140.0).max(360.0));
    let img_h = (520.0 * lb.zoom).clamp(240.0, (app.window_height - 170.0).max(280.0));

    let mut top_bar = row![
        column![
            text(item.title.clone())
                .size(13.5)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            text(if item.subtitle.is_empty() {
                format!("第 {} / {} 张", lb.index + 1, total)
            } else {
                format!("第 {} / {} 张 · {}", lb.index + 1, total, item.subtitle)
            })
            .size(11.0)
            .shaping(text::Shaping::Advanced)
            .color(ink3),
        ]
        .spacing(1),
        space::horizontal(),
        button(text("−").size(14.0).font(bold_font()).color(ink2))
            .padding([4, 10])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 999.0.into()))
            .on_press(Message::LightboxZoom((lb.zoom - 0.25).clamp(0.5, 2.5))),
        button(
            text(format!("{zoom_pct}%"))
                .size(11.5)
                .font(mono_font())
                .color(ink1),
        )
        .padding([4, 10])
        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 999.0.into()))
        .on_press(Message::LightboxZoom(1.0)),
        button(text("+").size(14.0).font(bold_font()).color(ink2))
            .padding([4, 10])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 999.0.into()))
            .on_press(Message::LightboxZoom((lb.zoom + 0.25).clamp(0.5, 2.5))),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if let Some(tid) = &item.task_id {
        top_bar = top_bar.push(
            button(
                text("跳转会话 ↗")
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([5, 11])
            .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 999.0.into()))
            .on_press(Message::JumpToHistoryTask(tid.clone())),
        );
    }

    top_bar = top_bar.push(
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
        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 999.0.into()))
        .on_press(Message::CloseLightbox),
    );

    let header = container(top_bar)
        .width(Length::Fixed(780.0))
        .padding(Padding::from([10, 16]))
        .style(move |_| flat_surface(p.bg_paper, 16.0.into()));

    let stage_img: Element<'a, Message> = if item.path.exists() {
        container(
            iced_image(iced_image::Handle::from_path(&item.path))
                .content_fit(ContentFit::Contain)
                .width(Length::Fixed(img_w))
                .height(Length::Fixed(img_h)),
        )
        .padding(12)
        .style(move |_| flat_surface(p.bg_paper, 18.0.into()))
        .into()
    } else {
        container(
            text("本地图片文件不可用")
                .size(13.0)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        )
        .width(Length::Fixed(420.0))
        .height(Length::Fixed(260.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_| flat_surface(p.bg_paper, 18.0.into()))
        .into()
    };

    let mut stage_row = row![].spacing(18).align_y(Alignment::Center);
    if total > 1 {
        stage_row = stage_row.push(
            button(
                container(text("‹").size(22.0).font(bold_font()).color(ink1))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .width(Length::Fixed(40.0))
            .height(Length::Fixed(40.0))
            .padding(0)
            .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 999.0.into()))
            .on_press(Message::LightboxStep(-1)),
        );
    }
    stage_row = stage_row.push(stage_img);
    if total > 1 {
        stage_row = stage_row.push(
            button(
                container(text("›").size(22.0).font(bold_font()).color(ink1))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .width(Length::Fixed(40.0))
            .height(Length::Fixed(40.0))
            .padding(0)
            .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 999.0.into()))
            .on_press(Message::LightboxStep(1)),
        );
    }

    let overlay = container(
        column![header, stage_row]
            .spacing(16)
            .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .style(|_| flat_surface(Color::from_rgba8(10, 18, 16, 0.80), 0.0.into()));

    Some(overlay.into())
}
