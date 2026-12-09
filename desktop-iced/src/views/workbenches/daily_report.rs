//! Built-in Engineering Workbenches in Pure-Paper Flat Poster Style:
//! 1. Blueprint Workbench (interactive Canvas + MiniMap + Inspector + Playbooks + Inbox)
//! 2. Git Workbench (Commit Graph Canvas + Working Tree Stage/Commit/Branch/Stash + Recursive Files)
//! 3. Daily Report Workbench (Monthly Calendar + History Load/Update + 3-Part Editor + Guide + Auth)

use crate::icons::{UiIcon, brand_mark, ui_icon};
use crate::kernel::build_calendar_month_cells;
use crate::markdown_view::{MdBlock, parse_markdown_blocks};
use crate::state::*;
use crate::theme::*;
use crate::views::typography::{self as typo, TextTone, TitleLevel};
use crate::views::{
    bold_font, leaf_primary_btn, mono_font, panel_resizer, semibold_font, split_portions, ui_font,
};
use crate::widgets::leaf_dot;
use iced::widget::{
    button, column, container, row, space, text, text_editor, text_input,
};
use iced::{
    Alignment, Background, Border, Color, Element, Length, Padding, Theme,
};


// =========================================================================
// G02 (T38) · DAILY REPORT PAGE (Pure-Paper React `daily-report/page.tsx` Parity)
// =========================================================================

pub(super) fn daily_editor_style(bg: Color, p: Palette) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    move |_theme, _status| text_editor::Style {
        background: Background::Color(bg),
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: 12.0.into(),
        },
        placeholder: ink3,
        value: ink1,
        selection: p.brand_soft,
    }
}

