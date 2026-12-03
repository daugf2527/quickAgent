//! SSH Workbench, Office Studio Hub, Skills & Plugins Workbench,
//! plus all Modal overlays (`Settings`, `ChatHistory`, `Workspace`, `Memory`,
//! `ProjectNotes`, `ConfirmDialog`, and floating `Toasts`) in Pure-Paper Flat Poster style.

use crate::icons::{
    DockIcon, UiIcon, dock_icon, material_file_icon, material_studio_icon, ui_icon,
};
use crate::state::*;
use crate::theme::*;
use crate::views::typography::{self as typo, TextTone, TitleLevel};
use crate::views::{
    leaf_primary_btn, mono_font, panel_resizer, semibold_font, split_portions,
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
            typo::title("Office 创作台", TitleLevel::H3, p),
            typo::caption("原生优先 · 系统应用打开 / 内置 Web 编辑器 / 定位目录", p),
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

    let cards: Vec<Element<'a, Message>> = app
        .studio_catalog
        .iter()
        .take(6)
        .map(|card| {
            let formats = card.formats.join(" / ");
            let mut ccol = column![
                row![
                    material_studio_icon(&card.slot_id, 26.0),
                    typo::title(card.title.clone(), TitleLevel::H4, p)
                        .wrapping(text::Wrapping::None),
                    space::horizontal(),
                    leaf_dot(7.0, if card.ready { brand } else { rgba(p.ink_4) }),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                typo::secondary(card.subtitle.clone(), p),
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
                && let Some(owner) = card.owner.clone()
            {
                let mut actions = row![].spacing(6).align_y(Alignment::Center);
                if let Some(native_page) = card.native_page.clone() {
                    actions = actions.push(
                        button(
                            text("原生打开")
                                .size(10.5)
                                .font(semibold_font())
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(Color::WHITE),
                        )
                        .padding([3, 10])
                        .style(flat_button(
                            brand,
                            brand_deep,
                            Color::WHITE,
                            capsule_cut_radius(),
                        ))
                        .on_press(if card.slot_id == "database" || card.accent == "database" {
                            Message::Db(crate::state::DbMessage::Enter(None))
                        } else {
                            Message::OpenPluginNativeUi { owner: owner.clone(), page: native_page, file: None }
                        }),
                    );
                    if let Some(web_page) = card.page.clone() {
                        actions = actions.push(
                            button(
                                text("Web ↗")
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
                            .on_press(Message::OpenPluginWebPage {
                                owner,
                                page: web_page,
                            }),
                        );
                    }
                    ccol = ccol.push(actions);
                } else if let Some(page) = card.page.clone() {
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
            }
            container(ccol)
                .width(Length::Fill)
                .padding(Padding::from([13, 15]))
                .style(move |_| flat_surface(p.bg_tint_solid, 16.0.into()))
                .into()
        })
        .collect();

    let compact_grid = app.code_chat.open || app.window_width < 1260.0;
    let modules_row: Element<'a, Message> = if compact_grid {
        let mut grid = column![].spacing(10).width(Length::Fill);
        let mut it = cards.into_iter();
        while let Some(c1) = it.next() {
            let mut r = row![c1].spacing(10).width(Length::Fill);
            if let Some(c2) = it.next() {
                r = r.push(c2);
            } else {
                r = r.push(space().width(Length::Fill));
            }
            if let Some(c3) = it.next() {
                r = r.push(c3);
            } else {
                r = r.push(space().width(Length::Fill));
            }
            grid = grid.push(r);
        }
        grid.into()
    } else {
        row(cards).spacing(10).width(Length::Fill).into()
    };

    let mut recents_col = column![
        typo::title(format!("工作区最近文档 ({})", app.office_recents.len()), TitleLevel::H4, p),
    ]
    .spacing(8);

    if app.office_recents.is_empty() {
        recents_col = recents_col.push(
            container(
                column![
                    ui_icon(UiIcon::Doc, 24.0, ink3),
                    typo::secondary("当前工作区暂未扫描到 Office / Markdown / SQLite 文档", p),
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
                        button(
                            row![
                                container(if !doc.slot_id.is_empty() {
                                    material_studio_icon(&doc.slot_id, 22.0)
                                } else {
                                    material_file_icon(&doc.name, 20.0)
                                })
                                    .width(Length::Fixed(34.0))
                                    .height(Length::Fixed(34.0))
                                    .align_x(Alignment::Center)
                                    .align_y(Alignment::Center)
                                    .style(move |_| flat_surface(p.bg_paper, leaf_stamp_radius())),
                                column![
                                    typo::title(doc.name.clone(), TitleLevel::H5, p),
                                    text(doc.path.clone())
                                        .size(11.0)
                                        .font(mono_font())
                                        .color(ink3),
                                ]
                                .spacing(2)
                                .width(Length::Fill),
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                        )
                        .width(Length::Fill)
                        .padding(0)
                        .style(ghost_button(ink1, brand_deep))
                        .on_press(Message::OpenOfficeInWebEditor {
                            path: doc.path.clone(),
                            slot_id: doc.slot_id.clone(),
                        }),
                        button(
                            text("插件打开 ↗")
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
            typo::title("技能与插件", TitleLevel::H3, p),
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
        typo::title("扩展页面", TitleLevel::H4, p),
        container(
            row![
                container(ui_icon(UiIcon::Doc, 15.0, brand_deep))
                    .width(Length::Fixed(32.0))
                    .height(Length::Fixed(32.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(move |_| flat_surface(p.brand_soft, leaf_stamp_radius())),
                column![
                    typo::title("工作日报 (Daily Report)", TitleLevel::H4, p),
                    typo::secondary("原生纯纸实现 · 日历回顾、昨日内容继承、三段式表单编辑与远端提交", p),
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
            typo::title(format!("已安装技能包 ({})", inv.packages.len()), TitleLevel::H4, p),
        ]
        .spacing(8);

        for pkg in &inv.packages {
            pcol = pcol.push(
                container(
                    row![
                        leaf_dot(7.5, if pkg.enabled { brand } else { rgba(p.ink_4) }),
                        column![
                            typo::title(format!("{} ({})", pkg.title, pkg.name), TitleLevel::H5, p),
                            typo::secondary(pkg.description.clone(), p),
                            typo::caption(
                                format!(
                                    "工具 {} · 页面 {} · 来源 {}",
                                    pkg.tools.len(),
                                    pkg.pages.len(),
                                    pkg.origin
                                ),
                                p,
                            ),
                        ]
                        .width(Length::Fill)
                        .spacing(3),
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
            typo::title(format!("MCP 服务 ({})", inv.mcp_servers.len()), TitleLevel::H4, p),
        ]
        .spacing(6);
        for m in &inv.mcp_servers {
            mcp_col = mcp_col.push(
                container(
                    row![
                        leaf_dot(7.0, status_color(&m.status, p)),
                        text(format!("{} · {} ({} tools)", m.name, m.transport, m.tool_count))
                            .size(12.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink1)
                            .width(Length::Fill),
                        typo::caption(m.status.clone(), p),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding([8, 12])
                .style(move |_| flat_surface(p.bg_tint_solid, 11.0.into())),
            );
        }

        let mut plugin_col = column![
            typo::title(format!("内置运行时插件 ({})", inv.plugins.len()), TitleLevel::H4, p),
        ]
        .spacing(6);
        for pl in &inv.plugins {
            plugin_col = plugin_col.push(
                container(
                    column![
                        row![
                            leaf_dot(6.5, status_color(&pl.status, p)),
                            typo::title(pl.name.clone(), TitleLevel::H5, p),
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
                .padding([8, 12])
                .style(move |_| flat_surface(p.bg_tint_solid, 11.0.into())),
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
            .spacing(4)
            .align_y(Alignment::Start),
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

