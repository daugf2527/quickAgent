//! Unified `SKILL.md` management section (Installed tab) & Community / Private Git Skill Market tab.

use crate::state::{
    AppRuntime, Message, SkillHubMessage, SkillInstallTarget, SkillScopeFilter,
};
use crate::theme::{
    Palette, borderless_input, capsule_cut_radius, flat_button, flat_surface, paper_scroll_x, rgba,
};
use crate::views::typography::{self as typo, TextTone, TitleLevel};
use crate::views::{bold_font, leaf_primary_btn, mono_font, semibold_font, ui_font};
use crate::widgets::leaf_dot;
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Color, Element, Length, Padding};

fn scope_badge(scope: &str) -> (&'static str, TextTone) {
    match scope {
        "project" => ("当前项目", TextTone::Success),
        "global" => ("全局", TextTone::Success),
        "imported" => ("已导入", TextTone::Secondary),
        _ => ("外部工具", TextTone::Secondary),
    }
}

/// Section rendered inside the "已安装" tab of 技能与插件 to display and manage
/// standard `SKILL.md` skills (Project, Global `~/.agents/skills`, Imported, and External tools).
pub(super) fn view_installed_skills_section<'a>(
    app: &'a AppRuntime,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let sm = &app.skill_market;
    let total = sm.installed_skills.len();
    let active_count = sm
        .installed_skills
        .iter()
        .filter(|s| s.enabled && s.scope != "external")
        .count();

    let filter_pill = |label: &'static str, filter: SkillScopeFilter| {
        let active = sm.scope_filter == filter;
        button(
            text(label)
                .size(11.0)
                .font(if active { bold_font() } else { semibold_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { brand_deep } else { ink3 }),
        )
        .padding([4, 9])
        .style(flat_button(
            if active { p.brand_soft } else { p.bg_tint_solid },
            p.bg_tint_hover,
            ink1,
            999.0.into(),
        ))
        .on_press(Message::SkillHub(SkillHubMessage::SetScopeFilter(filter)))
    };

    let target_pill = |label: &'static str, target: SkillInstallTarget| {
        let active = sm.install_target == target;
        button(
            text(label)
                .size(10.5)
                .font(if active { bold_font() } else { semibold_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { brand_deep } else { ink3 }),
        )
        .padding([3, 8])
        .style(flat_button(
            if active { p.brand_soft } else { p.bg_paper },
            p.bg_tint_hover,
            ink1,
            999.0.into(),
        ))
        .on_press(Message::SkillHub(SkillHubMessage::SetInstallTarget(target)))
    };

    let mut section = column![
        row![
            typo::title(format!("已安装 Skill（SKILL.md · {total}）"), TitleLevel::H4, p),
            typo::status_pill(format!("已生效 {active_count}"), TextTone::Success, p),
            space::horizontal(),
            row![
                typo::caption("导入至：", p),
                target_pill("全局", SkillInstallTarget::Global),
                target_pill("当前项目", SkillInstallTarget::Project),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
            button(
                text("+ 导入 SKILL.md")
                    .size(11.0)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([5, 10])
            .style(flat_button(
                p.brand_soft,
                p.bg_tint_hover,
                brand_deep,
                capsule_cut_radius(),
            ))
            .on_press(Message::SkillHub(SkillHubMessage::PickLocalSkillFile)),
            button(
                text("+ 导入文件夹")
                    .size(11.0)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([5, 10])
            .style(flat_button(
                p.bg_tint_solid,
                p.bg_tint_hover,
                ink1,
                capsule_cut_radius(),
            ))
            .on_press(Message::SkillHub(SkillHubMessage::PickLocalSkillFolder)),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        row![
            filter_pill("全部", SkillScopeFilter::All),
            filter_pill("全局 (~/.agents/skills)", SkillScopeFilter::Global),
            filter_pill("当前项目", SkillScopeFilter::Project),
            filter_pill("外部工具 (Claude/OpenClaw/Cursor)", SkillScopeFilter::External),
            space::horizontal(),
            button(
                text("逛社区技能市场 →")
                    .size(11.0)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([4, 10])
            .style(flat_button(
                p.brand_mist,
                p.bg_tint_hover,
                brand_deep,
                999.0.into(),
            ))
            .on_press(Message::SkillHub(SkillHubMessage::SelectTab(
                crate::state::SkillsHubTab::Market,
            ))),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    ]
    .spacing(8)
    .width(Length::Fill);

    let filtered: Vec<_> = sm
        .installed_skills
        .iter()
        .filter(|s| match sm.scope_filter {
            SkillScopeFilter::All => true,
            SkillScopeFilter::Global => s.scope == "global" || s.scope == "imported",
            SkillScopeFilter::Project => s.scope == "project",
            SkillScopeFilter::External => s.scope == "external",
        })
        .collect();

    if filtered.is_empty() {
        section = section.push(
            container(
                row![
                    typo::caption(
                        "当前筛选下暂无 SKILL.md 技能 · 可点击右上角「导入 SKILL.md」或前往「技能市场」一键安装 Anthropic / OpenClaw 社区技能。",
                        p,
                    ),
                ],
            )
            .padding([10, 12])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into())),
        );
        return section.into();
    }

    for sk in filtered {
        let (scope_txt, scope_tone) = scope_badge(&sk.scope);
        let is_preview = sm.expanded_preview.as_deref() == Some(sk.skill_dir.as_str());
        let is_external = sk.scope == "external";

        let mut title_row = row![
            text(sk.title.clone())
                .size(13.0)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            text(format!("/{}", sk.name))
                .size(11.0)
                .font(mono_font())
                .wrapping(text::Wrapping::None)
                .color(ink3),
            typo::status_pill(scope_txt, scope_tone, p),
        ]
        .spacing(7)
        .align_y(Alignment::Center);

        if let Some(repo) = &sk.repo_source {
            title_row = title_row.push(typo::inline_code(repo.clone(), p));
        }

        let mut action_row = row![
            button(
                text(if is_preview { "收起" } else { "预览" })
                    .size(11.0)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if is_preview { brand_deep } else { ink2 }),
            )
            .padding([4, 9])
            .style(flat_button(
                if is_preview { p.brand_soft } else { Color::TRANSPARENT },
                p.bg_tint_hover,
                ink1,
                7.0.into(),
            ))
            .on_press(Message::SkillHub(SkillHubMessage::TogglePreview(
                sk.skill_dir.clone(),
            ))),
        ]
        .spacing(4)
        .align_y(Alignment::Center);

        if is_external {
            action_row = action_row.push(
                button(
                    text("导入到全局")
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
                .on_press(Message::SkillHub(SkillHubMessage::ImportLocalPath {
                    path: sk.skill_dir.clone(),
                    scope: SkillInstallTarget::Global,
                })),
            );
        } else {
            action_row = action_row
                .push(
                    button(
                        text(if sk.enabled { "停用" } else { "启用" })
                            .size(11.0)
                            .font(semibold_font())
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(if sk.enabled { ink2 } else { brand_deep }),
                    )
                    .padding([4, 9])
                    .style(flat_button(
                        Color::TRANSPARENT,
                        p.bg_tint_hover,
                        if sk.enabled { ink1 } else { brand_deep },
                        7.0.into(),
                    ))
                    .on_press(Message::SkillHub(SkillHubMessage::ToggleSkill {
                        skill_dir: sk.skill_dir.clone(),
                        enabled: !sk.enabled,
                    })),
                )
                .push(
                    button(
                        text("删除")
                            .size(11.0)
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(coral),
                    )
                    .padding([4, 8])
                    .style(flat_button(
                        Color::TRANSPARENT,
                        p.coral_soft,
                        coral,
                        7.0.into(),
                    ))
                    .on_press(Message::SkillHub(SkillHubMessage::DeleteSkill(
                        sk.skill_dir.clone(),
                    ))),
                );
        }

        let mut item_col = column![
            row![
                leaf_dot(
                    6.5,
                    if sk.enabled && !is_external {
                        brand
                    } else {
                        rgba(p.ink_4)
                    },
                ),
                column![
                    title_row,
                    text(sk.description.clone())
                        .size(11.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .width(Length::Fill)
                .spacing(2),
                action_row,
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        ]
        .spacing(7);

        if is_preview {
            item_col = item_col.push(
                container(
                    column![
                        text(format!("{} · {}", sk.source_label, sk.path))
                            .size(10.5)
                            .font(mono_font())
                            .color(ink3),
                        text(if sk.preview.is_empty() {
                            "（SKILL.md 内容为空）".to_owned()
                        } else {
                            sk.preview.clone()
                        })
                        .size(11.0)
                        .font(ui_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    ]
                    .spacing(5),
                )
                .padding(Padding::from([8, 10]))
                .width(Length::Fill)
                .style(move |_| flat_surface(p.bg_tint_panel, 9.0.into())),
            );
        }

        section = section.push(
            container(item_col)
                .padding([9, 10])
                .width(Length::Fill)
                .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
        );
    }

    section.into()
}

/// Dedicated "技能市场" tab view inside 技能与插件 for browsing OpenClaw / Anthropic /
/// OpenAI & custom private Git repos and installing skills with 1 click.
pub(super) fn view_skill_market_tab<'a>(
    app: &'a AppRuntime,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let sm = &app.skill_market;

    let mut source_pills = row![].spacing(6).align_y(Alignment::Center);
    for src in &sm.sources {
        let active = sm.active_source_id == src.id;
        source_pills = source_pills.push(
            button(
                text(src.name.clone())
                    .size(11.5)
                    .font(if active { bold_font() } else { semibold_font() })
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if active { brand_deep } else { ink2 }),
            )
            .padding([5, 11])
            .style(flat_button(
                if active { p.brand_soft } else { p.bg_paper },
                p.bg_tint_hover,
                ink1,
                999.0.into(),
            ))
            .on_press(Message::SkillHub(SkillHubMessage::SelectMarketSource(
                src.id.clone(),
            ))),
        );
        if !src.builtin && active {
            source_pills = source_pills.push(
                button(
                    text("移除源")
                        .size(10.5)
                        .shaping(text::Shaping::Advanced)
                        .color(coral),
                )
                .padding([4, 8])
                .style(flat_button(p.coral_soft, p.bg_tint_hover, coral, 999.0.into()))
                .on_press(Message::SkillHub(SkillHubMessage::RemoveSource(
                    src.id.clone(),
                ))),
            );
        }
    }

    let target_pill = |label: &'static str, target: SkillInstallTarget| {
        let active = sm.install_target == target;
        button(
            text(label)
                .size(11.0)
                .font(if active { bold_font() } else { semibold_font() })
                .wrapping(text::Wrapping::None)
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
        .on_press(Message::SkillHub(SkillHubMessage::SetInstallTarget(target)))
    };

    let active_src_desc = sm
        .sources
        .iter()
        .find(|s| s.id == sm.active_source_id)
        .map(|s| format!("{} · {}", s.url, s.description))
        .unwrap_or_else(|| "支持直接浏览 GitHub / 私有 Git 仓库中的标准 SKILL.md 并一键安装".into());

    let mut col = column![
        // Sources bar + Add Git source button
        container(
            column![
                row![
                    paper_scroll_x(source_pills, p).width(Length::Fill),
                    button(
                        text(if sm.add_source_open { "收起表单" } else { "+ 添加 Git 仓库源" })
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
                    .on_press(Message::SkillHub(SkillHubMessage::ToggleAddSource)),
                    button(
                        text("刷新目录")
                            .size(11.0)
                            .font(semibold_font())
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                    )
                    .padding([5, 10])
                    .style(flat_button(
                        p.bg_paper,
                        p.bg_tint_hover,
                        ink1,
                        capsule_cut_radius(),
                    ))
                    .on_press(Message::SkillHub(SkillHubMessage::LoadMarket {
                        source_id: sm.active_source_id.clone(),
                        refresh: true,
                    })),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                text(active_src_desc)
                    .size(11.0)
                    .font(mono_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(6),
        )
        .padding([10, 12])
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 12.0.into())),
    ]
    .spacing(12)
    .width(Length::Fill);

    if sm.add_source_open {
        col = col.push(
            container(
                column![
                    typo::title("添加自定义 / 团队私有 Git 技能仓库", TitleLevel::H5, p),
                    typo::caption(
                        "支持 GitHub 仓库（如 owner/repo）、公司内网 GitLab/Gitea SSH 或 HTTPS 地址，以及本机共享目录。",
                        p,
                    ),
                    row![
                        container(
                            text_input("名称（如：团队技能库）", &sm.new_source_name)
                                .on_input(|v| Message::SkillHub(SkillHubMessage::NewSourceNameChanged(v)))
                                .size(12.0)
                                .padding([6, 9])
                                .style(borderless_input(p)),
                        )
                        .width(Length::FillPortion(2))
                        .style(move |_| flat_surface(p.bg_paper, 9.0.into())),
                        container(
                            text_input(
                                "仓库 URL（如 https://github.com/openclaw/agent-skills 或内网 Git）",
                                &sm.new_source_url,
                            )
                            .on_input(|v| Message::SkillHub(SkillHubMessage::NewSourceUrlChanged(v)))
                            .on_submit(Message::SkillHub(SkillHubMessage::SubmitAddSource))
                            .size(12.0)
                            .font(mono_font())
                            .padding([6, 9])
                            .style(borderless_input(p)),
                        )
                        .width(Length::FillPortion(4))
                        .style(move |_| flat_surface(p.bg_paper, 9.0.into())),
                        container(
                            text_input("分支（默认 main）", &sm.new_source_branch)
                                .on_input(|v| Message::SkillHub(SkillHubMessage::NewSourceBranchChanged(v)))
                                .size(12.0)
                                .font(mono_font())
                                .padding([6, 9])
                                .style(borderless_input(p)),
                        )
                        .width(Length::FillPortion(1))
                        .style(move |_| flat_surface(p.bg_paper, 9.0.into())),
                        leaf_primary_btn(
                            "添加并拉取",
                            p,
                            Message::SkillHub(SkillHubMessage::SubmitAddSource),
                        ),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                ]
                .spacing(7),
            )
            .padding([11, 13])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.brand_mist, 12.0.into())),
        );
    }

    // Search + Install target bar
    col = col.push(
        row![
            container(
                text_input("搜索社区技能名称、slug 或描述…", &sm.market_query)
                    .on_input(|v| Message::SkillHub(SkillHubMessage::MarketQueryChanged(v)))
                    .size(12.0)
                    .padding([6, 10])
                    .style(borderless_input(p)),
            )
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into())),
            row![
                typo::caption("安装目标：", p),
                target_pill("全局（所有项目可用）", SkillInstallTarget::Global),
                target_pill("当前项目（随 Git 共享）", SkillInstallTarget::Project),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    );

    if sm.market_loading {
        col = col.push(
            container(
                text("正在从仓库拉取 SKILL.md 技能目录…")
                    .size(12.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([20, 14]),
        );
        return col.into();
    }

    if let Some(err) = &sm.market_error {
        col = col.push(
            container(
                column![
                    text(format!("拉取技能市场失败：{err}"))
                        .size(12.0)
                        .shaping(text::Shaping::Advanced)
                        .color(coral),
                    typo::caption(
                        "提示：若当前环境访问 GitHub 受限，可点击上方「+ 添加 Git 仓库源」接入公司内网 Git 仓库，或回到「已安装」页直接导入本地 SKILL.md。",
                        p,
                    ),
                ]
                .spacing(5),
            )
            .padding([12, 14])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_paper, 11.0.into())),
        );
        return col.into();
    }

    let needle = sm.market_query.trim().to_ascii_lowercase();
    let visible: Vec<_> = sm
        .market_items
        .iter()
        .filter(|it| {
            needle.is_empty()
                || it.slug.to_ascii_lowercase().contains(&needle)
                || it.name.to_ascii_lowercase().contains(&needle)
                || it.description.to_ascii_lowercase().contains(&needle)
        })
        .collect();

    if visible.is_empty() {
        col = col.push(
            container(typo::caption("该仓库暂无匹配的 SKILL.md 技能。", p))
                .padding([14, 12]),
        );
        return col.into();
    }

    let mut grid = column![].spacing(10).width(Length::Fill);
    for pair in visible.chunks(2) {
        let mut r = row![].spacing(12).width(Length::Fill);
        for item in pair {
            let is_installing = sm.installing_slug.as_deref() == Some(item.slug.as_str());
            let mut top_row = row![
                text(item.name.clone())
                    .size(13.0)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text(format!("/{}", item.slug))
                    .size(10.5)
                    .font(mono_font())
                    .wrapping(text::Wrapping::None)
                    .color(ink3),
                space::horizontal(),
            ]
            .spacing(6)
            .align_y(Alignment::Center);

            if item.installed {
                top_row = top_row.push(typo::status_pill("✓ 已安装", TextTone::Success, p));
            }

            let install_label = if is_installing {
                "安装中…"
            } else if item.installed {
                "更新"
            } else {
                "一键安装"
            };
            let mut footer = row![
                text(item.repo_dir.clone())
                    .size(10.5)
                    .font(mono_font())
                    .color(ink3),
                space::horizontal(),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            if let Some(url) = &item.html_url {
                footer = footer.push(
                    button(
                        text("源码 ↗")
                            .size(10.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    )
                    .padding([4, 8])
                    .style(flat_button(
                        Color::TRANSPARENT,
                        p.bg_tint_hover,
                        ink1,
                        7.0.into(),
                    ))
                    .on_press(Message::OpenReleasePage(url.clone())),
                );
            }

            footer = footer.push(
                button(
                    text(install_label)
                        .size(11.0)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(if is_installing { ink3 } else { brand_deep }),
                )
                .padding([5, 11])
                .style(flat_button(
                    if item.installed {
                        p.bg_tint_solid
                    } else {
                        p.brand_soft
                    },
                    p.bg_tint_hover,
                    brand_deep,
                    capsule_cut_radius(),
                ))
                .on_press_maybe(
                    (!is_installing)
                        .then(|| Message::SkillHub(SkillHubMessage::InstallMarketSkill((*item).clone()))),
                ),
            );

            let card = container(
                column![
                    top_row,
                    text(item.description.clone())
                        .size(11.5)
                        .font(ui_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    footer,
                ]
                .spacing(7),
            )
            .padding([12, 14])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 12.0.into()));

            r = r.push(card);
        }
        if pair.len() == 1 {
            r = r.push(container(space::horizontal()).width(Length::Fill));
        }
        grid = grid.push(r);
    }

    col = col.push(grid);
    col.into()
}
