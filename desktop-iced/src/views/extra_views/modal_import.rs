//! External AI app Import & Security Review tab (`SettingsTab::Import`).

use crate::kernel::{
    ConflictStatus, ImportPreview, ImportSourceId, ImportSourceSummary, PendingReviewItem,
    ReviewItemKind, ReviewItemStatus,
};
use crate::state::*;
use crate::theme::*;
use crate::views::typography::{self as typo, TitleLevel};
use crate::views::ui::paper_checkbox_style;
use crate::views::{leaf_primary_btn, mono_font, semibold_font, ui_font};
use crate::widgets::leaf_dot;
use iced::widget::{button, checkbox, column, container, row, space, text};
use iced::{Alignment, Color, Element, Length, Padding};

fn status_badge<'a>(label: &'a str, bg: Color, fg: Color) -> Element<'a, Message> {
    container(
        text(label)
            .size(10.5)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding(Padding::from([2, 8]))
    .style(move |_| flat_surface(bg, capsule_cut_radius()))
    .into()
}

fn conflict_badge<'a>(conflict: &ConflictStatus, p: Palette) -> Element<'a, Message> {
    match conflict {
        ConflictStatus::New => status_badge("新增", p.brand_soft, rgba(p.brand_deep)),
        ConflictStatus::Exists => status_badge("已存在", p.bg_tint_panel, rgba(p.ink_3)),
        ConflictStatus::Conflict => status_badge("合并追加", p.brand_mist, rgba(p.brand_deep)),
    }
}

fn source_badge_color(id: ImportSourceId, p: Palette) -> (Color, Color) {
    match id {
        ImportSourceId::ClaudeCode => (
            rgba([0xEA, 0x58, 0x0C, 0x22]),
            Color::from_rgb8(0xC2, 0x41, 0x0C),
        ),
        ImportSourceId::Codex => (p.brand_soft, rgba(p.brand_deep)),
        ImportSourceId::Cursor => (
            rgba([0x25, 0x63, 0xEB, 0x1F]),
            Color::from_rgb8(0x1D, 0x4E, 0xD8),
        ),
    }
}

fn check_row<'a>(
    checked: bool,
    on_toggle: Option<Message>,
    title: String,
    subtitle: String,
    badge: Element<'a, Message>,
    extra_badge: Option<Element<'a, Message>>,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let mut check = checkbox(checked).size(15.0).style(paper_checkbox_style(p));
    if let Some(message) = on_toggle {
        check = check.on_toggle(move |_| message.clone());
    }
    let mut top = row![
        check,
        text(title)
            .size(12.5)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1)
            .width(Length::Fill),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    if let Some(ex) = extra_badge {
        top = top.push(ex);
    }
    top = top.push(badge);

    let mut body = column![top].spacing(4);
    if !subtitle.is_empty() {
        body = body.push(
            container(
                text(subtitle)
                    .size(11.0)
                    .font(mono_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding(Padding {
                left: 23.0,
                ..Padding::ZERO
            }),
        );
    }

    container(body)
        .width(Length::Fill)
        .padding(Padding::from([9, 12]))
        .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into()))
        .into()
}

