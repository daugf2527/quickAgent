//! Built-in Engineering Workbenches in Pure-Paper Flat Poster Style:
//! 1. Blueprint Workbench (interactive Canvas + MiniMap + Inspector + Playbooks + Inbox)
//! 2. Git Workbench (Commit Graph Canvas + Working Tree Stage/Commit/Branch/Stash + Recursive Files)
//! 3. Daily Report Workbench (Monthly Calendar + History Load/Update + 3-Part Editor + Guide + Auth)

use crate::icons::{UiIcon, ui_icon};
use crate::kernel::BlueprintProvenance;
use crate::state::*;
use crate::theme::*;
use crate::views::typography::{self as typo};
use crate::views::{
    bold_font, leaf_primary_btn, mono_font, semibold_font, ui_font,
};
use crate::widgets::leaf_dot;
use iced::widget::{
    button, column, container, row, space, text, text_input,
};
use iced::{
    Alignment, Color, Element, Length, Padding,
};


pub(super) fn bp_input<'a>(
    label: &'static str,
    placeholder: &'static str,
    val: &'a str,
    field: BlueprintField,
    p: Palette,
) -> Element<'a, Message> {
    column![
        typo::field_label(label, p),
        container(
            text_input(placeholder, val)
                .on_input(move |v| Message::BlueprintFieldChanged(field, v))
                .size(12.5)
                .padding([6, 9])
                .style(borderless_input(p)),
        )
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
    ]
    .spacing(4)
    .into()
}


fn provenance_links<'a>(items: &'a [BlueprintProvenance], p: Palette) -> Element<'a, Message> {
    let mut links = column![].spacing(3);
    for item in items.iter().rev().take(5) {
        let note = item.note.trim();
        let label = if note.is_empty() {
            format!("第 {} 轮 · 查看流程", item.turn)
        } else {
            format!("第 {} 轮 · {}", item.turn, note)
        };
        links = links.push(
            button(text(label).size(10.5).shaping(text::Shaping::Advanced))
                .width(Length::Fill)
                .padding([4, 7])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, rgba(p.brand_deep), 7.0.into()))
                .on_press(Message::ShowBlueprintTurn {
                    task_id: item.task_id.clone(),
                    turn: item.turn,
                }),
        );
    }
    links.into()
}