pub fn view_daily_report<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let ochre = rgba(p.ochre);
    let tab = app.daily.tab.unwrap_or(DailyReportTab::Compose);

    let snap = app.daily.snapshot.as_ref();
    let logged_in = snap.map(|s| s.logged_in).unwrap_or(false);
    let nick = snap
        .map(|s| s.nick_name.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("未登录用户");
    let host_label = snap
        .map(|s| {
            s.base_url
                .trim()
                .trim_start_matches("https://")
                .trim_start_matches("http://")
        })
        .unwrap_or("");
    let avatar_char: String = nick.chars().next().map(|c| c.to_string()).unwrap_or_else(|| "日".into());

    // 1. Unified 52px Top Bar (matches React `daily-report/page.tsx` + `CodexHeader`)
    let mut left_head = row![
        button(
            text("← 插件")
                .size(12.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        )
        .padding([5, 10])
        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 999.0.into()))
        .on_press(Message::OpenPluginPage(None)),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    if logged_in {
        left_head = left_head
            .push(
                container(
                    text(avatar_char)
                        .size(12.5)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .width(Length::Fixed(28.0))
                .height(Length::Fixed(28.0))
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| flat_surface(p.brand_soft, leaf_stamp_radius())),
            )
            .push(
                column![
                    typo::title(nick, TitleLevel::H5, p),
                    text(host_label)
                        .size(11.0)
                        .font(mono_font())
                        .color(ink3),
                ]
                .spacing(1),
            );
    } else {
        left_head = left_head.push(typo::title("工作日报", TitleLevel::H4, p));
    }

    let center_tabs: Element<'a, Message> = if logged_in {
        let seg = |label: &'static str, active: bool, target: DailyReportTab| {
            button(
                text(label)
                    .size(12.5)
                    .font(if active { semibold_font() } else { ui_font() })
                    .shaping(text::Shaping::Advanced)
                    .color(if active { ink1 } else { ink2 }),
            )
            .padding([5, 14])
            .style(flat_button(
                if active { p.bg_paper } else { Color::TRANSPARENT },
                p.bg_tint_hover,
                ink1,
                999.0.into(),
            ))
            .on_press(Message::SelectDailyReportTab(target))
        };
        container(
            row![
                seg("日报填报", tab == DailyReportTab::Compose, DailyReportTab::Compose),
                seg("写作规范", tab == DailyReportTab::Guide, DailyReportTab::Guide),
            ]
            .spacing(2),
        )
        .padding(3)
        .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into()))
        .into()
    } else {
        space().width(0).into()
    };

    let mut right_head = row![
        button(
            text(if app.daily.loading { "同步中…" } else { "刷新" })
                .size(12.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        )
        .padding([6, 12])
        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 999.0.into()))
        .on_press(Message::LoadDailyReport),
        button(
            text("问 AI")
                .size(12.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(brand_deep),
        )
        .padding([6, 12])
        .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 999.0.into()))
        .on_press(Message::ToggleCodeChatDock),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if logged_in {
        right_head = right_head.push(
            button(
                text("退出 / 切换账号")
                    .size(12.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([6, 10])
            .style(ghost_button(ink3, coral))
            .on_press(Message::DailyReportLogout),
        );
    }

    let top_header = container(
        row![
            container(left_head).width(Length::Fill).align_x(Alignment::Start),
            center_tabs,
            container(right_head).width(Length::Fill).align_x(Alignment::End),
        ]
        .spacing(12)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .height(Length::Fixed(52.0))
    .width(Length::Fill)
    .padding(Padding::from([0, 22]))
    .align_y(Alignment::Center);

    // 2. Loading or Centered Login View when not authenticated
    if !logged_in {
        let login_card = container(
            column![
                row![
                    brand_mark(28.0, app.tone.is_dark()),
                    column![
                        typo::title("登录日报系统", TitleLevel::H3, p),
                        typo::secondary("使用公司日报服务的账号密码或个人 Token 登录", p),
                    ]
                    .spacing(3),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
                daily_input_field("服务地址", "日报登录页链接，或 /prod-api 地址", &app.daily.auth_url, DailyField::BaseUrl, p),
                row![
                    container(daily_input_field("账号", "用户名", &app.daily.auth_user, DailyField::Username, p))
                        .width(Length::Fill),
                    container(daily_input_field("密码", "登录密码", &app.daily.auth_pass, DailyField::Password, p))
                        .width(Length::Fill),
                ]
                .spacing(10),
                daily_input_field("或个人 Token（优先于账号密码）", "选填：粘贴访问令牌", &app.daily.auth_token, DailyField::Token, p),
                row![
                    space::horizontal(),
                    leaf_primary_btn(
                        if app.daily.loading { "正在连接…" } else { "登录日报系统" },
                        p,
                        Message::DailyReportLogin,
                    ),
                ],
            ]
            .spacing(14),
        )
        .width(Length::Fixed(480.0))
        .padding(24)
        .style(move |_| flat_surface(p.bg_tint_solid, arch_radius()));

        let centered = container(login_card)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center);

        return column![top_header, centered]
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
    }

    // 3. Logged-in Content: `日报填报` (2-col Form + Calendar/History Rail) OR `写作规范` (Split Editor + Preview)
    let body: Element<'a, Message> = match tab {
        DailyReportTab::Compose => {
            let today_str = snap
                .map(|s| s.draft_date.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(app.daily.draft_date.as_str());
            let is_update = app.daily.draft_report_id.is_some();
            let sessions_cnt = snap.map(|s| s.sessions_count).unwrap_or(0);
            let files_cnt = snap.map(|s| s.files_count).unwrap_or(0);
            let commits_cnt = snap.map(|s| s.commits_count).unwrap_or(0);

            // 3a. Overview bar (Date + activity stats + status badge + carry-over)
            let overview_card = container(
                row![
                    column![
                        typo::eyebrow("填报日期", p),
                        container(
                            text_input("YYYY-MM-DD", &app.daily.draft_date)
                                .on_input(|v| Message::DailyReportFieldChanged(DailyField::Date, v))
                                .size(13.0)
                                .font(mono_font())
                                .padding([6, 10])
                                .style(borderless_input(p)),
                        )
                        .width(Length::Fixed(132.0))
                        .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
                    ]
                    .spacing(4),
                    container(
                        row![
                            stat_chip(sessions_cnt, "会话", p),
                            stat_chip(files_cnt, "文件", p),
                            stat_chip(commits_cnt, "提交", p),
                        ]
                        .spacing(12)
                        .align_y(Alignment::Center),
                    )
                    .padding([8, 12])
                    .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
                    typo::status_pill(
                        if is_update {
                            "当日已有日报 · 提交将更新"
                        } else {
                            "当日尚未提交"
                        },
                        if is_update { TextTone::Success } else { TextTone::Secondary },
                        p,
                    ),
                    space::horizontal(),
                    button(
                        text("续写昨日未完成")
                            .size(12.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([7, 13])
                    .style(flat_button(
                        p.brand_soft,
                        p.bg_tint_hover,
                        brand_deep,
                        capsule_cut_radius(),
                    ))
                    .on_press(Message::DailyReportCarryYesterday),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(Padding::from([12, 16]))
            .style(move |_| flat_surface(p.bg_tint_solid, 18.0.into()));

            // 3b. Project Card with Searchable ProjectPicker (exact React sorting: prefix match first, then shortest)
            let catalog = snap.map(|s| s.projects_catalog.as_slice()).unwrap_or(&[]);
            let needle = app.daily.project_filter.trim().to_lowercase();
            let mut matched_projects: Vec<(&crate::kernel::DailyReportProjectOption, usize)> = catalog
                .iter()
                .filter_map(|opt| {
                    let name = opt.name.trim();
                    if name.is_empty() {
                        return None;
                    }
                    let pos = if needle.is_empty() {
                        0
                    } else {
                        name.to_lowercase().find(&needle)?
                    };
                    Some((opt, pos))
                })
                .collect();
            matched_projects.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.name.len().cmp(&b.0.name.len())));

            let mut picker_bar = row![
                ui_icon(UiIcon::Folder, 14.5, if app.daily.project_picker_open { brand } else { ink3 }),
                text_input("搜索或输入项目名称…", &app.daily.project_filter)
                    .on_input(Message::DailyReportProjectFilterChanged)
                    .size(13.0)
                    .padding([8, 4])
                    .width(Length::Fill)
                    .style(borderless_input(p)),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            if !app.daily.project_filter.is_empty() {
                picker_bar = picker_bar.push(
                    button(ui_icon(UiIcon::Close, 13.0, ink3))
                        .padding([4, 6])
                        .style(ghost_button(ink3, ink1))
                        .on_press(Message::DailyReportProjectFilterChanged(String::new())),
                );
            }
            picker_bar = picker_bar.push(
                button(
                    row![
                        text(if app.daily.project_picker_open { "收起列表" } else { "选择项目" })
                            .size(11.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(if app.daily.project_picker_open { brand_deep } else { ink2 }),
                        crate::icons::chevron_icon(app.daily.project_picker_open, app.tone.is_dark()),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding([5, 10])
                .style(flat_button(
                    if app.daily.project_picker_open {
                        p.brand_soft
                    } else {
                        p.bg_tint_solid
                    },
                    p.bg_tint_hover,
                    ink1,
                    999.0.into(),
                ))
                .on_press(Message::DailyReportToggleProjectPicker),
            );

            let mut project_card_col = column![
                row![
                    leaf_dot(7.0, brand),
                    typo::title("所属项目与工作内容", TitleLevel::H4, p),
                    space::horizontal(),
                    typo::caption(
                        if catalog.is_empty() {
                            "可自由输入项目名".into()
                        } else {
                            format!("共 {} 个可选项目", catalog.len())
                        },
                        p,
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                container(picker_bar)
                    .width(Length::Fill)
                    .padding(Padding::from([2, 10]))
                    .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
            ]
            .spacing(10);

            // Searchable dropdown menu when open
            if app.daily.project_picker_open {
                let mut menu_rows = column![].spacing(2).width(Length::Fill);
                if matched_projects.is_empty() {
                    let empty_hint = if catalog.is_empty() {
                        "暂未读取到远端项目列表，可直接在上方输入框输入项目名称。".to_string()
                    } else {
                        format!("没有匹配的项目，将直接使用当前输入「{}」。", app.daily.project_filter.trim())
                    };
                    menu_rows = menu_rows.push(
                        container(
                            text(empty_hint)
                                .size(12.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        )
                        .padding([10, 10]),
                    );
                } else {
                    for (opt, _) in matched_projects.iter().take(60) {
                        let is_current = opt.name == app.daily.draft_project;
                        let mut opt_row = row![
                            text(opt.name.clone())
                                .size(12.5)
                                .font(if is_current { bold_font() } else { ui_font() })
                                .shaping(text::Shaping::Advanced)
                                .color(if is_current { brand_deep } else { ink1 }),
                            space::horizontal(),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center);

                        if is_current {
                            opt_row = opt_row.push(
                                container(
                                    text("当前")
                                        .size(10.5)
                                        .font(semibold_font())
                                        .shaping(text::Shaping::Advanced)
                                        .color(brand_deep),
                                )
                                .padding([2, 7])
                                .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
                            );
                        }
                        if let Some(id) = opt.id {
                            opt_row = opt_row.push(
                                text(format!("#{id}"))
                                    .size(10.5)
                                    .font(mono_font())
                                    .color(ink4),
                            );
                        }

                        menu_rows = menu_rows.push(
                            button(opt_row)
                                .width(Length::Fill)
                                .padding([7, 10])
                                .style(flat_button(
                                    if is_current { p.brand_mist } else { Color::TRANSPARENT },
                                    p.bg_tint_hover,
                                    ink1,
                                    9.0.into(),
                                ))
                                .on_press(Message::DailyReportPickProject(opt.name.clone())),
                        );
                    }
                }

                let menu_h = ((matched_projects.len().clamp(1, 6) as f32) * 36.0 + 4.0).min(210.0);
                let menu_list = paper_scroll(menu_rows, p)
                    .height(Length::Fixed(menu_h))
                    .width(Length::Fill);

                let menu_footer = container(
                    row![
                        text(format!("匹配 {} / {} 个项目", matched_projects.len(), catalog.len()))
                            .size(11.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                        space::horizontal(),
                        text("点击项目即选中")
                            .size(11.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink4),
                    ]
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([6, 10])
                .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into()));

                project_card_col = project_card_col.push(
                    container(column![menu_list, menu_footer].spacing(6))
                        .width(Length::Fill)
                        .padding(6)
                        .style(move |_| flat_surface(p.bg_paper, 14.0.into())),
                );
            }

            // Multi-line Work Content Editor
            project_card_col = project_card_col
                .push(typo::field_label("今日工作内容（任务 / 完成情况 / 进度%）", p))
                .push(
                    text_editor(&app.daily.work_editor)
                        .placeholder("1. 具体任务或功能：...\n2. 今日完成工作：...\n3. 进度：100%")
                        .on_action(Message::DailyReportWorkAction)
                        .font(ui_font())
                        .size(13.5)
                        .padding(12)
                        .height(Length::Fixed(136.0))
                        .style(daily_editor_style(p.bg_paper, p)),
                );

            let project_card = container(project_card_col)
                .width(Length::Fill)
                .padding(16)
                .style(move |_| flat_surface(p.bg_tint_solid, 18.0.into()));

            // 3c. Common Fields Card (Problems + Overtime/Leave Pills + Reimbursement + Remark)
            let mut ot_row = row![typo::field_label("加班", p)]
                .spacing(6)
                .align_y(Alignment::Center);
            for h in [0u32, 1, 2, 3, 4, 6, 8] {
                let active = app.daily.draft_overtime == h;
                let label = if h == 0 { "无".into() } else { format!("{h}h") };
                ot_row = ot_row.push(
                    button(
                        text(label)
                            .size(11.5)
                            .font(if active { bold_font() } else { semibold_font() })
                            .shaping(text::Shaping::Advanced)
                            .color(if active {
                                if h > 0 { ochre } else { ink1 }
                            } else {
                                ink3
                            }),
                    )
                    .padding([4, 9])
                    .style(flat_button(
                        if active {
                            if h > 0 { p.ochre_soft } else { p.bg_paper }
                        } else {
                            Color::TRANSPARENT
                        },
                        p.bg_tint_hover,
                        ink1,
                        999.0.into(),
                    ))
                    .on_press(Message::DailyReportSetOvertime(h)),
                );
            }

            let mut lv_row = row![typo::field_label("请假", p)]
                .spacing(6)
                .align_y(Alignment::Center);
            for (h, lbl) in [(0u32, "无"), (2, "2h"), (4, "半天"), (8, "1天(8h)")] {
                let active = app.daily.draft_leave == h;
                lv_row = lv_row.push(
                    button(
                        text(lbl)
                            .size(11.5)
                            .font(if active { bold_font() } else { semibold_font() })
                            .shaping(text::Shaping::Advanced)
                            .color(if active {
                                if h > 0 { brand_deep } else { ink1 }
                            } else {
                                ink3
                            }),
                    )
                    .padding([4, 9])
                    .style(flat_button(
                        if active {
                            if h > 0 { p.brand_soft } else { p.bg_paper }
                        } else {
                            Color::TRANSPARENT
                        },
                        p.bg_tint_hover,
                        ink1,
                        999.0.into(),
                    ))
                    .on_press(Message::DailyReportSetLeave(h)),
                );
            }

            let reimb_val = app.daily.draft_reimbursement.trim().parse::<f64>().unwrap_or(0.0);
            let mut common_col = column![
                typo::field_label("遇到的问题", p),
                text_editor(&app.daily.problems_editor)
                    .placeholder("没有就留空；写清楚卡在哪、需要谁配合。")
                    .on_action(Message::DailyReportProblemsAction)
                    .font(ui_font())
                    .size(13.0)
                    .padding(10)
                    .height(Length::Fixed(74.0))
                    .style(daily_editor_style(p.bg_paper, p)),
                row![ot_row, space::horizontal(), lv_row].align_y(Alignment::Center),
                row![
                    container(daily_input_field(
                        "报销费用（元）",
                        "0",
                        &app.daily.draft_reimbursement,
                        DailyField::Reimbursement,
                        p,
                    ))
                    .width(Length::Fixed(160.0)),
                    if reimb_val > 0.0 {
                        Element::from(
                            container(daily_input_field(
                                "报销事由（必填）",
                                "例如：项目出差打车费",
                                &app.daily.draft_reimbursement_reason,
                                DailyField::ReimbursementReason,
                                p,
                            ))
                            .width(Length::Fill),
                        )
                    } else {
                        Element::from(space::horizontal())
                    },
                ]
                .spacing(12)
                .align_y(Alignment::End),
                typo::field_label("备注 / 明日计划", p),
                text_editor(&app.daily.remark_editor)
                    .placeholder("选填")
                    .on_action(Message::DailyReportRemarkAction)
                    .font(ui_font())
                    .size(13.0)
                    .padding(10)
                    .height(Length::Fixed(66.0))
                    .style(daily_editor_style(p.bg_paper, p)),
            ]
            .spacing(10);

            // Keep `common_col` mutable if needed later
            let _ = &mut common_col;
            let common_card = container(common_col)
                .width(Length::Fill)
                .padding(16)
                .style(move |_| flat_surface(p.bg_tint_solid, 18.0.into()));

            // 3d. Submit bar
            let ready_hint = if app.daily.draft_leave >= 8 {
                format!("整天请假（{}h），可直接提交", app.daily.draft_leave)
            } else if !app.daily.draft_project.trim().is_empty() && !app.daily.draft_work.trim().is_empty() {
                "项目与工作内容已就绪，可直接提交".into()
            } else {
                "请选择项目并填写今日工作内容".into()
            };
            let submit_bar = container(
                row![
                    text(ready_hint)
                        .size(12.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                    space::horizontal(),
                    button(
                        text("保存草稿")
                            .size(12.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                    )
                    .padding([8, 16])
                    .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
                    .on_press(Message::DailyReportSaveDraft),
                    leaf_primary_btn(
                        if is_update { "更新日报" } else { "提交日报" },
                        p,
                        Message::DailyReportSubmit,
                    ),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(Padding::from([4, 2]));

            let left_form = paper_scroll(
                column![overview_card, project_card, common_card, submit_bar]
                    .spacing(14)
                    .padding(Padding {
                        top: 6.0,
                        right: 12.0,
                        bottom: 24.0,
                        left: 0.0,
                    }),
                p,
            )
            .width(Length::Fill)
            .height(Length::Fill);

            // 3e. Right Rail (316px): Monthly Calendar Card + Monthly History Card
            let month = if app.daily.calendar_month.is_empty() {
                today_str.get(..7).unwrap_or("2026-11").to_string()
            } else {
                app.daily.calendar_month.clone()
            };
            let mut day_counts: Vec<(String, usize)> = Vec::new();
            if let Some(s) = snap {
                for r in &s.reports {
                    if let Some(entry) = day_counts.iter_mut().find(|(d, _)| d == &r.report_date) {
                        entry.1 += 1;
                    } else {
                        day_counts.push((r.report_date.clone(), 1));
                    }
                }
            }
            let cells = build_calendar_month_cells(&month, &day_counts);
            let filled_days = cells.iter().filter(|c| c.day > 0 && c.count > 0).count();
            let missed_days = cells
                .iter()
                .enumerate()
                .filter(|(idx, c)| {
                    c.day > 0
                        && c.count == 0
                        && (idx % 7) < 5
                        && !today_str.is_empty()
                        && c.date.as_str() < today_str
                })
                .count();

            let month_title = if let Some((y, m)) = month.split_once('-') {
                format!("{y} 年 {m} 月")
            } else {
                month.clone()
            };

            let mut week_hdr = row![].spacing(4);
            for w in ["一", "二", "三", "四", "五", "六", "日"] {
                week_hdr = week_hdr.push(
                    container(
                        text(w)
                            .size(10.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink4),
                    )
                    .width(Length::Fill)
                    .align_x(Alignment::Center),
                );
            }

            let mut cal_rows = column![
                row![
                    typo::title(month_title, TitleLevel::H4, p),
                    space::horizontal(),
                    button(text("‹").size(14.0).font(semibold_font()).color(ink2))
                        .padding([2, 8])
                        .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 8.0.into()))
                        .on_press(Message::DailyReportShiftMonth(-1)),
                    button(text("›").size(14.0).font(semibold_font()).color(ink2))
                        .padding([2, 8])
                        .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 8.0.into()))
                        .on_press(Message::DailyReportShiftMonth(1)),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                row![
                    typo::semantic_text(format!("已填 {filled_days} 天"), 12.0, TextTone::Success, true, p),
                    if missed_days > 0 {
                        Element::from(typo::semantic_text(
                            format!("· 漏填 {missed_days}"),
                            12.0,
                            TextTone::Danger,
                            true,
                            p,
                        ))
                    } else {
                        Element::from(space().width(0))
                    },
                ]
                .spacing(6),
                week_hdr,
            ]
            .spacing(8);

            for (w_idx, week) in cells.chunks(7).enumerate() {
                let mut wrow = row![].spacing(4);
                for (d_idx, cell) in week.iter().enumerate() {
                    let global_idx = w_idx * 7 + d_idx;
                    if cell.day > 0 {
                        let is_filled = cell.count > 0;
                        let is_selected = cell.date == app.daily.draft_date;
                        let is_weekend = (global_idx % 7) >= 5;
                        let is_missed = !is_filled
                            && !is_weekend
                            && !today_str.is_empty()
                            && cell.date.as_str() < today_str;

                        let (bg, fg, dot) = if is_selected {
                            (brand, p.brand_ink, p.brand_ink)
                        } else if is_filled {
                            (p.brand_soft, brand_deep, brand)
                        } else if is_missed {
                            (p.coral_soft, coral, coral)
                        } else if is_weekend {
                            (Color::TRANSPARENT, ink4, Color::TRANSPARENT)
                        } else {
                            (p.bg_paper, ink2, Color::TRANSPARENT)
                        };

                        wrow = wrow.push(
                            button(
                                container(
                                    column![
                                        text(format!("{}", cell.day))
                                            .size(11.5)
                                            .font(if is_selected || is_filled {
                                                bold_font()
                                            } else {
                                                ui_font()
                                            })
                                            .color(fg),
                                        leaf_dot(4.0, dot),
                                    ]
                                    .spacing(2)
                                    .align_x(Alignment::Center),
                                )
                                .width(Length::Fill)
                                .height(Length::Fill)
                                .align_x(Alignment::Center)
                                .align_y(Alignment::Center),
                            )
                            .width(Length::Fill)
                            .height(Length::Fixed(34.0))
                            .padding(0)
                            .style(flat_button(bg, p.bg_tint_hover, fg, 9.0.into()))
                            .on_press(Message::DailyReportSelectDate(cell.date.clone())),
                        );
                    } else {
                        wrow = wrow.push(space().width(Length::Fill));
                    }
                }
                // Pad partial last week to 7 columns so alignment stays crisp
                for _ in week.len()..7 {
                    wrow = wrow.push(space().width(Length::Fill));
                }
                cal_rows = cal_rows.push(wrow);
            }

            cal_rows = cal_rows.push(
                row![
                    leaf_dot(5.0, brand),
                    text("已填").size(10.5).shaping(text::Shaping::Advanced).color(ink3),
                    space().width(6),
                    leaf_dot(5.0, coral),
                    text("漏填").size(10.5).shaping(text::Shaping::Advanced).color(ink3),
                    space::horizontal(),
                    text("点击日期载入或补写")
                        .size(10.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink4),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            );

            let cal_card = container(cal_rows)
                .width(Length::Fill)
                .padding(14)
                .style(move |_| flat_surface(p.bg_tint_solid, 18.0.into()));

            // Monthly History list
            let reports_count = snap.map(|s| s.reports.len()).unwrap_or(0);
            let mut hist_col = column![
                row![
                    typo::title("本月我的日报", TitleLevel::H4, p),
                    space::horizontal(),
                    container(
                        text(format!("{reports_count} 条"))
                            .size(11.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    )
                    .padding([2, 8])
                    .style(move |_| flat_surface(p.bg_paper, 999.0.into())),
                ]
                .align_y(Alignment::Center),
            ]
            .spacing(8);

            if let Some(s) = snap {
                if s.reports.is_empty() {
                    hist_col = hist_col.push(typo::secondary("本月还没有已提交的日报。", p));
                } else {
                    for r in s.reports.iter().take(18) {
                        let is_active_row = r.report_date == app.daily.draft_date;
                        let proj_label = r
                            .projects
                            .first()
                            .map(|(_, name, _)| name.as_str())
                            .filter(|n| !n.is_empty())
                            .unwrap_or("未标注项目");
                        let summary_clean: String = r
                            .summary
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ")
                            .chars()
                            .take(42)
                            .collect();
                        hist_col = hist_col.push(
                            button(
                                column![
                                    row![
                                        leaf_dot(5.5, if is_active_row { brand } else { ink4 }),
                                        text(r.report_date.clone())
                                            .size(11.5)
                                            .font(mono_font())
                                            .color(if is_active_row { brand_deep } else { ink1 }),
                                        space::horizontal(),
                                        text(proj_label.chars().take(16).collect::<String>())
                                            .size(10.5)
                                            .font(semibold_font())
                                            .shaping(text::Shaping::Advanced)
                                            .color(ink3),
                                    ]
                                    .spacing(6)
                                    .align_y(Alignment::Center),
                                    text(summary_clean)
                                        .size(11.5)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink2),
                                ]
                                .spacing(4),
                            )
                            .width(Length::Fill)
                            .padding([8, 10])
                            .style(flat_button(
                                if is_active_row { p.brand_mist } else { p.bg_paper },
                                p.bg_tint_hover,
                                ink1,
                                12.0.into(),
                            ))
                            .on_press(Message::DailyReportLoadHistoryRow(r.id.clone())),
                        );
                    }
                }
            }

            let hist_card = container(hist_col)
                .width(Length::Fill)
                .padding(14)
                .style(move |_| flat_surface(p.bg_tint_solid, 18.0.into()));

            let right_rail = paper_scroll(
                column![cal_card, hist_card]
                    .spacing(12)
                    .padding(Padding {
                        top: 6.0,
                        right: 4.0,
                        bottom: 24.0,
                        left: 0.0,
                    }),
                p,
            )
            .width(Length::Fixed(app.splits.daily_right_width))
            .height(Length::Fill);

            row![
                left_form,
                panel_resizer(app, ResizeSide::DailyRight, p),
                right_rail,
            ]
            .spacing(4)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
        }
        DailyReportTab::Guide => {
            let guide_path = snap.map(|s| s.guide_path.as_str()).unwrap_or("");
            let guide_head = container(
                row![
                    column![
                        typo::title("写作规范（guide.md）", TitleLevel::H3, p),
                        typo::secondary("AI 生成日报前会自动读取这份规范，保持团队统一口径。", p),
                    ]
                    .spacing(3),
                    space::horizontal(),
                    leaf_primary_btn(
                        if app.daily.guide_dirty { "保存规范" } else { "已保存" },
                        p,
                        Message::DailyReportSaveGuide,
                    ),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(Padding::from([12, 16]))
            .style(move |_| flat_surface(p.bg_tint_solid, 18.0.into()));

            let editor_pane = container(
                text_editor(&app.daily.guide_editor)
                    .placeholder("# 日报写作规范\n\n- 按项目分段，每段先写任务再写今天完成的事情\n- 不写无法核实的内容")
                    .on_action(Message::DailyReportGuideAction)
                    .font(mono_font())
                    .size(13.0)
                    .padding(14)
                    .height(Length::Fill)
                    .style(daily_editor_style(p.bg_tint_solid, p)),
            )
            .width(Length::Fill)
            .height(Length::Fill);

            let preview_blocks = parse_markdown_blocks(&app.daily.guide_text);
            let mut preview_col = column![].spacing(8).width(Length::Fill);
            if app.daily.guide_text.trim().is_empty() {
                preview_col = preview_col.push(
                    text("这份规范还是空的，在左侧编辑 Markdown 后右侧会实时预览。")
                        .size(12.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                );
            } else {
                for blk in preview_blocks {
                    match blk {
                        MdBlock::Heading { level, text: h } => {
                            let lvl = match level {
                                1 => TitleLevel::H2,
                                2 => TitleLevel::H3,
                                _ => TitleLevel::H4,
                            };
                            preview_col = preview_col.push(
                                container(typo::title(h, lvl, p))
                                    .padding(Padding { top: if level <= 2 { 6.0 } else { 3.0 }, ..Padding::ZERO }),
                            );
                        }
                        MdBlock::Paragraph(txt) => {
                            preview_col = preview_col.push(typo::body(txt, p));
                        }
                        MdBlock::ListItem { marker, text: txt, .. } => {
                            let lead: Element<'a, Message> = if marker == "-" || marker == "*" || marker == "•" {
                                container(leaf_dot(5.0, brand))
                                    .padding(Padding { top: 7.0, ..Padding::ZERO })
                                    .into()
                            } else {
                                text(marker)
                                    .size(13.0)
                                    .font(mono_font())
                                    .color(brand_deep)
                                    .into()
                            };
                            preview_col = preview_col.push(
                                row![lead, typo::body(txt, p)]
                                    .spacing(8)
                                    .align_y(Alignment::Start),
                            );
                        }
                        MdBlock::Table { headers, rows } => {
                            let mut tcol = column![
                                text(headers.join("  |  "))
                                    .size(12.0)
                                    .font(bold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink1),
                            ]
                            .spacing(4);
                            for r in rows {
                                tcol = tcol.push(
                                    text(r.join("  |  "))
                                        .size(12.0)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink2),
                                );
                            }
                            preview_col = preview_col.push(
                                container(tcol)
                                    .padding([8, 12])
                                    .width(Length::Fill)
                                    .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
                            );
                        }
                        MdBlock::Quote(txt) => {
                            preview_col = preview_col.push(
                                container(
                                    text(txt)
                                        .size(12.5)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink3),
                                )
                                .padding([6, 12])
                                .width(Length::Fill)
                                .style(move |_| flat_surface(p.brand_mist, 10.0.into())),
                            );
                        }
                        MdBlock::Code { code, .. } => {
                            preview_col = preview_col.push(
                                container(
                                    text(code)
                                        .size(12.0)
                                        .font(mono_font())
                                        .color(ink1),
                                )
                                .padding([8, 12])
                                .width(Length::Fill)
                                .style(move |_| flat_surface(p.bg_code, 10.0.into())),
                            );
                        }
                        MdBlock::Math(latex) => {
                            let pretty = crate::math_format::prettify_latex_math(&latex);
                            preview_col = preview_col.push(
                                container(
                                    text(pretty)
                                        .size(13.5)
                                        .shaping(text::Shaping::Advanced)
                                        .color(rgba(p.brand_deep)),
                                )
                                .padding([8, 12])
                                .width(Length::Fill)
                                .style(move |_| flat_surface(p.brand_mist, 10.0.into())),
                            );
                        }
                        MdBlock::Rule => {
                            preview_col = preview_col.push(
                                container(space())
                                    .width(Length::Fill)
                                    .height(Length::Fixed(1.0))
                                    .style(move |_| flat_surface(p.bg_tint_hover, 0.0.into())),
                            );
                        }
                    }
                }
            }

            let preview_pane = container(paper_scroll(preview_col, p).height(Length::Fill))
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(16)
                .style(move |_| flat_surface(p.bg_tint_solid, 16.0.into()));

            let (ed_p, pv_p) = split_portions(app.splits.daily_guide_ratio);
            let mut guide_col = column![
                guide_head,
                row![
                    container(editor_pane)
                        .width(Length::FillPortion(ed_p))
                        .height(Length::Fill),
                    panel_resizer(app, ResizeSide::DailyGuideSplit, p),
                    container(preview_pane)
                        .width(Length::FillPortion(pv_p))
                        .height(Length::Fill),
                ]
                .spacing(4)
                .width(Length::Fill)
                .height(Length::Fill),
            ]
            .spacing(12)
            .width(Length::Fill)
            .height(Length::Fill);

            if !guide_path.is_empty() {
                guide_col = guide_col.push(
                    text(format!("文件位置：{guide_path}"))
                        .size(11.0)
                        .font(mono_font())
                        .color(ink4),
                );
            }

            guide_col.into()
        }
    };

    column![
        top_header,
        container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding {
                top: 4.0,
                right: 22.0,
                bottom: 12.0,
                left: 22.0,
            }),
    ]
    .spacing(0)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn stat_chip<'a>(count: usize, label: &'static str, p: Palette) -> Element<'a, Message> {
    row![
        typo::title(count.to_string(), TitleLevel::H4, p),
        typo::caption(label, p),
    ]
    .spacing(4)
    .align_y(Alignment::Center)
    .into()
}

fn daily_input_field<'a>(
    label: &'static str,
    placeholder: &'static str,
    val: &'a str,
    field: DailyField,
    p: Palette,
) -> Element<'a, Message> {
    let mut input = text_input(placeholder, val)
        .on_input(move |v| Message::DailyReportFieldChanged(field, v))
        .size(13.0)
        .padding([8, 11])
        .style(borderless_input(p));
    if matches!(field, DailyField::Password | DailyField::Token) {
        input = input.secure(true);
    }
    column![
        typo::field_label(label, p),
        container(input)
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
    ]
    .spacing(4)
    .into()
}

// =========================================================================
// G04 (T24–T25) · DOCK #2 WORKBENCH SHELL + `SkillWorkbench` (历史编排与技能)
