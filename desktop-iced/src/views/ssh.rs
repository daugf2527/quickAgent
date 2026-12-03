//! SSH Workbench — strictly aligned with Web (`frontend/src/builtin_plugins/ssh/`)
//! featuring 3-column layout (Servers + Activity | Multi-Tab Terminal | SFTP Explorer),
//! Follow-AI synchronization, Oh My Zsh `robbyrussell` colorful prompts, and ANSI 16/256/24-bit rendering.

use crate::ansi::{TerminalPalette, parse_ansi_lines};
use crate::icons::{
    DockIcon, UiIcon, dock_icon, material_file_icon, material_folder_icon, ui_icon,
};
use crate::kernel::{join_remote_posix, parent_remote_posix};
use crate::state::*;
use crate::theme::*;
use crate::views::typography::{self as typo, TextTone, TitleLevel};
use crate::views::{bold_font, leaf_primary_btn, mono_font, panel_resizer, semibold_font, ui_font};
use crate::widgets::leaf_dot;
use iced::widget::{
    button, column, container, rich_text, row, space, span, text, text_input,
};
use iced::{Alignment, Border, Color, Element, Length, Padding};

fn fmt_sftp_size(bytes: Option<u64>) -> String {
    match bytes {
        None => String::new(),
        Some(b) if b < 1024 => format!("{b} B"),
        Some(b) if b < 1024 * 1024 => format!("{:.1} KiB", b as f64 / 1024.0),
        Some(b) => format!("{:.1} MiB", b as f64 / (1024.0 * 1024.0)),
    }
}

fn view_ansi_block<'a>(
    raw: &str,
    tp: TerminalPalette,
    is_dark: bool,
    default_fg: Color,
) -> Element<'a, Message> {
    let lines = parse_ansi_lines(raw.trim_end());
    let mut col = column![].spacing(1.5).width(Length::Fill);
    const MAX_RENDER_LINES: usize = 160;
    let total = lines.len();
    for line in lines.into_iter().take(MAX_RENDER_LINES) {
        if line.is_empty() {
            col = col.push(text(" ").size(11.8).font(mono_font()));
            continue;
        }
        let spans: Vec<iced::widget::text::Span<'a, Message, iced::Font>> = line
            .into_iter()
            .map(|s| {
                let color = s
                    .fg
                    .map(|c| tp.resolve(c, is_dark, s.dim))
                    .unwrap_or(if s.dim { tp.muted } else { default_fg });
                let mut sp = span(s.text).color(color);
                if s.bold {
                    sp = sp.font(iced::Font {
                        weight: iced::font::Weight::Bold,
                        ..mono_font()
                    });
                } else if s.italic {
                    sp = sp.font(iced::Font {
                        style: iced::font::Style::Italic,
                        ..mono_font()
                    });
                }
                if s.underline {
                    sp = sp.underline(true);
                }
                if s.strike {
                    sp = sp.strikethrough(true);
                }
                sp
            })
            .collect();
        col = col.push(
            rich_text(spans)
                .size(11.8)
                .font(mono_font())
                .width(Length::Fill),
        );
    }
    if total > MAX_RENDER_LINES {
        col = col.push(
            text(format!("…（已截断，共 {total} 行）"))
                .size(11.0)
                .font(mono_font())
                .shaping(text::Shaping::Advanced)
                .color(tp.muted),
        );
    }
    col.into()
}

/// Oh My Zsh `robbyrussell`-inspired colorful prompt line:
/// `➜  root@host  /opt/rag-go  git:(main) ✗  ❯`
fn view_omz_prompt_spans<'a>(
    ok: bool,
    host_label: &str,
    cwd: &str,
    git_branch: Option<&str>,
    git_dirty: bool,
    omz_active: bool,
    tp: TerminalPalette,
    trailing_cmd: Option<&str>,
) -> Element<'a, Message> {
    let mut spans: Vec<iced::widget::text::Span<'a, Message, iced::Font>> = Vec::new();
    let bold_mono = iced::Font {
        weight: iced::font::Weight::Bold,
        ..mono_font()
    };
    if omz_active {
        spans.push(
            span("➜ ")
                .font(bold_mono)
                .color(if ok { tp.ansi16[2] } else { tp.ansi16[1] }),
        );
        spans.push(span(host_label.to_owned()).font(bold_mono).color(tp.ansi16[5]));
        spans.push(span(" ").font(mono_font()).color(tp.foreground));
        spans.push(span(cwd.to_owned()).font(bold_mono).color(tp.ansi16[6]));
        if let Some(br) = git_branch
            && !br.trim().is_empty()
        {
            spans.push(span(" git:(").font(bold_mono).color(tp.ansi16[4]));
            spans.push(span(br.to_owned()).font(bold_mono).color(tp.ansi16[1]));
            spans.push(span(")").font(bold_mono).color(tp.ansi16[4]));
            if git_dirty {
                spans.push(span(" ✗").font(bold_mono).color(tp.ansi16[3]));
            }
        }
        spans.push(span(" ❯").font(bold_mono).color(tp.ansi16[2]));
    } else {
        spans.push(
            span(format!("{host_label}:{cwd}$"))
                .font(bold_mono)
                .color(tp.ansi16[2]),
        );
    }
    if let Some(cmd) = trailing_cmd {
        spans.push(span(format!(" {cmd}")).font(mono_font()).color(tp.foreground));
    }
    rich_text(spans)
        .size(12.0)
        .font(mono_font())
        .width(Length::Fill)
        .into()
}