/// G10 · 9-mode Pure-Paper `InspectorDrawer` for Blueprint Workbench.
pub(super) fn view_blueprint_inspector_drawer<'a>(
    app: &'a AppRuntime,
    kg: &'a crate::kernel::BlueprintKgResponse,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let mode = app.blueprint.inspector_mode;

    let modes: [(BlueprintInspectorMode, &'static str); 9] = [
        (BlueprintInspectorMode::Entities, "实体"),
        (BlueprintInspectorMode::EditEntity, "编辑"),
        (BlueprintInspectorMode::Edges, "连线"),
        (BlueprintInspectorMode::Impact, "影响面"),
        (BlueprintInspectorMode::Invariants, "红线"),
        (BlueprintInspectorMode::Scope, "范围"),
        (BlueprintInspectorMode::Distill, "提炼"),
        (BlueprintInspectorMode::Playbook, "路径"),
        (BlueprintInspectorMode::ModuleCode, "模块"),
    ];

    // Clean 3x3 equal-width segmented mode grid (zero jagged rows)
    let mut mode_rows = column![].spacing(4).width(Length::Fill);
    for chunk in modes.chunks(3) {
        let mut r = row![].spacing(4).width(Length::Fill);
        for &(m, label) in chunk {
            let active = mode == m;
            r = r.push(
                button(
                    container(
                        text(label)
                            .size(10.6)
                            .font(if active { semibold_font() } else { ui_font() })
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(if active { brand_deep } else { ink2 }),
                    )
                    .width(Length::Fill)
                    .align_x(Alignment::Center),
                )
                .width(Length::FillPortion(1))
                .padding([5, 4])
                .style(flat_button(
                    if active { p.brand_soft } else { p.bg_tint_solid },
                    p.bg_tint_hover,
                    ink1,
                    7.0.into(),
                ))
                .on_press(Message::BlueprintSetInspectorMode(m)),
            );
        }
        mode_rows = mode_rows.push(r);
    }

    let body: Element<'a, Message> = match mode {
        BlueprintInspectorMode::Entities => {
            let mut node_list = column![].spacing(3);
            for n in &kg.kg.nodes {
                let sel = app.blueprint.selected_node_id.as_deref() == Some(n.id.as_str());
                let display_name = if n.name.chars().count() > 22 {
                    let head: String = n.name.chars().take(21).collect();
                    format!("{head}…")
                } else {
                    n.name.clone()
                };
                node_list = node_list.push(
                    button(
                        row![
                            leaf_dot(6.0, if sel { brand } else { rgba(p.ink_4) }),
                            text(display_name)
                                .size(11.6)
                                .font(if sel { semibold_font() } else { ui_font() })
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(if sel { ink1 } else { ink2 }),
                            space::horizontal(),
                            text(crate::kernel::kg_kind_label(n.entity_kind.as_deref().unwrap_or(&n.kind)))
                                .size(9.5)
                                .wrapping(text::Wrapping::None)
                                .color(ink3),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                    )
                    .width(Length::Fill)
                    .padding([5, 8])
                    .style(flat_button(
                        if sel { p.brand_soft } else { Color::TRANSPARENT },
                        p.bg_tint_hover,
                        ink1,
                        8.0.into(),
                    ))
                    .on_press(Message::SelectBlueprintNode(Some(n.id.clone()))),
                );
            }

            let mut detail_col = column![
                container(paper_scroll(node_list, p))
                    .padding(4)
                    .width(Length::Fill)
                    .height(Length::Fixed(212.0))
                    .style(move |_| iced::widget::container::Style {
                        background: Some(p.bg_paper.into()),
                        border: iced::Border {
                            color: rgba(p.ink_4).scale_alpha(0.30),
                            width: 1.0,
                            radius: 10.0.into(),
                        },
                        ..Default::default()
                    }),
            ]
            .spacing(8)
            .height(Length::Fill);

            if let Some(sel_id) = app.blueprint.selected_node_id.as_deref()
                && let Some(node) = kg.kg.nodes.iter().find(|n| n.id == sel_id)
            {
                let mut quick_actions = row![].spacing(6).align_y(Alignment::Center);
                if node.source_kind == "js" && !node.namespace.is_empty() {
                    quick_actions = quick_actions.push(
                        button(
                            text("编辑 JS 模块")
                                .size(10.8)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(brand_deep),
                        )
                        .padding([4, 9])
                        .style(flat_button(
                            p.brand_soft,
                            p.bg_tint_hover,
                            brand_deep,
                            capsule_cut_radius(),
                        ))
                        .on_press(Message::BlueprintOpenModule(Some(node.namespace.clone()))),
                    );
                } else {
                    quick_actions = quick_actions.push(
                        button(
                            text("编辑实体")
                                .size(10.8)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(brand_deep),
                        )
                        .padding([4, 9])
                        .style(flat_button(
                            p.brand_soft,
                            p.bg_tint_hover,
                            brand_deep,
                            capsule_cut_radius(),
                        ))
                        .on_press(Message::BlueprintSetInspectorMode(
                            BlueprintInspectorMode::EditEntity,
                        )),
                    );
                }
                quick_actions = quick_actions
                    .push(
                        button(
                            text("影响面")
                                .size(10.8)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                        )
                        .padding([4, 9])
                        .style(flat_button(
                            p.bg_tint_solid,
                            p.bg_tint_hover,
                            ink1,
                            capsule_cut_radius(),
                        ))
                        .on_press(Message::BlueprintLoadImpact(node.id.clone())),
                    )
                    .push(space::horizontal());
                if node.source_kind != "js" {
                    quick_actions = quick_actions.push(
                        button(
                            text("删除")
                                .size(10.5)
                                .shaping(text::Shaping::Advanced)
                                .color(coral),
                        )
                        .padding([4, 7])
                        .style(flat_button(
                            Color::TRANSPARENT,
                            p.coral_soft,
                            coral,
                            6.0.into(),
                        ))
                        .on_press(Message::RequestConfirm(ConfirmDialogState {
                            title: format!("删除蓝图实体「{}」？", node.name),
                            body: "删除后将同步移除该共享实体及其关联画布引用。".into(),
                            confirm_label: "确认删除".into(),
                            action: ConfirmAction::DeleteBlueprintEntity(node.id.clone()),
                        })),
                    );
                }

                detail_col = detail_col.push(quick_actions);
                if !node.provenance.is_empty() {
                    detail_col = detail_col.push(provenance_links(&node.provenance, p));
                }

                let kind = node.entity_kind.as_deref().unwrap_or(&node.kind);
                let mut graph_meta = column![text(format!("{} · {}", crate::kernel::kg_kind_label(kind), if node.domain.is_empty() { node.namespace.split('.').next().unwrap_or("") } else { &node.domain }))
                    .size(10.8).font(semibold_font()).color(brand_deep)];
                if !node.tags.is_empty() { graph_meta = graph_meta.push(text(format!("标签：{}", node.tags.join(" · "))).size(10.2).color(ink2)); }
                if !node.anchors.is_empty() { graph_meta = graph_meta.push(text(format!("来源：{}", node.anchors.join(" · "))).size(9.8).font(mono_font()).shaping(text::Shaping::Advanced).color(ink3)); }
                detail_col = detail_col.push(container(graph_meta).padding([7, 9]).width(Length::Fill).style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())));

                // Structured class summary / properties / methods card
                if !node.summary.is_empty()
                    || node.extends.is_some()
                    || !node.properties.is_empty()
                    || !node.ports.is_empty()
                {
                    let mut meta_col = column![].spacing(4);
                    if let Some(ext) = node.extends.as_deref().filter(|s| !s.is_empty()) {
                        meta_col = meta_col.push(
                            text(format!("◆ extends {ext}"))
                                .size(10.5)
                                .font(mono_font())
                                .color(brand_deep),
                        );
                    }
                    if !node.summary.is_empty() {
                        meta_col = meta_col.push(
                            text(node.summary.clone())
                                .size(11.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                        );
                    }
                    for prop in node.properties.iter().take(4) {
                        let line = if let Some(cref) = prop.class_ref.as_deref() {
                            format!("• {} : {} (组合)", prop.name, cref)
                        } else {
                            format!("• {} = {}", prop.name, prop.value)
                        };
                        meta_col = meta_col.push(
                            text(line)
                                .size(10.4)
                                .font(mono_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                        );
                    }
                    for pt in node.ports.iter().take(4) {
                        let sig = if !pt.signature.is_empty() {
                            pt.signature.clone()
                        } else {
                            format!("{}()", pt.name)
                        };
                        meta_col = meta_col.push(
                            text(format!("fn {sig}"))
                                .size(10.4)
                                .font(mono_font())
                                .color(brand_deep),
                        );
                    }
                    detail_col = detail_col.push(
                        container(meta_col)
                            .padding([8, 10])
                            .width(Length::Fill)
                            .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
                    );
                }
            }

            detail_col = detail_col.push(
                container(paper_scroll(
                    text(if app.blueprint.node_source.is_empty() {
                        "点击画布或上方实体查看绑定的源码锚点片段"
                    } else {
                        app.blueprint.node_source.as_str()
                    })
                    .size(11.0)
                    .font(mono_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                    p,
                ))
                .padding(11)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
            );
            detail_col.into()
        }
        BlueprintInspectorMode::EditEntity => {
            let form = column![
                bp_input("实体 ID", "entity-auth-service", &app.blueprint.entity_id, BlueprintField::EntityId, p),
                bp_input("实体名称", "AuthService", &app.blueprint.entity_name, BlueprintField::EntityName, p),
                bp_input("类型 (service / module / store / route)", "service", &app.blueprint.entity_kind, BlueprintField::EntityKind, p),
                bp_input("主源码路径", "src/server/auth.rs", &app.blueprint.entity_file, BlueprintField::EntityFile, p),
                bp_input("职责摘要", "负责令牌签发、刷新与权限守卫", &app.blueprint.entity_summary, BlueprintField::EntitySummary, p),
                row![
                    leaf_primary_btn("保存实体", p, Message::BlueprintSaveEntity),
                    space::horizontal(),
                ]
                .padding(Padding { top: 4.0, ..Padding::ZERO }),
            ]
            .spacing(8);
            paper_scroll(form, p).height(Length::Fill).into()
        }
        BlueprintInspectorMode::Edges => {
            let mut ecol = column![
                bp_input("源实体 ID", "agent_service", &app.blueprint.edge_source, BlueprintField::EdgeSource, p),
                bp_input("目标实体 ID", "blueprint_store", &app.blueprint.edge_target, BlueprintField::EdgeTarget, p),
                bp_input("关系 (calls / composes / extends / guards / must_sync)", "calls", &app.blueprint.edge_relation, BlueprintField::EdgeRelation, p),
                row![leaf_primary_btn("添加连线", p, Message::BlueprintAddEdge)],
                text(format!("当前画布连线 ({})", kg.kg.edges.len()))
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            ]
            .spacing(7);

            for e in &kg.kg.edges {
                let origin_label = match e.origin.as_str() {
                    "ast" => "AST",
                    "semantic" => "语义",
                    _ => "画布",
                };
                let mut erow = row![
                    column![
                        text(format!("{} → {}", e.source_entity, e.target_entity))
                            .size(11.0)
                            .font(mono_font())
                            .color(ink1),
                        row![
                            text(e.relation.clone())
                                .size(10.0)
                                .font(mono_font())
                                .color(brand_deep),
                            container(
                                text(origin_label)
                                    .size(9.2)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                            )
                            .padding([1, 5])
                            .style(move |_| flat_surface(p.bg_tint_solid, 4.0.into())),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                ]
                .spacing(6)
                .align_y(Alignment::Center);

                if e.origin == "semantic" && !e.id.is_empty() {
                    erow = erow.push(
                        button(ui_icon(UiIcon::Close, 11.0, coral))
                            .padding([3, 5])
                            .style(flat_button(
                                Color::TRANSPARENT,
                                p.coral_soft,
                                coral,
                                6.0.into(),
                            ))
                            .on_press(Message::BlueprintDeleteRelation(e.id.clone())),
                    );
                } else if e.origin != "ast" {
                    erow = erow.push(
                        button(ui_icon(UiIcon::Close, 11.0, coral))
                            .padding([3, 5])
                            .style(flat_button(
                                Color::TRANSPARENT,
                                p.coral_soft,
                                coral,
                                6.0.into(),
                            ))
                            .on_press(Message::BlueprintRemoveEdge(
                                e.source_entity.clone(),
                                e.target_entity.clone(),
                            )),
                    );
                }

                let mut edge_card = column![erow].spacing(5);
                if !e.provenance.is_empty() {
                    edge_card = edge_card.push(provenance_links(&e.provenance, p));
                }
                ecol = ecol.push(
                    container(edge_card)
                        .padding([7, 9])
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
                );
            }
            paper_scroll(ecol, p).height(Length::Fill).into()
        }
        BlueprintInspectorMode::Impact => {
            let target_id = app
                .blueprint
                .selected_node_id
                .clone()
                .or_else(|| kg.kg.nodes.first().map(|n| n.id.clone()))
                .unwrap_or_default();
            let mut icol = column![
                row![
                    text(if target_id.is_empty() {
                        "请选择画布实体".to_string()
                    } else {
                        format!("目标：{target_id}")
                    })
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                    space::horizontal(),
                    button(
                        text(if app.blueprint.impact_loading {
                            "分析中…"
                        } else {
                            "重新计算"
                        })
                        .size(10.8)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                    )
                    .padding([4, 9])
                    .style(flat_button(
                        p.brand_soft,
                        p.bg_tint_hover,
                        brand_deep,
                        capsule_cut_radius(),
                    ))
                    .on_press(Message::BlueprintLoadImpact(target_id)),
                ]
                .align_y(Alignment::Center),
                container(paper_scroll(
                    text(if app.blueprint.impact_report.is_empty() {
                        "点击「重新计算」或选中实体触发上下游影响面与测试守卫分析。"
                    } else {
                        app.blueprint.impact_report.as_str()
                    })
                    .size(11.2)
                    .font(mono_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                    p,
                ))
                .padding(12)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
            ]
            .spacing(8)
            .height(Length::Fill);
            let _ = &mut icol;
            icol.into()
        }
        BlueprintInspectorMode::Invariants => {
            let mut rcol = column![
                row![
                    text("图谱不变量与业务红线")
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    button(
                        text("执行校验")
                            .size(10.8)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([4, 9])
                    .style(flat_button(
                        p.brand_soft,
                        p.bg_tint_hover,
                        brand_deep,
                        capsule_cut_radius(),
                    ))
                    .on_press(Message::BlueprintVerify),
                ]
                .align_y(Alignment::Center),
            ]
            .spacing(7);

            let mut total_rules = 0usize;
            for n in &kg.kg.nodes {
                for rule in &n.rules {
                    total_rules += 1;
                    rcol = rcol.push(
                        container(
                            column![
                                text(format!("{} · {}", n.name, n.namespace))
                                    .size(10.5)
                                    .font(semibold_font())
                                    .color(coral),
                                text(rule.clone())
                                    .size(11.5)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink1),
                            ]
                            .spacing(3),
                        )
                        .padding([8, 10])
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.coral_soft, 10.0.into())),
                    );
                }
            }
            if total_rules == 0 {
                rcol = rcol.push(
                    container(
                        text("当前画布尚未记录红线约束，可通过蓝图助手自动提炼或在 JS 模块中声明 static rules。")
                            .size(11.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    )
                    .padding(14)
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
                );
            }
            paper_scroll(rcol, p).height(Length::Fill).into()
        }
        BlueprintInspectorMode::Scope => {
            let matched = kg
                .kg
                .nodes
                .iter()
                .filter(|n| {
                    let q = app.blueprint.scope_query.trim().to_ascii_lowercase();
                    let ns = app.blueprint.scope_namespace.trim().to_ascii_lowercase();
                    (ns.is_empty() || n.namespace.to_ascii_lowercase().contains(&ns))
                        && (q.is_empty()
                            || n.name.to_ascii_lowercase().contains(&q)
                            || n.id.to_ascii_lowercase().contains(&q))
                })
                .count();
            let scol = column![
                bp_input("关键词筛选", "例如 observer / store / routes", &app.blueprint.scope_query, BlueprintField::ScopeQuery, p),
                bp_input("命名空间过滤", "例如 core / server / ui", &app.blueprint.scope_namespace, BlueprintField::ScopeNamespace, p),
                container(
                    text(format!("画布高亮命中：{matched} / {} 个实体（未命中节点将柔和压暗）", kg.kg.nodes.len()))
                        .size(11.5)
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .padding([8, 10])
                .width(Length::Fill)
                .style(move |_| flat_surface(p.brand_mist, 10.0.into())),
            ]
            .spacing(10);
            paper_scroll(scol, p).height(Length::Fill).into()
        }
        BlueprintInspectorMode::Distill => {
            let mut dcol = column![
                text("从历史会话提炼实体与最短路径")
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text("点击任意近期会话，立即在专属蓝图助手中执行增量提炼并自动刷新画布。")
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(7);
            for t in app.tasks.iter().filter(|t| !t.archived).take(10) {
                let title = t
                    .title
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| t.prompt.chars().take(36).collect());
                let prompt = format!(
                    "请从历史会话 {}（{}）提炼关键架构实体、关系边、红线约束与最短路径 Playbook，并增量合入当前项目蓝图。",
                    t.task_id, title
                );
                dcol = dcol.push(
                    button(
                        row![
                            leaf_dot(6.0, brand),
                            text(title)
                                .size(11.5)
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(ink1)
                                .width(Length::Fill),
                            text("提炼 ↗")
                                .size(10.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(brand_deep),
                        ]
                        .spacing(7)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([7, 9])
                    .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 10.0.into()))
                    .on_press(Message::BlueprintAgentSend(Some(prompt))),
                );
            }
            paper_scroll(dcol, p).height(Length::Fill).into()
        }
        BlueprintInspectorMode::Playbook => {
            let pform = column![
                bp_input("Playbook ID", "pb-deploy-release", &app.blueprint.pb_id, BlueprintField::PlaybookId, p),
                bp_input("路径标题", "本地验证与发版最短路径", &app.blueprint.pb_title, BlueprintField::PlaybookTitle, p),
                bp_input("触发场景", "需要编译发布或回归校验时", &app.blueprint.pb_trigger, BlueprintField::PlaybookTrigger, p),
                bp_input("核心摘要", "按最小步骤执行 test + build + 截图验证", &app.blueprint.pb_summary, BlueprintField::PlaybookSummary, p),
                bp_input("执行代码 / 步骤", "cargo test --offline && cargo build", &app.blueprint.pb_code, BlueprintField::PlaybookCode, p),
                row![leaf_primary_btn("保存 Playbook", p, Message::BlueprintSavePlaybook)],
            ]
            .spacing(8);
            paper_scroll(pform, p).height(Length::Fill).into()
        }
        BlueprintInspectorMode::ModuleCode => {
            let mut mcol = column![
                row![
                    text(format!("已加载 JS 模块 ({})", kg.modules.len()))
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    button(
                        text("+ 新建模块")
                            .size(10.8)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([4, 9])
                    .style(flat_button(
                        p.brand_soft,
                        p.bg_tint_hover,
                        brand_deep,
                        capsule_cut_radius(),
                    ))
                    .on_press(Message::BlueprintOpenModule(None)),
                ]
                .align_y(Alignment::Center),
            ]
            .spacing(7);

            if kg.modules.is_empty() {
                mcol = mcol.push(
                    container(
                        text("尚未创建可执行 JS 类模块，点击「+ 新建模块」打开完整代码编辑器。")
                            .size(11.2)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    )
                    .padding(12)
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
                );
            } else {
                for m in &kg.modules {
                    mcol = mcol.push(
                        button(
                            row![
                                column![
                                    text(m.namespace.clone())
                                        .size(11.5)
                                        .font(mono_font())
                                        .color(ink1),
                                    text(format!(
                                        "{} · {} 个类",
                                        m.rel_file,
                                        m.class_names.len()
                                    ))
                                    .size(10.0)
                                    .font(mono_font())
                                    .color(ink3),
                                ]
                                .spacing(2)
                                .width(Length::Fill),
                                text("编辑 ↗")
                                    .size(10.5)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(brand_deep),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center),
                        )
                        .width(Length::Fill)
                        .padding([8, 10])
                        .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 10.0.into()))
                        .on_press(Message::BlueprintOpenModule(Some(m.namespace.clone()))),
                    );
                }
            }
            paper_scroll(mcol, p).height(Length::Fill).into()
        }
    };

    container(
        column![
            row![
                text("图谱检查器")
                    .size(12.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                space::horizontal(),
                text("9 模式")
                    .size(10.0)
                    .font(mono_font())
                    .color(ink3),
            ]
            .align_y(Alignment::Center),
            mode_rows
                .padding(Padding {
                    bottom: 4.0,
                    ..Padding::ZERO
                })
                .width(Length::Fill),
            body,
        ]
        .spacing(8)
        .height(Length::Fill),
    )
    .width(Length::Fixed(app.splits.blueprint_right_width))
    .height(Length::Fill)
    .padding(12)
    .style(move |_| flat_surface(p.bg_paper, 0.0.into()))
    .into()
}

/// G10 · Dedicated isolated `BlueprintAgentDock` mounted on the right of Blueprint Workbench.
pub(super) fn view_blueprint_agent_dock<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let agent = &app.blueprint.agent;

    let header = row![
        container(ui_icon(UiIcon::Chat, 14.0, brand_deep))
            .width(Length::Fixed(26.0))
            .height(Length::Fixed(26.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(move |_| flat_surface(p.brand_soft, leaf_stamp_radius())),
        column![
            text("蓝图专属助手")
                .size(12.5)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            text(if agent.running {
                "分析中 · 完成后自动刷新蓝图"
            } else {
                "独立归档会话 · 专注架构沉淀"
            })
            .size(10.2)
            .shaping(text::Shaping::Advanced)
            .color(if agent.running { brand_deep } else { ink3 }),
        ]
        .spacing(1)
        .width(Length::Fill),
        button(
            text("重置")
                .size(10.5)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        )
        .padding([3, 7])
        .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
        .on_press(Message::BlueprintAgentReset),
        button(ui_icon(UiIcon::Close, 13.0, ink2))
            .padding(4)
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press(Message::BlueprintToggleAgentDock),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let quick_chips = row![
        button(
            text("全项目分析")
                .size(10.5)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(brand_deep),
        )
        .padding([4, 9])
        .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, capsule_cut_radius()))
        .on_press(Message::BlueprintAgentSend(Some(
            "梳理当前知识空间中的代码、文档、数据和决策，并补全带来源的知识关系。".into()
        ))),
        button(
            text("校验锚点")
                .size(10.5)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        )
        .padding([4, 9])
        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
        .on_press(Message::BlueprintAgentSend(Some(
            "核对当前知识图谱的源码锚点与引用是否有效，并修复失效关系。".into()
        ))),
    ]
    .spacing(6);

    let mut feed = column![].spacing(8);
    if agent.blocks.is_empty() {
        feed = feed.push(
            container(
                column![
                    ui_icon(UiIcon::Doc, 20.0, brand),
                    text("发送蓝图分析、提炼或重构指令")
                        .size(12.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    text("任务完成后将自动刷新左侧蓝图画布、最短路径与收件箱。")
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(6)
                .align_x(Alignment::Center),
            )
            .padding(20)
            .width(Length::Fill)
            .align_x(Alignment::Center)
            .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
        );
    } else {
        for blk in &agent.blocks {
            match blk {
                TranscriptBlock::User { text: t, .. } => {
                    feed = feed.push(
                        container(
                            text(t.clone())
                                .size(12.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                        )
                        .padding([8, 11])
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_user, 12.0.into())),
                    );
                }
                TranscriptBlock::Assistant { text: t, .. } if !t.trim().is_empty() => {
                    feed = feed.push(
                        container(
                            text(t.clone())
                                .size(12.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                        )
                        .padding([9, 11])
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
                    );
                }
                TranscriptBlock::Tool { meta, .. } => {
                    feed = feed.push(
                        row![
                            leaf_dot(5.5, brand),
                            text(format!("{} {}", meta.title, meta.summary))
                                .size(11.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    );
                }
                _ => {}
            }
        }
    }

    let action_btn: Element<'a, Message> = if agent.running {
        button(
            text("停止")
                .size(11.5)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(Color::WHITE),
        )
        .padding([6, 12])
        .style(flat_button(coral, coral, Color::WHITE, capsule_cut_radius()))
        .on_press(Message::BlueprintAgentStop)
        .into()
    } else {
        leaf_primary_btn("发送", p, Message::BlueprintAgentSend(None))
    };

    let composer = container(
        row![
            text_input("输入蓝图分析或提炼指令…", &agent.draft)
                .on_input(Message::BlueprintAgentDraftChanged)
                .on_submit(Message::BlueprintAgentSend(None))
                .size(12.0)
                .padding([5, 4])
                .style(borderless_input(p)),
            action_btn,
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([6, 8])
    .width(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_solid, 12.0.into()));

    container(
        column![
            header,
            quick_chips,
            paper_scroll(feed, p).height(Length::Fill),
            composer,
        ]
        .spacing(10)
        .height(Length::Fill),
    )
    .width(Length::Fixed(app.splits.blueprint_right_width))
    .height(Length::Fill)
    .padding(12)
    .style(move |_| flat_surface(p.bg_paper, 0.0.into()))
    .into()
}