pub(super) fn view_import_tab<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ui = &app.import_ui;
    if let Some(preview) = &ui.preview {
        return view_import_preview(ui, preview, p);
    }

    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let coral = rgba(p.coral);

    let refresh_btn = button(
        text(if ui.loading {
            "扫描中…"
        } else {
            "重新扫描"
        })
        .size(12.0)
        .font(semibold_font())
        .shaping(text::Shaping::Advanced)
        .color(ink1),
    )
    .padding(Padding::from([6, 12]))
    .style(flat_button(
        p.bg_tint_solid,
        p.bg_tint_hover,
        ink1,
        10.0.into(),
    ))
    .on_press_maybe((!ui.loading).then_some(Message::Import(ImportMessage::LoadSources)));

    let header = row![
        container(typo::title("导入外部配置", TitleLevel::H2, p)).width(Length::Fill),
        refresh_btn,
    ]
    .align_y(Alignment::Center)
    .spacing(12);

    let mut body = column![header].spacing(14);

    if let Some(err) = &ui.error {
        body = body.push(
            container(
                text(format!("扫描失败：{err}"))
                    .size(12.0)
                    .shaping(text::Shaping::Advanced)
                    .color(coral),
            )
            .width(Length::Fill)
            .padding(Padding::from([10, 12]))
            .style(move |_| flat_surface(p.coral_soft, 10.0.into())),
        );
    }

    body = body.push(
        row![
            typo::field_label("自动同步", p),
            space::horizontal(),
            typo::secondary("尚未开放", p),
        ]
        .align_y(Alignment::Center)
        .spacing(12),
    );

    // 2. Import from another AI app
    let mut sources_col = column![typo::field_label("从其他 AI 应用导入", p)].spacing(8);

    if ui.sources.is_empty() && !ui.loading {
        sources_col = sources_col.push(
            container(
                text("点击右上角“重新扫描”以探测 Claude Code、Codex 与 Cursor 配置。")
                    .size(12.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .width(Length::Fill)
            .padding(Padding::from([12, 14]))
            .style(move |_| super::modal_settings::settings_card(p, 12.0)),
        );
    } else {
        for src in &ui.sources {
            sources_col = sources_col.push(view_source_row(src, ui.preview_loading, p));
        }
    }
    body = body.push(sources_col);

    // 3. Needs attention
    let pending: Vec<&PendingReviewItem> = ui
        .pending_reviews
        .iter()
        .filter(|r| r.status == ReviewItemStatus::Pending)
        .collect();
    let mut attention_col = column![
        row![
            typo::field_label("待审核", p),
            space::horizontal(),
            if !pending.is_empty() {
                status_badge("需人工审核", p.coral_soft, coral)
            } else {
                status_badge("无待审核项", p.bg_tint_panel, ink3)
            }
        ]
        .align_y(Alignment::Center),
        typo::secondary(
            "外部导入的本地命令类 MCP（stdio）与 Hooks 默认隔离禁用，请确认安全后再启用或标记已知悉。",
            p,
        ),
    ]
    .spacing(8);

    if pending.is_empty() {
        attention_col = attention_col.push(
            container(
                text("当前没有待审核的导入项。")
                    .size(12.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .width(Length::Fill)
            .padding(Padding::from([10, 12]))
            .style(move |_| super::modal_settings::settings_card(p, 12.0)),
        );
    } else {
        for item in pending {
            attention_col = attention_col.push(view_pending_review_row(item, p));
        }
    }
    body = body.push(attention_col);

    paper_scroll(body, p).height(Length::Fill).into()
}

fn view_source_row<'a>(
    src: &'a ImportSourceSummary,
    preview_loading: Option<ImportSourceId>,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let (badge_bg, badge_fg) = source_badge_color(src.id, p);
    let total =
        src.mcp_count + src.project_count + src.rule_count + src.skill_count + src.hook_count;
    let loading_this = preview_loading == Some(src.id);

    let sub = if !src.detected {
        format!("未在本机检测到目录（{}）", src.location_hint)
    } else if total == 0 {
        format!("已检测到 {} · 暂无可迁移条目", src.location_hint)
    } else {
        format!(
            "导入前可逐项预览确认 · MCP {} · 项目 {} · 规则 {} · 技能 {} · Hooks {}",
            src.mcp_count, src.project_count, src.rule_count, src.skill_count, src.hook_count
        )
    };

    let btn_label = if loading_this {
        "扫描中…"
    } else if src.last_imported_at.is_some() {
        "再次导入"
    } else {
        "导入"
    };

    let action_btn = button(
        text(btn_label)
            .size(12.0)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(if src.detected && !loading_this {
                ink1
            } else {
                ink3
            }),
    )
    .padding(Padding::from([6, 14]))
    .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 10.0.into()))
    .on_press_maybe(
        (src.detected && !loading_this)
            .then_some(Message::Import(ImportMessage::OpenPreview(src.id))),
    );

    let mut row_items = row![
        container(
            text(src.id.subtitle_badge())
                .size(12.0)
                .font(semibold_font())
                .color(badge_fg),
        )
        .width(Length::Fixed(34.0))
        .height(Length::Fixed(34.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_| flat_surface(badge_bg, 10.0.into())),
        column![
            row![
                text(src.name.clone())
                    .size(13.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                if src.detected {
                    status_badge("已探测", p.brand_soft, rgba(p.brand_deep))
                } else {
                    status_badge("未安装", p.bg_tint_panel, ink3)
                },
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            text(sub)
                .size(11.5)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        ]
        .spacing(3)
        .width(Length::Fill),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    if src.imported_items > 0 {
        row_items = row_items.push(status_badge("已导入过", p.brand_mist, rgba(p.brand_deep)));
    }
    row_items = row_items.push(action_btn);

    container(row_items)
        .width(Length::Fill)
        .padding(Padding::from([11, 14]))
        .style(move |_| super::modal_settings::settings_card(p, 12.0))
        .into()
}

fn view_pending_review_row<'a>(item: &'a PendingReviewItem, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let coral = rgba(p.coral);
    let kind_label = match item.kind {
        ReviewItemKind::McpStdio => "本地 MCP (stdio)",
        ReviewItemKind::Hook => "Hook（已隔离）",
    };

    let mut actions = row![].spacing(8);
    if item.kind == ReviewItemKind::McpStdio {
        actions = actions.push(leaf_primary_btn(
            "通过并启用",
            p,
            Message::Import(ImportMessage::ReviewItem {
                review_id: item.id.clone(),
                approve: true,
            }),
        ));
    }
    actions = actions.push(
        button(
            text(if item.kind == ReviewItemKind::Hook {
                "已知悉（保持隔离）"
            } else {
                "忽略"
            })
            .size(11.5)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink3),
        )
        .padding(Padding::from([6, 12]))
        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 10.0.into()))
        .on_press(Message::Import(ImportMessage::ReviewItem {
            review_id: item.id.clone(),
            approve: false,
        })),
    );

    container(
        row![
            leaf_dot(7.0, coral),
            column![
                row![
                    text(item.title.clone())
                        .size(12.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    status_badge(kind_label, p.coral_soft, coral),
                    status_badge(item.source.display_name(), p.bg_tint_panel, ink3),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                text(item.detail.clone())
                    .size(11.0)
                    .font(mono_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(4)
            .width(Length::Fill),
            actions,
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([10, 12]))
    .style(move |_| super::modal_settings::settings_card(p, 12.0))
    .into()
}

fn view_import_preview<'a>(
    ui: &'a ImportUiState,
    preview: &'a ImportPreview,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let coral = rgba(p.coral);

    let back_btn = button(
        text("← 返回列表")
            .size(12.0)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
    )
    .padding(Padding::from([6, 12]))
    .style(flat_button(
        p.bg_tint_solid,
        p.bg_tint_hover,
        ink1,
        10.0.into(),
    ))
    .on_press(Message::Import(ImportMessage::ClosePreview));

    let select_all_btn = button(
        text("全选")
            .size(11.5)
            .font(ui_font())
            .shaping(text::Shaping::Advanced)
            .color(ink2),
    )
    .padding(Padding::from([5, 10]))
    .style(flat_button(
        p.bg_tint_solid,
        p.bg_tint_hover,
        ink1,
        9.0.into(),
    ))
    .on_press(Message::Import(ImportMessage::SelectAllInPreview(true)));

    let clear_btn = button(
        text("清空")
            .size(11.5)
            .font(ui_font())
            .shaping(text::Shaping::Advanced)
            .color(ink2),
    )
    .padding(Padding::from([5, 10]))
    .style(flat_button(
        p.bg_tint_solid,
        p.bg_tint_hover,
        ink1,
        9.0.into(),
    ))
    .on_press(Message::Import(ImportMessage::SelectAllInPreview(false)));

    let header = row![
        column![
            typo::title(
                format!("导入前预览 · {}", preview.source_name),
                TitleLevel::H2,
                p
            ),
            typo::secondary(
                format!(
                    "来源目录：{}（密钥字段已自动脱敏，stdio MCP 与 Hooks 导入后需人工审核）",
                    preview.location_hint
                ),
                p,
            ),
        ]
        .spacing(4)
        .width(Length::Fill),
        select_all_btn,
        clear_btn,
        back_btn,
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let mut list = column![header].spacing(12);

    if !preview.mcp_servers.is_empty() {
        list = list.push(typo::field_label("MCP 服务", p));
        for srv in &preview.mcp_servers {
            let env_note = if srv.env_keys.is_empty() {
                String::new()
            } else {
                format!(" · env: [{}]", srv.env_keys.join(", "))
            };
            let sub = format!("{} · {}{}", srv.transport, srv.command_summary, env_note);
            let extra = if srv.requires_review {
                Some(status_badge("导入后需审核", p.coral_soft, coral))
            } else {
                None
            };
            list = list.push(check_row(
                ui.selected_mcp.contains(&srv.id),
                (srv.conflict == ConflictStatus::New)
                    .then(|| Message::Import(ImportMessage::ToggleMcp(srv.id.clone()))),
                srv.name.clone(),
                sub,
                conflict_badge(&srv.conflict, p),
                extra,
                p,
            ));
        }
    }

    if !preview.projects.is_empty() {
        list = list.push(typo::field_label("项目工作区", p));
        for proj in &preview.projects {
            let sessions = preview.sessions.iter().filter(|s|
                s.workspace == proj.path && s.conflict != ConflictStatus::Exists);
            let pending = sessions.clone().count();
            let selected = sessions.filter(|s| ui.selected_sessions.contains(&s.id)).count();
            let extra = if !proj.exists_on_disk {
                Some(status_badge("路径不存在", p.coral_soft, coral))
            } else {
                None
            };
            list = list.push(check_row(
                ui.selected_projects.contains(&proj.id)
                    || (proj.conflict == ConflictStatus::Exists && pending > 0 && selected == pending),
                (proj.exists_on_disk && (proj.conflict == ConflictStatus::New || pending > 0))
                    .then(|| Message::Import(ImportMessage::ToggleProject(proj.id.clone()))),
                if pending > 0 {
                    format!("{} · 已选 {selected}/{pending} 个会话", proj.title)
                } else { proj.title.clone() },
                proj.path.clone(),
                conflict_badge(&proj.conflict, p),
                extra,
                p,
            ));
        }
    }

    if !preview.sessions.is_empty() {
        list = list.push(typo::field_label("历史会话（含消息正文和所属项目）", p));
        for session in &preview.sessions {
            list = list.push(check_row(
                ui.selected_sessions.contains(&session.id),
                (session.conflict != ConflictStatus::Exists)
                    .then(|| Message::Import(ImportMessage::ToggleSession(session.id.clone()))),
                session.title.clone().unwrap_or_else(|| session.date.clone()),
                format!("{} · {} 条消息 · {}", session.workspace, session.count, session.date),
                if session.conflict == ConflictStatus::Conflict {
                    status_badge("可补齐", p.brand_soft, rgba(p.brand_deep))
                } else { conflict_badge(&session.conflict, p) },
                None,
                p,
            ));
        }
    }
    if !preview.rules.is_empty() {
        list = list.push(typo::field_label("指令与规则", p));
        for rule in &preview.rules {
            let sub = format!("目标：{} · {}", rule.target_label, rule.preview);
            list = list.push(check_row(
                ui.selected_rules.contains(&rule.id),
                (rule.conflict != ConflictStatus::Exists)
                    .then(|| Message::Import(ImportMessage::ToggleRule(rule.id.clone()))),
                rule.title.clone(),
                sub,
                conflict_badge(&rule.conflict, p),
                None,
                p,
            ));
        }
    }

    if !preview.skills.is_empty() {
        list = list.push(typo::field_label("技能与自定义命令", p));
        for sk in &preview.skills {
            list = list.push(check_row(
                ui.selected_skills.contains(&sk.id),
                (sk.conflict == ConflictStatus::New)
                    .then(|| Message::Import(ImportMessage::ToggleSkill(sk.id.clone()))),
                sk.name.clone(),
                sk.description.clone(),
                conflict_badge(&sk.conflict, p),
                None,
                p,
            ));
        }
    }

    if !preview.hooks.is_empty() {
        list = list.push(typo::field_label(
            "Hooks（仅记录到待审核隔离区，不会自动执行）",
            p,
        ));
        for hk in &preview.hooks {
            list = list.push(check_row(
                ui.selected_hooks.contains(&hk.id),
                Some(Message::Import(ImportMessage::ToggleHook(hk.id.clone()))),
                format!("{} ({})", hk.event, hk.matcher),
                hk.command.clone(),
                status_badge("隔离待审", p.coral_soft, coral),
                None,
                p,
            ));
        }
    }

    let selected_total = ui.selected_mcp.len()
        + ui.selected_projects.len()
        + ui.selected_sessions.len()
        + ui.selected_rules.len()
        + ui.selected_skills.len()
        + ui.selected_hooks.len();

    let mut apply_btn = leaf_primary_btn(
        if ui.applying {
            "导入中…"
        } else {
            "确认导入所选项"
        },
        p,
        Message::Import(ImportMessage::ApplySelected),
    );
    if ui.applying || selected_total == 0 {
        apply_btn = button(
            text(if ui.applying {
                "导入中…"
            } else {
                "确认导入所选项"
            })
            .size(12.0)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink3),
        )
        .padding(Padding::from([7, 14]))
        .style(flat_button(
            p.bg_tint_panel,
            p.bg_tint_panel,
            ink3,
            10.0.into(),
        ))
        .into();
    }

    let footer = container(
        row![
            text(format!("已勾选 {selected_total} 项准备导入"))
                .size(12.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink2)
                .width(Length::Fill),
            apply_btn,
        ]
        .align_y(Alignment::Center)
        .spacing(10),
    )
    .width(Length::Fill)
    .padding(Padding::from([10, 14]))
    .style(move |_| super::modal_settings::settings_card(p, 12.0));

    column![paper_scroll(list, p).height(Length::Fill), footer,]
        .spacing(10)
        .height(Length::Fill)
        .into()
}