fn view_ssh_command_card<'a>(
    card: &SshCommandCard,
    omz_active: bool,
    tp: TerminalPalette,
    is_dark: bool,
    p: Palette,
) -> Element<'a, Message> {
    let (status_label, status_color, accent_bg) = if card.running {
        (
            "执行中…".to_owned(),
            tp.ansi16[4],
            if is_dark {
                Color::from_rgba8(30, 52, 72, 1.0)
            } else {
                Color::from_rgba8(226, 240, 252, 1.0)
            },
        )
    } else {
        match card.exit_code {
            Some(0) | None => (
                "退出 0".to_owned(),
                tp.ansi16[2],
                if is_dark {
                    Color::from_rgba8(24, 54, 45, 1.0)
                } else {
                    p.brand_soft
                },
            ),
            Some(c) => (
                format!("退出 {c}"),
                tp.ansi16[1],
                if is_dark {
                    Color::from_rgba8(64, 34, 34, 1.0)
                } else {
                    p.coral_soft
                },
            ),
        }
    };
    let ok = card.running || card.exit_code.unwrap_or(0) == 0;
    let copy_payload = {
        let mut s = format!("$ {}\n", card.command);
        if !card.output_ansi.trim().is_empty() {
            s.push_str(&crate::kernel::strip_ansi_escapes(&card.output_ansi));
        }
        if !card.stderr_ansi.trim().is_empty() {
            if !s.ends_with('\n') {
                s.push('\n');
            }
            s.push_str(&crate::kernel::strip_ansi_escapes(&card.stderr_ansi));
        }
        s
    };

    if card.is_ai {
        let header = container(
            row![
                container(
                    text("AI")
                        .size(10.0)
                        .font(bold_font())
                        .color(tp.ansi16[2]),
                )
                .padding([1, 6])
                .style(move |_| flat_surface(accent_bg, 999.0.into())),
                text(card.cwd.clone())
                    .size(11.0)
                    .font(mono_font())
                    .wrapping(text::Wrapping::None)
                    .color(tp.ansi16[6]),
                text(format!("· {}", card.tool_name))
                    .size(10.5)
                    .font(mono_font())
                    .wrapping(text::Wrapping::None)
                    .color(tp.muted),
                space::horizontal(),
                container(
                    text(status_label)
                        .size(10.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(status_color),
                )
                .padding([1, 7])
                .style(move |_| flat_surface(accent_bg, 999.0.into())),
                button(ui_icon(UiIcon::Copy, 11.5, tp.muted))
                    .padding([2, 4])
                    .style(ghost_button(tp.muted, tp.foreground))
                    .on_press(Message::CopyToClipboard(
                        copy_payload,
                        "已复制命令与输出".into(),
                    )),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([5, 10])
        .style(move |_| flat_surface(tp.card_header_bg, 0.0.into()));

        let mut inner = column![view_omz_prompt_spans(
            ok,
            &card.host_label,
            &card.cwd,
            card.git_branch.as_deref(),
            card.git_dirty,
            omz_active,
            tp,
            Some(&card.command),
        )]
        .spacing(5)
        .width(Length::Fill);
        if !card.output_ansi.trim().is_empty() {
            inner = inner.push(view_ansi_block(&card.output_ansi, tp, is_dark, tp.foreground));
        }
        if !card.stderr_ansi.trim().is_empty() {
            inner = inner.push(view_ansi_block(&card.stderr_ansi, tp, is_dark, tp.ansi16[1]));
        }
        let body = column![
            header,
            container(inner).padding([8, 11]).width(Length::Fill),
        ]
        .spacing(0)
        .width(Length::Fill);

        let border_col = tp.card_border;
        let bg = tp.card_bg;
        return container(body)
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(iced::Background::Color(bg)),
                border: Border {
                    color: border_col,
                    width: 1.0,
                    radius: 10.0.into(),
                },
                ..Default::default()
            })
            .into();
    }

    // Human interactive entry: authentic Oh My Zsh inline transcript style
    let mut body = column![view_omz_prompt_spans(
        ok,
        &card.host_label,
        &card.cwd,
        card.git_branch.as_deref(),
        card.git_dirty,
        omz_active,
        tp,
        Some(&card.command),
    )]
    .spacing(4)
    .width(Length::Fill);
    if card.running {
        body = body.push(
            text("⏳ 正在执行远端命令…")
                .size(11.5)
                .font(mono_font())
                .shaping(text::Shaping::Advanced)
                .color(tp.ansi16[4]),
        );
    }
    if !card.output_ansi.trim().is_empty() {
        body = body.push(view_ansi_block(&card.output_ansi, tp, is_dark, tp.foreground));
    }
    if !card.stderr_ansi.trim().is_empty() {
        body = body.push(view_ansi_block(&card.stderr_ansi, tp, is_dark, tp.ansi16[1]));
    }
    if let Some(code) = card.exit_code
        && code != 0
    {
        body = body.push(
            text(format!("[退出码 {code}]"))
                .size(11.0)
                .font(mono_font())
                .shaping(text::Shaping::Advanced)
                .color(tp.ansi16[1]),
        );
    }
    body.into()
}

