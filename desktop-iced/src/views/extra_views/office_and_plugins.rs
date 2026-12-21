//! SSH Workbench, Office Studio Hub, Skills & Plugins Workbench,
//! plus all Modal overlays (`Settings`, `ChatHistory`, `Workspace`, `Memory`,
//! `ProjectNotes`, `ConfirmDialog`, and floating `Toasts`) in Pure-Paper Flat Poster style.

use crate::icons::{
    DockIcon, UiIcon, dock_icon, ui_icon,
};
use crate::state::*;
use crate::theme::*;
use crate::views::typography::{self as typo, TextTone, TitleLevel};
use crate::views::{
    bold_font, leaf_primary_btn, mono_font, panel_resizer, semibold_font, split_portions,
    status_color, ui_font,
};
use crate::widgets::leaf_dot;
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Color, Element, Length, Padding};


// =========================================================================
/// G11 · Pure-Paper `ServerModal` overlay (create & edit SSH server, masked password/key).
pub fn view_ssh_server_modal_overlay<'a>(
    app: &'a AppRuntime,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let modal = app.ssh.server_modal.as_ref()?;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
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
            typo::field_label(label, p),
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
            typo::title(
                if is_edit { "编辑 SSH 服务器" } else { "添加 SSH 服务器" },
                TitleLevel::H3,
                p,
            ),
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
            typo::field_label("认证方式", p),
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
            typo::field_label("环境级别", p),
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
            typo::caption(
                if is_edit {
                    "提示：密码与私钥口令仅通过安全凭据接口更新。"
                } else {
                    "提示：首次连接将自动校验并记录主机指纹。"
                },
                p,
            ),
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

    let active_tab = app.skill_market.tab;
    let skill_count = app.skill_market.installed_skills.len();
    let pkg_count = app
        .plugins_inventory
        .as_ref()
        .map(|inv| inv.packages.len())
        .unwrap_or(0);
    let tab_btn = |label: String, tab: SkillsHubTab| {
        let active = active_tab == tab;
        button(
            text(label)
                .size(12.0)
                .font(if active { bold_font() } else { semibold_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { brand_deep } else { ink2 }),
        )
        .padding([5, 12])
        .style(flat_button(
            if active { p.brand_soft } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink1,
            999.0.into(),
        ))
        .on_press(Message::SkillHub(SkillHubMessage::SelectTab(tab)))
    };

    let tab_switcher = container(
        row![
            tab_btn(
                format!("已安装 · {skill_count} Skill / {pkg_count} 插件"),
                SkillsHubTab::Installed,
            ),
            tab_btn("技能市场".to_owned(), SkillsHubTab::Market),
        ]
        .spacing(4)
        .align_y(Alignment::Center),
    )
    .padding([3, 4])
    .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into()));

    let top_header = container(
        row![
            dock_icon(DockIcon::Plugins, 19.0, brand),
            typo::title("技能与插件", TitleLevel::H3, p),
            tab_switcher,
            space::horizontal(),
            container(
                row![
                    text_input("输入本地技能包路径或远端 URL…", &app.skill_install_path)
                        .on_input(Message::SkillInstallPathChanged)
                        .on_submit(Message::InstallSkillPackage)
                        .size(12.0)
                        .width(Length::Fixed(210.0))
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
                    .wrapping(text::Wrapping::None)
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
    .height(Length::Fixed(54.0))
    .width(Length::Fill)
    .padding(Padding::from([0, 22]))
    .align_y(Alignment::Center);

    if active_tab == SkillsHubTab::Market {
        let market_body = super::skills_hub::view_skill_market_tab(app, p);
        return column![
            top_header,
            container(paper_scroll(market_body, p).height(Length::Fill))
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(Padding {
                    top: 8.0,
                    right: 22.0,
                    bottom: 20.0,
                    left: 22.0,
                }),
        ]
        .spacing(0)
        .width(Length::Fill)
        .height(Length::Fill)
        .into();
    }

    // Built-in studios & docks already live as first-class entries in the left Dock / Office Hub.
    // Keep 扩展页面 focused on standalone extension pages (Daily Report + third-party plugin pages).
    let is_builtin_dock_pkg = |id: &str| {
        matches!(
            id,
            "daily-report"
                | "blueprint"
                | "git"
                | "ssh"
                | "db"
                | "word"
                | "excel"
                | "ppt"
                | "pdf"
                | "markdown"
                | "design"
        )
    };

    let mut page_cards: Vec<Element<'a, Message>> = Vec::new();
    if app.daily_report_available() {
        page_cards.push(
            button(
                row![
                    container(ui_icon(UiIcon::Doc, 18.0, brand_deep))
                        .width(Length::Fixed(34.0))
                        .height(Length::Fixed(34.0))
                        .align_x(Alignment::Center)
                        .align_y(Alignment::Center)
                        .style(move |_| flat_surface(p.brand_soft, leaf_stamp_radius())),
                    column![
                        row![
                            text("工作日报")
                                .size(13.5)
                                .font(bold_font())
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            text("daily-report")
                                .size(11.0)
                                .font(mono_font())
                                .wrapping(text::Wrapping::None)
                                .color(ink3),
                            space::horizontal(),
                            text("→").size(13.0).color(brand_deep),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                        text("日历回顾、昨日内容继承、三段式表单与远端提交")
                            .size(11.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    ]
                    .spacing(3)
                    .width(Length::Fill),
                ]
                .spacing(12)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .padding([12, 14])
            .width(Length::Fill)
            .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 12.0.into()))
            .on_press(Message::OpenPluginPage(Some("daily-report".into())))
            .into(),
        );
    }

    if let Some(inv) = &app.plugins_inventory {
        for pkg in &inv.packages {
            if !pkg.enabled || pkg.pages.is_empty() || is_builtin_dock_pkg(&pkg.id) {
                continue;
            }
            for pg in &pkg.pages {
                if pg.id == "studio-iced" || pg.renderer == "iced" {
                    continue;
                }
                let title = if pg.title.is_empty() || pg.title == pkg.title {
                    pkg.title.clone()
                } else {
                    format!("{} · {}", pkg.title, pg.title)
                };
                let subtitle = if !pkg.description.trim().is_empty() {
                    pkg.description.clone()
                } else {
                    format!("外部插件页 · {} / {}", pkg.id, pg.id)
                };
                page_cards.push(
                    button(
                        row![
                            container(ui_icon(UiIcon::Doc, 17.0, ink2))
                                .width(Length::Fixed(34.0))
                                .height(Length::Fixed(34.0))
                                .align_x(Alignment::Center)
                                .align_y(Alignment::Center)
                                .style(move |_| flat_surface(p.bg_tint_solid, leaf_stamp_radius())),
                            column![
                                row![
                                    text(title)
                                        .size(13.5)
                                        .font(bold_font())
                                        .wrapping(text::Wrapping::None)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink1),
                                    text(format!("{}/{}", pkg.id, pg.id))
                                        .size(10.5)
                                        .font(mono_font())
                                        .wrapping(text::Wrapping::None)
                                        .color(ink3),
                                    space::horizontal(),
                                    text("↗").size(13.0).color(brand_deep),
                                ]
                                .spacing(6)
                                .align_y(Alignment::Center)
                                .width(Length::Fill),
                                text(subtitle)
                                    .size(11.5)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                            ]
                            .spacing(3)
                            .width(Length::Fill),
                        ]
                        .spacing(12)
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                    )
                    .padding([12, 14])
                    .width(Length::Fill)
                    .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 12.0.into()))
                    .on_press(Message::OpenPluginWebPage {
                        owner: pkg.id.clone(),
                        page: pg.id.clone(),
                    })
                    .into(),
                );
            }
        }
    }

    let mut content = column![].spacing(22).width(Length::Fill);

    if !page_cards.is_empty() {
        let mut grid = column![].spacing(10).width(Length::Fill);
        let mut iter = page_cards.into_iter();
        loop {
            let mut row_items: Vec<Element<'a, Message>> = Vec::with_capacity(3);
            for _ in 0..3 {
                if let Some(card) = iter.next() {
                    row_items.push(card);
                } else {
                    break;
                }
            }
            if row_items.is_empty() {
                break;
            }
            let len = row_items.len();
            let mut r = row![].spacing(14).width(Length::Fill);
            for card in row_items {
                r = r.push(card);
            }
            for _ in len..3 {
                r = r.push(container(space::horizontal()).width(Length::Fill));
            }
            grid = grid.push(r);
        }
        content = content.push(
            column![
                row![
                    typo::title("扩展页面", TitleLevel::H4, p),
                    typo::caption("内置工作台与 Office 创作工具可直接从左侧栏或创作台打开", p),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
                grid,
            ]
            .spacing(8)
            .width(Length::Fill),
        );
    }

    // Unified SKILL.md section (Project, Global ~/.agents/skills, Imported, and External tools)
    content = content.push(super::skills_hub::view_installed_skills_section(app, p));

    if let Some(inv) = &app.plugins_inventory {
        let mut pcol = column![
            row![
                typo::title(format!("已安装技能包 ({})", inv.packages.len()), TitleLevel::H4, p),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(2);

        if inv.packages.is_empty() {
            pcol = pcol.push(
                container(typo::caption("暂未安装技能包，可在右上角输入本地路径或远端 URL 安装。", p))
                    .padding([10, 4]),
            );
        } else {
            for pkg in &inv.packages {
                let meta = format!(
                    "{} · {} 工具 · 来源 {}",
                    pkg.name,
                    pkg.tools.len(),
                    pkg.origin
                );
                pcol = pcol.push(
                    container(
                        row![
                            leaf_dot(6.5, if pkg.enabled { brand } else { rgba(p.ink_4) }),
                            column![
                                row![
                                    text(pkg.title.clone())
                                        .size(13.0)
                                        .font(semibold_font())
                                        .wrapping(text::Wrapping::None)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink1),
                                    text(meta)
                                        .size(11.0)
                                        .font(mono_font())
                                        .wrapping(text::Wrapping::None)
                                        .color(ink3),
                                ]
                                .spacing(8)
                                .align_y(Alignment::Center),
                                text(pkg.description.clone())
                                    .size(11.5)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                            ]
                            .width(Length::Fill)
                            .spacing(2),
                            button(
                                text(if pkg.enabled { "停用" } else { "启用" })
                                    .size(11.5)
                                    .font(semibold_font())
                                    .wrapping(text::Wrapping::None)
                                    .shaping(text::Shaping::Advanced)
                                    .color(if pkg.enabled { ink2 } else { brand_deep }),
                            )
                            .padding([4, 9])
                            .style(flat_button(
                                Color::TRANSPARENT,
                                p.bg_tint_hover,
                                if pkg.enabled { ink1 } else { brand_deep },
                                7.0.into(),
                            ))
                            .on_press(Message::ToggleSkillPackage(pkg.id.clone(), !pkg.enabled)),
                            button(
                                text("重载")
                                    .size(11.5)
                                    .wrapping(text::Wrapping::None)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                            )
                            .padding([4, 8])
                            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 7.0.into()))
                            .on_press(Message::ReloadSkillPackage(pkg.id.clone())),
                            button(
                                text("卸载")
                                    .size(11.5)
                                    .wrapping(text::Wrapping::None)
                                    .shaping(text::Shaping::Advanced)
                                    .color(coral),
                            )
                            .padding([4, 8])
                            .style(flat_button(Color::TRANSPARENT, p.coral_soft, coral, 7.0.into()))
                            .on_press(Message::RequestConfirm(ConfirmDialogState {
                                title: "卸载技能包？".into(),
                                body: format!("确认移除技能包「{}」？", pkg.title),
                                confirm_label: "卸载".into(),
                                action: ConfirmAction::RemoveSkillPackage(pkg.id.clone()),
                            })),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    )
                    .padding([9, 8])
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
                );
            }
        }
        content = content.push(pcol);

        let mut mcp_col = column![
            typo::title(format!("MCP 服务 ({})", inv.mcp_servers.len()), TitleLevel::H4, p),
        ]
        .spacing(4);
        if inv.mcp_servers.is_empty() {
            mcp_col = mcp_col.push(
                container(typo::caption("暂无已连接的 MCP 服务", p)).padding([6, 4]),
            );
        } else {
            for m in &inv.mcp_servers {
                mcp_col = mcp_col.push(
                    container(
                        row![
                            leaf_dot(6.5, status_color(&m.status, p)),
                            text(m.name.clone())
                                .size(12.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            text(format!("{} · {} tools", m.transport, m.tool_count))
                                .size(11.0)
                                .font(mono_font())
                                .color(ink3)
                                .width(Length::Fill),
                            typo::caption(m.status.clone(), p),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    )
                    .padding([7, 8])
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 8.0.into())),
                );
            }
        }

        let mut plugin_col = column![
            typo::title(format!("内置运行时插件 ({})", inv.plugins.len()), TitleLevel::H4, p),
        ]
        .spacing(4);
        for pl in &inv.plugins {
            plugin_col = plugin_col.push(
                container(
                    column![
                        row![
                            leaf_dot(6.5, status_color(&pl.status, p)),
                            text(pl.name.clone())
                                .size(12.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            space::horizontal(),
                            typo::status_pill(pl.status.clone(), TextTone::Success, p),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                        typo::caption(
                            format!(
                                "依赖: [{}]  插槽: [{}]",
                                pl.dependencies.join(", "),
                                pl.slots.join(", ")
                            ),
                            p,
                        ),
                    ]
                    .spacing(3),
                )
                .padding([7, 8])
                .width(Length::Fill)
                .style(move |_| flat_surface(p.bg_paper, 8.0.into())),
            );
        }

        let (pl_l, pl_r) = split_portions(app.splits.plugins_split_ratio);
        content = content.push(
            row![
                container(mcp_col).width(Length::FillPortion(pl_l)),
                container(panel_resizer(app, ResizeSide::PluginsSplit, p))
                    .height(Length::Fixed(120.0))
                    .align_y(Alignment::Center),
                container(plugin_col).width(Length::FillPortion(pl_r)),
            ]
            .spacing(12)
            .align_y(Alignment::Start),
        );
    }

    column![
        top_header,
        container(paper_scroll(content, p).height(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding {
                top: 8.0,
                right: 22.0,
                bottom: 20.0,
                left: 22.0,
            }),
    ]
    .spacing(0)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