pub fn view_ssh<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let is_dark = app.tone.is_dark();
    let tp = TerminalPalette::for_theme(is_dark);

    let active_srv = app
        .ssh
        .servers
        .iter()
        .find(|s| app.ssh.selected_id.as_deref() == Some(s.id.as_str()));

    // 1. Topbar (strictly aligned with Web `builtin_plugins/ssh/page.tsx:199-204`)
    let follow_bg = if app.ssh.follow_ai {
        p.brand_soft
    } else {
        p.bg_tint_solid
    };
    let follow_fg = if app.ssh.follow_ai { brand_deep } else { ink3 };
    let follow_btn = button(
        row![
            leaf_dot(6.0, if app.ssh.follow_ai { brand } else { ink4 }),
            text(if app.ssh.follow_ai {
                "✓ 跟随 AI 操作"
            } else {
                "跟随 AI 操作"
            })
            .size(11.5)
            .font(if app.ssh.follow_ai {
                semibold_font()
            } else {
                ui_font()
            })
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(follow_fg),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([4, 10])
    .style(flat_button(
        follow_bg,
        p.bg_tint_hover,
        follow_fg,
        capsule_cut_radius(),
    ))
    .on_press(Message::SshToggleFollowAi);

    let sftp_toggle_btn = button(
        text(if app.ssh.sftp_panel_open {
            "SFTP ✓"
        } else {
            "SFTP"
        })
        .size(11.0)
        .font(semibold_font())
        .wrapping(text::Wrapping::None)
        .shaping(text::Shaping::Advanced)
        .color(if app.ssh.sftp_panel_open {
            brand_deep
        } else {
            ink2
        }),
    )
    .padding([3, 9])
    .style(flat_button(
        if app.ssh.sftp_panel_open {
            p.brand_soft
        } else {
            p.bg_tint_solid
        },
        p.bg_tint_hover,
        ink1,
        999.0.into(),
    ))
    .on_press(Message::SshToggleSftpPanel);

    let mut top_row = row![
        dock_icon(DockIcon::Ssh, 16.0, brand),
        text("远程终端")
            .size(14.5)
            .font(bold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        sftp_toggle_btn,
        follow_btn,
        space::horizontal(),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if let Some(srv) = active_srv {
        top_row = top_row.push(
            container(
                text(format!("{}@{}:{}", srv.username, srv.host, srv.port))
                    .size(11.5)
                    .font(mono_font())
                    .wrapping(text::Wrapping::None)
                    .color(ink2),
            )
            .padding([3, 9])
            .style(move |_| flat_surface(p.bg_tint_solid, 7.0.into())),
        );
        if srv.require_approval {
            top_row = top_row.push(typo::status_pill("需确认", TextTone::Danger, p));
        }
    }
    top_row = top_row.push(leaf_primary_btn("刷新", p, Message::LoadSsh));

    let topbar = container(top_row)
        .height(Length::Fixed(48.0))
        .width(Length::Fill)
        .padding(Padding::from([0, 14]))
        .align_y(Alignment::Center)
        .style(move |_| flat_surface(p.bg_paper, 0.0.into()));

    // 2. Column 1: Left Sidebar — Servers + Actions + Recent Activity (`page.tsx:207-225`)
    let mut slist = column![].spacing(5).width(Length::Fill);
    if app.ssh.servers.is_empty() {
        slist = slist.push(
            container(
                column![
                    typo::title("没有服务器档案", TitleLevel::H5, p),
                    typo::caption("点击右上角「+ 添加」新建服务器连接。", p),
                ]
                .spacing(4),
            )
            .padding(12)
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
        );
    }
    for srv in &app.ssh.servers {
        let sel = app.ssh.selected_id.as_deref() == Some(srv.id.as_str());
        let tier_tone = if srv.env_tier == "prod" {
            TextTone::Danger
        } else if sel {
            TextTone::Success
        } else {
            TextTone::Secondary
        };
        slist = slist.push(
            button(
                row![
                    column![
                        text(srv.name.clone())
                            .size(12.5)
                            .font(if sel { bold_font() } else { semibold_font() })
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(if sel { brand_deep } else { ink1 }),
                        text(srv.host.clone())
                            .size(11.0)
                            .font(mono_font())
                            .wrapping(text::Wrapping::None)
                            .color(ink3),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    if !srv.env_tier.is_empty() {
                        typo::status_pill(srv.env_tier.clone(), tier_tone, p)
                    } else {
                        space().into()
                    },
                ]
                .spacing(6)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .width(Length::Fill)
            .padding([8, 10])
            .style(flat_button(
                if sel { p.brand_soft } else { Color::TRANSPARENT },
                p.bg_tint_hover,
                ink1,
                9.0.into(),
            ))
            .on_press(Message::SelectSshServer(srv.id.clone())),
        );
    }

    let mut left_body = column![
        row![
            text("服务器")
                .size(12.5)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            space::horizontal(),
            button(
                text("＋ 添加")
                    .size(11.0)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([3, 8])
            .style(flat_button(
                p.brand_soft,
                p.bg_tint_hover,
                brand_deep,
                7.0.into()
            ))
            .on_press(Message::SshOpenServerModal(None)),
        ]
        .align_y(Alignment::Center),
        slist,
    ]
    .spacing(8)
    .width(Length::Fill);

    if let Some(srv) = active_srv {
        let srv_id = srv.id.clone();
        let srv_name = srv.name.clone();
        let srv_host = srv.host.clone();
        left_body = left_body.push(
            row![
                button(
                    text("测试连接")
                        .size(11.0)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                )
                .padding([4, 8])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 7.0.into()))
                .on_press(Message::SshTestServer(srv_id.clone())),
                button(
                    text("设置")
                        .size(11.0)
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .padding([4, 8])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 7.0.into()))
                .on_press(Message::SshOpenServerModal(Some(srv_id.clone()))),
                space::horizontal(),
                button(ui_icon(UiIcon::Close, 12.0, coral))
                    .padding([4, 6])
                    .style(flat_button(Color::TRANSPARENT, p.coral_soft, coral, 7.0.into()))
                    .on_press(Message::RequestConfirm(ConfirmDialogState {
                        title: "删除服务器档案？".into(),
                        body: format!("确认删除档案「{srv_name}」({srv_host}) 及其已保存凭据？"),
                        confirm_label: "删除".into(),
                        action: ConfirmAction::DeleteSshServer(srv_id),
                    })),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        );

        left_body = left_body.push(
            text("最近活动")
                .size(11.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
        if app.ssh.history.is_empty() {
            left_body = left_body.push(
                text("暂无使用记录")
                    .size(11.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            );
        } else {
            let mut hcol = column![].spacing(4).width(Length::Fill);
            for item in app.ssh.history.iter().take(8) {
                let act_zh = match item.action.as_str() {
                    "terminal" => "终端会话",
                    "exec" => "执行命令",
                    "upload" => "上传文件",
                    "download" => "下载文件",
                    "read_file" => "预览文件",
                    "write_file" => "修改目录",
                    _ => item.summary.as_str(),
                };
                let mut hrow = row![
                    text(act_zh)
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    space::horizontal(),
                ]
                .spacing(4)
                .align_y(Alignment::Center);
                if let Some(tid) = item.task_id.clone() {
                    hrow = hrow.push(
                        button(
                            text("会话↗")
                                .size(10.0)
                                .shaping(text::Shaping::Advanced)
                                .color(brand_deep),
                        )
                        .padding([1, 5])
                        .style(flat_button(
                            p.brand_soft,
                            p.bg_tint_hover,
                            brand_deep,
                            5.0.into(),
                        ))
                        .on_press(Message::SelectTask(tid)),
                    );
                }
                hcol = hcol.push(
                    container(
                        column![
                            hrow,
                            text(
                                item.remote_path
                                    .as_deref()
                                    .unwrap_or(item.created_at.as_str())
                            )
                            .size(10.0)
                            .font(mono_font())
                            .wrapping(text::Wrapping::None)
                            .color(ink3),
                        ]
                        .spacing(1),
                    )
                    .padding([4, 6])
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 6.0.into())),
                );
            }
            left_body = left_body.push(hcol);
        }
    }

    let left_w = app.splits.ssh_left_width.clamp(184.0, 260.0);
    let left_rail = container(paper_scroll(left_body, p).height(Length::Fill))
        .width(Length::Fixed(left_w))
        .height(Length::Fill)
        .padding(10)
        .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()));

    // 3. Column 2: Center Terminal Column — Multi-Tab Bar + Oh My Zsh ANSI Pane
    let active_tab_key = app.ssh.active_term_tab.as_deref();
    let mut tabs_row = row![].spacing(4).align_y(Alignment::Center);

    for (tab_key, task_id, srv_id) in &app.ssh.ai_tab_order {
        let is_active = active_tab_key == Some(tab_key.as_str());
        let srv_name = app
            .ssh
            .servers
            .iter()
            .find(|s| s.id == *srv_id)
            .map(|s| s.name.as_str())
            .unwrap_or("SSH");
        let same_srv_count = app
            .ssh
            .ai_tab_order
            .iter()
            .filter(|(_, _, sid)| sid == srv_id)
            .count();
        let label = if same_srv_count > 1 {
            let short_id = &task_id[task_id.len().saturating_sub(6)..];
            format!("{srv_name} · AI · {short_id}")
        } else {
            format!("{srv_name} · AI 实时")
        };
        tabs_row = tabs_row.push(
            container(
                row![
                    button(
                        row![
                            leaf_dot(5.5, if is_active { brand } else { ink4 }),
                            text(label)
                                .size(11.5)
                                .font(if is_active { semibold_font() } else { ui_font() })
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(if is_active { brand_deep } else { ink2 }),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center),
                    )
                    .padding([4, 7])
                    .style(ghost_button(ink2, ink1))
                    .on_press(Message::SshSelectTermTab(tab_key.clone())),
                    button(ui_icon(UiIcon::Close, 10.0, ink3))
                        .padding([2, 4])
                        .style(ghost_button(ink3, coral))
                        .on_press(Message::SshCloseTermTab(tab_key.clone())),
                ]
                .spacing(1)
                .align_y(Alignment::Center),
            )
            .style(move |_| {
                flat_surface(
                    if is_active {
                        p.brand_soft
                    } else {
                        p.bg_tint_solid
                    },
                    8.0.into(),
                )
            }),
        );
    }

    for ht in &app.ssh.human_tabs {
        let is_active = active_tab_key == Some(ht.tab_key.as_str());
        let srv_name = app
            .ssh
            .servers
            .iter()
            .find(|s| s.id == ht.server_id)
            .map(|s| s.name.as_str())
            .unwrap_or("SSH");
        tabs_row = tabs_row.push(
            container(
                row![
                    button(
                        row![
                            text(">_")
                                .size(10.5)
                                .font(mono_font())
                                .color(if is_active { brand_deep } else { ink3 }),
                            text(format!("{srv_name} · {}", ht.id))
                                .size(11.5)
                                .font(if is_active { semibold_font() } else { ui_font() })
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(if is_active { ink1 } else { ink2 }),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center),
                    )
                    .padding([4, 7])
                    .style(ghost_button(ink2, ink1))
                    .on_press(Message::SshSelectTermTab(ht.tab_key.clone())),
                    button(ui_icon(UiIcon::Close, 10.0, ink3))
                        .padding([2, 4])
                        .style(ghost_button(ink3, coral))
                        .on_press(Message::SshCloseTermTab(ht.tab_key.clone())),
                ]
                .spacing(1)
                .align_y(Alignment::Center),
            )
            .style(move |_| {
                flat_surface(
                    if is_active {
                        p.bg_paper
                    } else {
                        p.bg_tint_solid
                    },
                    8.0.into(),
                )
            }),
        );
    }

    let new_term_btn: Element<'a, Message> = if let Some(srv) = active_srv {
        button(
            text("＋ 新建终端")
                .size(11.0)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(brand_deep),
        )
        .padding([4, 9])
        .style(flat_button(
            p.brand_soft,
            p.bg_tint_hover,
            brand_deep,
            7.0.into(),
        ))
        .on_press(Message::SshNewHumanTab(srv.id.clone()))
        .into()
    } else {
        space().into()
    };

    let tabbar = container(
        row![paper_scroll_x(tabs_row, p).width(Length::Fill), new_term_btn]
            .spacing(8)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([6, 10])
    .style(move |_| flat_surface(p.bg_paper, 0.0.into()));

    let omz_btn = button(
        text(if app.ssh.omz_active {
            "✦ 彩色提示符已启用"
        } else {
            "✦ 彩色提示符"
        })
        .size(10.8)
        .font(semibold_font())
        .wrapping(text::Wrapping::None)
        .shaping(text::Shaping::Advanced)
        .color(if app.ssh.omz_active { brand_deep } else { ink2 }),
    )
    .padding([3, 8])
    .style(flat_button(
        if app.ssh.omz_active {
            p.brand_soft
        } else {
            p.bg_tint_solid
        },
        p.bg_tint_hover,
        ink1,
        7.0.into(),
    ))
    .on_press(Message::SshToggleOmz);

    let web_pty_btn = button(
        text("Web PTY ↗")
            .size(10.8)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(brand_deep),
    )
    .padding([3, 8])
    .style(flat_button(
        p.brand_soft,
        p.bg_tint_hover,
        brand_deep,
        7.0.into(),
    ))
    .on_press(Message::SshOpenWebTerminal);

    let active_ai_tab = app.ssh.active_ai_tab_info();
    let active_human = app.ssh.active_human_tab();

    let (term_tools_bar, term_canvas, bottom_input_opt): (
        Element<'a, Message>,
        Element<'a, Message>,
        Option<Element<'a, Message>>,
    ) = if let Some((ai_key, _tid, sid)) = active_ai_tab {
        let cards = app
            .ssh
            .ai_cards_by_tab
            .get(ai_key)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let live_raw = app.ssh.ai_live_raw_by_tab.get(ai_key);
        let total_cmds = cards.len();
        let failed_cmds = cards
            .iter()
            .filter(|c| !c.running && c.exit_code.is_some_and(|rc| rc != 0))
            .count();
        let summary = if total_cmds == 0 {
            "暂无命令".to_owned()
        } else if failed_cmds == 0 {
            format!("{total_cmds} 条命令")
        } else {
            format!("{total_cmds} 条命令 · {failed_cmds} 失败")
        };

        let tools = container(
            row![
                text("AI 实时终端 · 只读")
                    .size(11.8)
                    .font(bold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                container(
                    text(summary)
                        .size(10.5)
                        .shaping(text::Shaping::Advanced)
                        .color(if failed_cmds > 0 { coral } else { ink3 }),
                )
                .padding([2, 7])
                .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into())),
                container(
                    row![
                        leaf_dot(5.5, brand),
                        text("已连接")
                            .size(10.5)
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding([2, 7])
                .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
                space::horizontal(),
                omz_btn,
                button(
                    text("＋ 打开人工终端")
                        .size(10.8)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                )
                .padding([3, 8])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 7.0.into()))
                .on_press(Message::SshNewHumanTab(sid.clone())),
                web_pty_btn,
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([6, 12])
        .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()));

        let mut list = column![].spacing(10).width(Length::Fill);
        if cards.is_empty() && live_raw.is_none() {
            list = list.push(
                container(
                    column![
                        text("AI 在这台服务器上执行的命令会按顺序显示在这里。")
                            .size(12.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(tp.foreground),
                        text("每条命令一张卡片：标题栏显示 AI 发起的工作目录与退出状态，支持 Oh My Zsh 彩色提示符与 ANSI 颜色高亮。")
                            .size(11.5)
                            .shaping(text::Shaping::Advanced)
                            .color(tp.muted),
                    ]
                    .spacing(6),
                )
                .padding(20)
                .width(Length::Fill),
            );
        } else {
            for card in cards {
                list = list.push(view_ssh_command_card(
                    card,
                    app.ssh.omz_active,
                    tp,
                    is_dark,
                    p,
                ));
            }
            if let Some(raw) = live_raw
                && !raw.trim().is_empty()
                && (cards.is_empty() || cards.last().is_some_and(|c| c.running))
            {
                list = list.push(
                    container(
                        column![
                            text("● 实时流输出")
                                .size(10.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(tp.ansi16[2]),
                            view_ansi_block(raw, tp, is_dark, tp.foreground),
                        ]
                        .spacing(5),
                    )
                    .padding(10)
                    .width(Length::Fill)
                    .style(move |_| flat_surface(tp.card_bg, 9.0.into())),
                );
            }
        }
        (
            tools.into(),
            container(
                paper_scroll(list, p)
                    .anchor_bottom()
                    .width(Length::Fill)
                    .height(Length::Fill),
            )
            .padding(12)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| flat_surface(tp.background, 0.0.into()))
            .into(),
            None,
        )
    } else {
        // Human Interactive Oh My Zsh Terminal
        let host_lbl = active_srv
            .map(|s| format!("{}@{}", s.username, s.host))
            .unwrap_or_else(|| "ssh".into());
        let (cwd_now, last_rc, git_br, git_dirty, human_entries) = match active_human {
            Some(ht) => (
                ht.cwd.as_str(),
                ht.last_exit_code,
                ht.git_branch.as_deref(),
                ht.git_dirty,
                ht.entries.as_slice(),
            ),
            None => ("~", 0, None, false, &[][..]),
        };

        let tools = container(
            row![
                container(
                    text("交互终端")
                        .size(11.0)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .padding([2, 7])
                .style(move |_| flat_surface(p.brand_soft, 6.0.into())),
                text(host_lbl.clone())
                    .size(11.5)
                    .font(mono_font())
                    .wrapping(text::Wrapping::None)
                    .color(ink2),
                container(
                    row![
                        leaf_dot(5.5, if active_srv.is_some() { brand } else { ink4 }),
                        text(if app.ssh.term_running {
                            "执行中…"
                        } else if active_srv.is_some() {
                            "已连接"
                        } else {
                            "未选择"
                        })
                        .size(10.5)
                        .shaping(text::Shaping::Advanced)
                        .color(if active_srv.is_some() {
                            brand_deep
                        } else {
                            ink3
                        }),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding([2, 7])
                .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into())),
                space::horizontal(),
                omz_btn,
                button(
                    text("↑ 历史")
                        .size(10.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .padding([3, 7])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 6.0.into()))
                .on_press(Message::SshTermHistoryStep(-1)),
                button(
                    text("清屏")
                        .size(10.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .padding([3, 7])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 6.0.into()))
                .on_press(Message::SshTermClear),
                web_pty_btn,
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([6, 12])
        .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()));

        let mut out_col = column![].spacing(8).width(Length::Fill);
        if !human_entries.is_empty() {
            for entry in human_entries {
                out_col = out_col.push(view_ssh_command_card(
                    entry,
                    app.ssh.omz_active,
                    tp,
                    is_dark,
                    p,
                ));
            }
        } else if !app.ssh.term_lines.is_empty() {
            for line in &app.ssh.term_lines {
                match line.kind {
                    SshTermLineKind::Prompt => {
                        if let Some((lhs, rhs)) = line.text.split_once("$ ") {
                            let (h, d) = lhs.split_once(':').unwrap_or((lhs, "~"));
                            out_col = out_col.push(view_omz_prompt_spans(
                                true,
                                h.trim_start_matches("[AI] "),
                                d,
                                None,
                                false,
                                app.ssh.omz_active,
                                tp,
                                Some(rhs),
                            ));
                        } else {
                            out_col = out_col.push(
                                text(line.text.clone())
                                    .size(12.0)
                                    .font(bold_font())
                                    .color(tp.ansi16[2]),
                            );
                        }
                    }
                    SshTermLineKind::Output => {
                        out_col =
                            out_col.push(view_ansi_block(&line.text, tp, is_dark, tp.foreground));
                    }
                    SshTermLineKind::Error => {
                        out_col =
                            out_col.push(view_ansi_block(&line.text, tp, is_dark, tp.ansi16[1]));
                    }
                    SshTermLineKind::Info => {
                        out_col = out_col.push(
                            text(line.text.clone())
                                .size(11.5)
                                .font(mono_font())
                                .shaping(text::Shaping::Advanced)
                                .color(tp.muted),
                        );
                    }
                }
            }
        } else {
            out_col = out_col.push(
                column![
                    view_omz_prompt_spans(
                        true,
                        &host_lbl,
                        cwd_now,
                        git_br,
                        git_dirty,
                        app.ssh.omz_active,
                        tp,
                        Some("ls -la  # 已启用 Oh My Zsh 彩色提示符与彩色 ls/grep"),
                    ),
                    text("输入远程命令并回车执行（支持 cd 持久切换目录、Git 分支状态、ANSI 彩色高亮与历史命令）；\n右侧 AI 操作远端主机时，将按「跟随 AI 操作」自动切主机、同步 SFTP 并在 AI 实时终端标签展示卡片流。")
                        .size(11.5)
                        .font(mono_font())
                        .shaping(text::Shaping::Advanced)
                        .color(tp.muted),
                ]
                .spacing(6),
            );
        }

        let prompt_widget = view_omz_prompt_spans(
            last_rc == 0,
            &host_lbl,
            cwd_now,
            git_br,
            git_dirty,
            app.ssh.omz_active,
            tp,
            None,
        );
        let cmd_bar = container(
            column![
                prompt_widget,
                row![
                    text_input("输入远程命令并回车执行…", &app.ssh.term_input)
                        .on_input(Message::SshTermInputChanged)
                        .on_submit(Message::SshTermRun)
                        .font(mono_font())
                        .size(12.2)
                        .padding([5, 6])
                        .style(borderless_input(p)),
                    leaf_primary_btn(
                        if app.ssh.term_running {
                            "执行中…"
                        } else {
                            "执行"
                        },
                        p,
                        Message::SshTermRun,
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(3),
        )
        .padding([7, 12])
        .width(Length::Fill)
        .style(move |_| flat_surface(tp.card_header_bg, 0.0.into()));

        (
            tools.into(),
            container(
                paper_scroll(out_col, p)
                    .anchor_bottom()
                    .width(Length::Fill)
                    .height(Length::Fill),
            )
            .padding(14)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| flat_surface(tp.background, 0.0.into()))
            .into(),
            Some(cmd_bar.into()),
        )
    };

    let mut term_col = column![tabbar, term_tools_bar, term_canvas]
        .spacing(0)
        .width(Length::Fill)
        .height(Length::Fill);
    if let Some(bar) = bottom_input_opt {
        term_col = term_col.push(bar);
    }

    // 4. Column 3: Right SFTP Explorer (`SftpExplorer.tsx` strict parity)
    let mut main_cols = row![
        left_rail,
        panel_resizer(app, ResizeSide::SshLeft, p),
        term_col,
    ]
    .spacing(0)
    .width(Length::Fill)
    .height(Length::Fill);

    if app.ssh.sftp_panel_open {
        let dir_now = if app.ssh.sftp_dir.trim().is_empty() {
            "/"
        } else {
            app.ssh.sftp_dir.as_str()
        };
        let srv_id = app.ssh.selected_id.clone().unwrap_or_default();

        let mut crumb_row = row![].spacing(3).align_y(Alignment::Center);
        if dir_now.starts_with('/') {
            crumb_row = crumb_row.push(
                button(text("/").size(11.0).font(mono_font()).color(brand_deep))
                    .padding([2, 5])
                    .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 5.0.into()))
                    .on_press(Message::SshSftpList("/".into())),
            );
        }
        let parts: Vec<&str> = dir_now.split('/').filter(|s| !s.is_empty()).collect();
        for (idx, part) in parts.iter().enumerate() {
            let target_dir = if dir_now.starts_with('/') {
                format!("/{}", parts[..=idx].join("/"))
            } else {
                parts[..=idx].join("/")
            };
            let is_last = idx + 1 == parts.len();
            crumb_row = crumb_row.push(
                button(
                    text((*part).to_owned())
                        .size(11.0)
                        .font(mono_font())
                        .wrapping(text::Wrapping::None)
                        .color(if is_last { brand_deep } else { ink2 }),
                )
                .padding([2, 6])
                .style(flat_button(
                    if is_last {
                        p.brand_soft
                    } else {
                        p.bg_tint_solid
                    },
                    p.bg_tint_hover,
                    ink1,
                    5.0.into(),
                ))
                .on_press(Message::SshSftpList(target_dir)),
            );
        }

        let sftp_header = row![
            text("SFTP 文件")
                .size(12.5)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            space::horizontal(),
            button(text("↻").size(12.0).color(ink2))
                .padding([2, 6])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 6.0.into()))
                .on_press(Message::SshSftpList(dir_now.to_owned())),
            button(
                text("上级")
                    .size(10.5)
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([2, 6])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press(Message::SshSftpList(parent_remote_posix(dir_now))),
            button(
                text("上传")
                    .size(10.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([2, 7])
            .style(flat_button(
                p.brand_soft,
                p.bg_tint_hover,
                brand_deep,
                6.0.into()
            ))
            .on_press(Message::SshSftpUploadPick),
        ]
        .spacing(4)
        .align_y(Alignment::Center);

        let mkdir_row = row![
            container(
                text_input("新建目录名…", &app.ssh.sftp_mkdir_draft)
                    .on_input(Message::SshSftpMkdirDraftChanged)
                    .on_submit(Message::SshSftpMkdirSubmit)
                    .size(11.0)
                    .padding([4, 7])
                    .style(borderless_input(p)),
            )
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_paper, 6.0.into())),
            button(
                text("+ 目录")
                    .size(10.5)
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            )
            .padding([4, 7])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press(Message::SshSftpMkdirSubmit),
        ]
        .spacing(4)
        .align_y(Alignment::Center);

        let mut entries_list = column![].spacing(2).width(Length::Fill);
        if app.ssh.sftp_entries.is_empty() {
            entries_list = entries_list.push(
                container(
                    column![
                        text("点击刷新打开远程目录，或让 AI 浏览目录自动同步")
                            .size(11.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                        button(
                            text("打开远程目录")
                                .size(11.0)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(brand_deep),
                        )
                        .padding([4, 10])
                        .style(flat_button(
                            p.brand_soft,
                            p.bg_tint_hover,
                            brand_deep,
                            7.0.into()
                        ))
                        .on_press(Message::SshSftpList(dir_now.to_owned())),
                    ]
                    .spacing(6),
                )
                .padding(10)
                .width(Length::Fill),
            );
        } else {
            for e in &app.ssh.sftp_entries {
                let next_path = join_remote_posix(dir_now, &e.name);
                let is_dir = e.kind == "dir" || e.kind == "directory";
                let mut erow = row![
                    button(
                        row![
                            if is_dir {
                                material_folder_icon(false, 14.5)
                            } else {
                                material_file_icon(&e.name, 14.5)
                            },
                            text(e.name.clone())
                                .size(11.5)
                                .font(mono_font())
                                .wrapping(text::Wrapping::None)
                                .color(if is_dir { ink1 } else { ink2 })
                                .width(Length::Fill),
                            text(if is_dir {
                                String::new()
                            } else {
                                fmt_sftp_size(e.size)
                            })
                            .size(10.0)
                            .font(mono_font())
                            .wrapping(text::Wrapping::None)
                            .color(ink3),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([4, 5])
                    .style(flat_button(
                        Color::TRANSPARENT,
                        p.bg_tint_hover,
                        ink1,
                        6.0.into()
                    ))
                    .on_press(if is_dir {
                        Message::SshSftpList(next_path.clone())
                    } else {
                        Message::SshSftpPreview(next_path.clone())
                    }),
                ]
                .spacing(2)
                .align_y(Alignment::Center);

                if !is_dir {
                    erow = erow.push(
                        button(text("↓").size(11.0).color(brand_deep))
                            .padding([2, 4])
                            .style(ghost_button(ink3, brand_deep))
                            .on_press(Message::SshSftpDownload(next_path.clone())),
                    );
                }
                if !srv_id.is_empty() {
                    erow = erow.push(
                        button(text("×").size(11.0).color(ink3))
                            .padding([2, 4])
                            .style(ghost_button(ink3, coral))
                            .on_press(Message::RequestConfirm(ConfirmDialogState {
                                title: format!("删除远端{}？", if is_dir { "目录" } else { "文件" }),
                                body: format!("将永久删除远端路径：{next_path}"),
                                confirm_label: "删除".into(),
                                action: ConfirmAction::DeleteSshSftp(srv_id.clone(), next_path),
                            })),
                    );
                }
                entries_list = entries_list.push(erow);
            }
        }

        let mut sftp_col = column![
            sftp_header,
            paper_scroll_x(crumb_row, p).width(Length::Fill),
            mkdir_row,
            paper_scroll(entries_list, p)
                .width(Length::Fill)
                .height(Length::Fill),
        ]
        .spacing(7)
        .width(Length::Fill)
        .height(Length::Fill);

        if !app.ssh.sftp_preview.is_empty() {
            let preview_title = if app.ssh.sftp_preview_path.is_empty() {
                "文件预览".to_owned()
            } else {
                app.ssh.sftp_preview_path.clone()
            };
            sftp_col = sftp_col.push(
                container(
                    column![
                        row![
                            text(preview_title)
                                .size(10.5)
                                .font(mono_font())
                                .wrapping(text::Wrapping::None)
                                .color(brand_deep)
                                .width(Length::Fill),
                            button(ui_icon(UiIcon::Close, 11.0, ink3))
                                .padding([1, 3])
                                .style(ghost_button(ink3, ink1))
                                .on_press(Message::SshCloseSftpPreview),
                        ]
                        .align_y(Alignment::Center),
                        paper_scroll(
                            text(app.ssh.sftp_preview.clone())
                                .size(11.0)
                                .font(mono_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            p,
                        )
                        .height(Length::Fixed(180.0))
                        .width(Length::Fill),
                    ]
                    .spacing(5),
                )
                .padding(8)
                .width(Length::Fill)
                .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
            );
        }

        let sftp_w = if app.code_chat.open { 235.0 } else { 280.0 };
        let sftp_panel = container(sftp_col)
            .width(Length::Fixed(sftp_w))
            .height(Length::Fill)
            .padding(10)
            .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()));

        main_cols = main_cols.push(sftp_panel);
    }

    column![topbar, main_cols]
        .spacing(0)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}
