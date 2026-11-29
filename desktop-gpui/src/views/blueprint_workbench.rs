//! 1:1 GPUI translation of `App.tsx`'s `workbenchShell` (`SkillWorkbench.tsx` + `blueprint/page.tsx`).
//!
//! - Exact `40px` `workbenchTopBar`: segmented `历史编排与技能 | 架构蓝图与最短路径` + hint text
//! - `Flows` mode: interactive historical session orchestration catalog with one-click open
//! - `Blueprint` mode: workspace switcher + pure-JS modules + Tree-sitter JS editor with SWC save
//!   + Knowledge Graph class cards & AST `#1/#2` comment call chain cards

use crate::{
    app::{BlueprintSubTab, QuickAgentApp, WorkbenchMode},
    assets::QuickIcon,
    theme::{QuickPalette, WORKBENCH_TOPBAR_HEIGHT},
};
use gpui::{
    Bounds, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    PathBuilder, Pixels, Point, StatefulInteractiveElement as _, Styled as _, canvas, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::input::Input;
use std::collections::HashMap;

pub fn render_skills_workbench(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let mode = app.workbench_mode;

    let wb_tab = move |id: &'static str, active: bool, label: &'static str, with_icon: bool| {
        let fg = if active {
            p.brand_hover
        } else {
            p.text_secondary
        };
        div()
            .id(id)
            .px(px(12.))
            .py(px(5.))
            .rounded(px(7.))
            .cursor_pointer()
            .bg(if active { p.card_bg } else { p.pill_track_bg })
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(12.5))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(fg)
            .when(with_icon, |el| {
                el.child(QuickIcon::DockBlueprint.svg(14., fg))
            })
            .child(label)
    };

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .bg(p.bg_main)
        .child(
            // Exact 40px workbenchTopBar from App.tsx
            div()
                .h(px(WORKBENCH_TOPBAR_HEIGHT))
                .flex_none()
                .px(px(14.))
                .bg(p.panel_bg)
                .border_b_1()
                .border_color(p.border_subtle)
                .flex()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .p(px(2.))
                        .rounded(px(8.))
                        .bg(p.pill_track_bg)
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .child(
                            wb_tab(
                                "wb-tab-flows",
                                mode == WorkbenchMode::Flows,
                                "历史编排与技能",
                                false,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.workbench_mode = WorkbenchMode::Flows;
                                cx.notify();
                            })),
                        )
                        .child(
                            wb_tab(
                                "wb-tab-bp",
                                mode == WorkbenchMode::Blueprint,
                                "架构蓝图与最短路径",
                                true,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.workbench_mode = WorkbenchMode::Blueprint;
                                if let Some(ws) = this.active_workspace.clone() {
                                    this.refresh_blueprint_kg(ws, cx);
                                }
                                cx.notify();
                            })),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(p.text_muted)
                        .child(if mode == WorkbenchMode::Flows {
                            "查看历史会话编排代码，或一键提炼为架构蓝图最短路径"
                        } else {
                            "代码表示蓝图 · 架构画布 + 从历史会话提炼的可复用最短路径"
                        }),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .id("bp-verify-btn")
                                .px(px(9.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .bg(p.pill_track_bg)
                                .hover(move |s| s.bg(p.hover_bg))
                                .text_size(px(11.5))
                                .text_color(p.text_secondary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.verify_blueprint_action(cx);
                                }))
                                .child("蓝图核验"),
                        )
                        .child(
                            div()
                                .id("bp-ai-dock-btn")
                                .px(px(9.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .bg(if app.code_chat_dock_open {
                                    p.active_pill
                                } else {
                                    p.pill_track_bg
                                })
                                .text_size(px(11.5))
                                .text_color(if app.code_chat_dock_open {
                                    p.sprout_strong
                                } else {
                                    p.text_secondary
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.code_chat_dock_open = !this.code_chat_dock_open;
                                    cx.notify();
                                }))
                                .child("AI 伴随助手"),
                        ),
                ),
        )
        .child(match mode {
            WorkbenchMode::Flows => render_flows_catalog(app, p, cx).into_any_element(),
            WorkbenchMode::Blueprint => render_blueprint_page(app, p, cx).into_any_element(),
        })
}

fn render_flows_catalog(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let tasks: Vec<_> = app
        .tasks
        .iter()
        .filter(|t| !t.archived && t.parent_task_id.is_none() && !t.display_title().starts_with("[观察者]"))
        .take(40)
        .collect();

    div()
        .flex_1()
        .min_h_0()
        .flex()
        .child(
            div()
                .id("wb-flows-scroll")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .p(px(20.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_primary)
                        .child(format!("历史代码编排会话（共 {} 条）", tasks.len())),
                )
                .children(tasks.into_iter().enumerate().map(|(i, task)| {
                    let tid = task.task_id.clone();
                    let tid_prog = task.task_id.clone();
                    let tid_d = task.task_id.clone();
                    let tid_skill = task.task_id.clone();
                    div()
                        .id(("flow-catalog-row", i))
                        .p(px(12.))
                        .rounded(px(10.))
                        .bg(p.card_bg)
                        .border_1()
                        .border_color(p.border_subtle)
                        .hover(move |s| s.border_color(p.card_border))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.text_primary)
                                        .child(task.display_title()),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(p.text_muted)
                                        .child(format!(
                                            "{} · {} · {}",
                                            task.workspace_name(),
                                            task.short_model(),
                                            task.sub_status()
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .id(("flow-prog-btn", i))
                                        .px(px(9.))
                                        .py(px(5.))
                                        .rounded(px(7.))
                                        .bg(p.pill_track_bg)
                                        .hover(move |s| s.bg(p.hover_bg))
                                        .text_size(px(12.))
                                        .text_color(p.text_secondary)
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.load_session_programs_action(
                                                tid_prog.clone(),
                                                cx,
                                            );
                                        }))
                                        .child("查看源码"),
                                )
                                .child(
                                    div()
                                        .id(("flow-draft-btn", i))
                                        .px(px(9.))
                                        .py(px(5.))
                                        .rounded(px(7.))
                                        .bg(p.pill_track_bg)
                                        .hover(move |s| s.bg(p.hover_bg))
                                        .text_size(px(12.))
                                        .text_color(p.text_secondary)
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.create_workflow_draft_action(tid_d.clone(), cx);
                                        }))
                                        .child("提炼草稿"),
                                )
                                .child(
                                    div()
                                        .id(("flow-save-skill-btn", i))
                                        .px(px(9.))
                                        .py(px(5.))
                                        .rounded(px(7.))
                                        .bg(p.pill_track_bg)
                                        .hover(move |s| s.bg(p.hover_bg))
                                        .text_size(px(12.))
                                        .text_color(p.sprout_strong)
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.save_task_as_project_skill_action(
                                                tid_skill.clone(),
                                                cx,
                                            );
                                        }))
                                        .child("存为项目技能"),
                                )
                                .child(
                                    div()
                                        .id(("flow-open-chat", i))
                                        .px(px(9.))
                                        .py(px(5.))
                                        .rounded(px(7.))
                                        .bg(p.active_pill)
                                        .border_1()
                                        .border_color(p.accent_border)
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.sprout_strong)
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_task_from_sidebar(tid.clone(), cx);
                                        }))
                                        .child("打开会话"),
                                ),
                        )
                }))
                .when(!app.workflow_drafts.is_empty(), |el| {
                    el.child(
                        div()
                            .mt(px(12.))
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(format!("已生成的工作流草稿（{}）", app.workflow_drafts.len())),
                    )
                    .children(app.workflow_drafts.iter().enumerate().map(|(di, d)| {
                        let did = d.id.clone();
                        div()
                            .p(px(12.))
                            .rounded(px(10.))
                            .bg(p.card_bg)
                            .border_1()
                            .border_color(p.accent_border)
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.sprout_strong)
                                            .child(d.title.clone()),
                                    )
                                    .when(!d.summary.is_empty(), |c| {
                                        c.child(
                                            div()
                                                .text_size(px(12.))
                                                .text_color(p.text_muted)
                                                .child(d.summary.clone()),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .id(("draft-chat-open", di))
                                    .px(px(10.))
                                    .py(px(5.))
                                    .rounded(px(7.))
                                    .bg(p.brand)
                                    .text_size(px(11.5))
                                    .text_color(gpui::white())
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_workflow_draft_chat_action(did.clone(), cx);
                                    }))
                                    .child("草稿对话"),
                            )
                    }))
                }),
        )
        .when(!app.workbench_programs.is_empty(), |el| {
            // WorkbenchCode right split pane showing `/agent/tasks/{id}/programs`
            el.child(
                div()
                    .id("wb-programs-scroll")
                    .w(px(460.))
                    .h_full()
                    .flex_none()
                    .overflow_y_scroll()
                    .border_l_1()
                    .border_color(p.border_subtle)
                    .bg(p.sidebar_bg)
                    .p(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child(format!(
                                        "历史编排程序源码（{} 轮）",
                                        app.workbench_programs.len()
                                    )),
                            )
                            .child(
                                div()
                                    .id("wb-prog-close")
                                    .text_size(px(12.))
                                    .text_color(p.text_muted)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.workbench_programs.clear();
                                        cx.notify();
                                    }))
                                    .child("✕"),
                            ),
                    )
                    .children(app.workbench_programs.iter().map(|(turn, src)| {
                        div()
                            .p(px(10.))
                            .rounded(px(9.))
                            .bg(p.card_bg)
                            .border_1()
                            .border_color(p.border_subtle)
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.sprout_strong)
                                    .child(format!("第 {turn} 轮编排代码")),
                            )
                            .child(
                                div()
                                    .p(px(8.))
                                    .rounded(px(6.))
                                    .bg(p.sidebar_bg)
                                    .text_size(px(11.5))
                                    .line_height(px(17.))
                                    .text_color(p.text_primary)
                                    .child(src.chars().take(4000).collect::<String>()),
                            )
                    })),
            )
        })
}

fn render_blueprint_page(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let sub = app.blueprint_sub_tab;
    let call_edges: Vec<_> = app
        .kg
        .kg
        .edges
        .iter()
        .filter(|e| e.relation == "calls" && e.label.starts_with('#'))
        .collect();

    let sub_btn = move |id: &'static str, active: bool, label: &'static str| {
        div()
            .id(id)
            .px(px(10.))
            .py(px(4.))
            .rounded(px(6.))
            .cursor_pointer()
            .bg(if active { p.active_pill } else { p.sidebar_bg })
            .border_1()
            .border_color(if active {
                p.accent_border
            } else {
                p.border_subtle
            })
            .text_size(px(12.))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(if active {
                p.sprout_strong
            } else {
                p.text_secondary
            })
            .child(label)
    };

    div()
        .flex_1()
        .min_h_0()
        .flex()
        .child(
            // Left panel: workspace selector + sub-tab switcher + pure-JS modules + AST chains
            div()
                .id("bp-left-scroll")
                .w(px(340.))
                .h_full()
                .flex_none()
                .overflow_y_scroll()
                .border_r_1()
                .border_color(p.border_subtle)
                .bg(p.sidebar_bg)
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    // Project switcher pills
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(app.projects.iter().enumerate().map(|(pi, proj)| {
                            let is_active =
                                app.active_workspace.as_deref() == Some(proj.path.as_str());
                            let path = proj.path.clone();
                            div()
                                .id(("bp-ws-pill", pi))
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .cursor_pointer()
                                .bg(if is_active { p.card_bg } else { p.sidebar_bg })
                                .border_1()
                                .border_color(if is_active {
                                    p.accent_border
                                } else {
                                    p.border_subtle
                                })
                                .text_size(px(11.5))
                                .font_weight(if is_active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(if is_active {
                                    p.sprout_strong
                                } else {
                                    p.text_secondary
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_workspace(path.clone(), cx);
                                }))
                                .child(proj.title.clone())
                        })),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(5.))
                        .child(
                            sub_btn(
                                "bp-sub-code",
                                sub == BlueprintSubTab::JsEditor,
                                "纯 JS 源码",
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.blueprint_sub_tab = BlueprintSubTab::JsEditor;
                                cx.notify();
                            })),
                        )
                        .child(
                            sub_btn(
                                "bp-sub-graph",
                                sub == BlueprintSubTab::ClassGraph,
                                "类图画布",
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.blueprint_sub_tab = BlueprintSubTab::ClassGraph;
                                cx.notify();
                            })),
                        )
                        .child(
                            sub_btn(
                                "bp-sub-playbooks",
                                sub == BlueprintSubTab::Playbooks,
                                "最短路径",
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.blueprint_sub_tab = BlueprintSubTab::Playbooks;
                                cx.notify();
                            })),
                        )
                        .child(
                            sub_btn(
                                "bp-sub-inbox",
                                sub == BlueprintSubTab::Inbox,
                                "提案收件箱",
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.blueprint_sub_tab = BlueprintSubTab::Inbox;
                                cx.notify();
                            })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(format!(
                                    "{} 模块 · {} 类 · {} 边",
                                    app.kg.modules.len(),
                                    app.kg.kg.nodes.len(),
                                    app.kg.kg.edges.len()
                                )),
                        )
                        .child(
                            div()
                                .id("bp-save-btn")
                                .px(px(10.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .bg(p.brand)
                                .hover(move |s| s.bg(p.brand_hover))
                                .text_color(gpui::white())
                                .text_size(px(11.5))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_blueprint_module(cx);
                                }))
                                .child("SWC 校验保存"),
                        ),
                )
                .when(!app.bp_status.is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_muted)
                            .child(app.bp_status.clone()),
                    )
                })
                .children(app.kg.modules.iter().enumerate().map(|(i, m)| {
                    let ns = m.namespace.clone();
                    let code = m.code.clone();
                    let selected = app.selected_module_ns.as_deref() == Some(ns.as_str());
                    div()
                        .id(("bp-mod-card", i))
                        .p(px(10.))
                        .rounded(px(10.))
                        .cursor_pointer()
                        .bg(if selected { p.card_bg } else { p.sidebar_bg })
                        .border_1()
                        .border_color(if selected {
                            p.accent_border
                        } else {
                            p.border_subtle
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.blueprint_sub_tab = BlueprintSubTab::JsEditor;
                            this.open_blueprint_module(ns.clone(), code.clone(), window, cx);
                        }))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(format!("BP.{}", m.namespace)),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(p.text_muted)
                                .child(m.rel_file.clone()),
                        )
                }))
                .when(!call_edges.is_empty(), |el| {
                    el.child(
                        div()
                            .mt(px(6.))
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_muted)
                            .child("AST 注释调用链（零 JSON 枚举）"),
                    )
                    .children(call_edges.into_iter().take(24).map(|e| {
                        let src = e
                            .source_entity
                            .rsplit('.')
                            .next()
                            .unwrap_or(&e.source_entity);
                        let dst = e
                            .target_entity
                            .rsplit('.')
                            .next()
                            .unwrap_or(&e.target_entity);
                        div()
                            .p(px(8.))
                            .rounded(px(8.))
                            .bg(p.card_bg)
                            .border_1()
                            .border_color(p.border_subtle)
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.sprout_strong)
                                    .child(e.label.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_muted)
                                    .child(format!(
                                        "{}.{}() ▶ {}.{}()",
                                        src, e.source_port, dst, e.target_port
                                    )),
                            )
                    }))
                }),
        )
        .child(match sub {
            BlueprintSubTab::JsEditor => div()
                .flex_1()
                .min_h_0()
                .p(px(8.))
                .child(Input::new(&app.bp_editor_state).h_full().bordered(false))
                .into_any_element(),
            BlueprintSubTab::ClassGraph => render_class_graph_canvas(app, p, cx).into_any_element(),
            BlueprintSubTab::Playbooks => render_playbooks_view(app, p, cx).into_any_element(),
            BlueprintSubTab::Inbox => render_inbox_view(app, p, cx).into_any_element(),
        })
}

fn render_class_graph_canvas(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let nodes = &app.kg.kg.nodes;
    let edges = &app.kg.kg.edges;
    let selected_node = app
        .bp_selected_node_id
        .as_deref()
        .and_then(|id| nodes.iter().find(|n| n.id == id))
        .cloned();
    let card_w = 270.0f32;
    let card_h = 128.0f32;
    let gap_x = 48.0f32;
    let gap_y = 44.0f32;
    let cols = 3usize;

    let mut pos: HashMap<String, (f32, f32)> = HashMap::new();
    for (i, node) in nodes.iter().enumerate() {
        let col = i % cols;
        let row = i / cols;
        let x = 24.0 + (col as f32) * (card_w + gap_x);
        let y = 24.0 + (row as f32) * (card_h + gap_y);
        pos.insert(node.id.clone(), (x, y));
        pos.insert(format!("{}.{}", node.namespace, node.name), (x, y));
        pos.insert(node.name.clone(), (x, y));
    }

    let mut edge_curves: Vec<(Point<Pixels>, Point<Pixels>, Point<Pixels>, Point<Pixels>, Hsla)> =
        Vec::new();
    for e in edges {
        let src_short = e.source_entity.rsplit('.').next().unwrap_or(&e.source_entity);
        let dst_short = e.target_entity.rsplit('.').next().unwrap_or(&e.target_entity);
        let src = pos.get(&e.source_entity).or_else(|| pos.get(src_short));
        let dst = pos.get(&e.target_entity).or_else(|| pos.get(dst_short));
        if let (Some(&(sx, sy)), Some(&(tx, ty))) = (src, dst) {
            let p0 = Point::new(px(sx + card_w * 0.5), px(sy + card_h));
            let p3 = Point::new(px(tx + card_w * 0.5), px(ty));
            let dy = ((ty - (sy + card_h)).abs() * 0.45).max(28.0);
            let c1 = Point::new(p0.x, p0.y + px(dy));
            let c2 = Point::new(p3.x, p3.y - px(dy));
            let col: Hsla = if e.relation == "calls" {
                p.sprout_strong
            } else {
                gpui::rgb(0x94a3b8).into()
            };
            edge_curves.push((p0, c1, c2, p3, col));
        }
    }

    let rows = nodes.len().div_ceil(cols).max(1);
    let canvas_w = (24.0 + (cols as f32) * (card_w + gap_x) + 40.0).max(880.0);
    let canvas_h = (24.0 + (rows as f32) * (card_h + gap_y) + 60.0).max(520.0);

    div()
        .flex_1()
        .min_h_0()
        .flex()
        .child(
            div()
                .id("bp-graph-canvas-scroll")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_scroll()
                .bg(p.sidebar_bg)
                .child(if nodes.is_empty() {
                    div()
                        .p(px(36.))
                        .text_size(px(13.))
                        .text_color(p.text_muted)
                        .child("当前工作区暂无纯 JS 蓝图类节点")
                        .into_any_element()
                } else {
                    div()
                        .relative()
                        .w(px(canvas_w))
                        .h(px(canvas_h))
                        .child(
                            canvas(
                                move |bounds, _, _| bounds,
                                move |bounds: Bounds<Pixels>, _, window, _| {
                                    let ox = bounds.origin.x;
                                    let oy = bounds.origin.y;
                                    for (p0, c1, c2, p3, col) in &edge_curves {
                                        let a = Point::new(ox + p0.x, oy + p0.y);
                                        let ca = Point::new(ox + c1.x, oy + c1.y);
                                        let cb = Point::new(ox + c2.x, oy + c2.y);
                                        let b = Point::new(ox + p3.x, oy + p3.y);
                                        let mut stroke = PathBuilder::stroke(px(1.5));
                                        stroke.move_to(a);
                                        stroke.cubic_bezier_to(b, ca, cb);
                                        if let Ok(path) = stroke.build() {
                                            window.paint_path(path, *col);
                                        }
                                        let mut arrow = PathBuilder::fill();
                                        arrow.move_to(b);
                                        arrow.line_to(Point::new(b.x - px(4.), b.y - px(6.)));
                                        arrow.line_to(Point::new(b.x + px(4.), b.y - px(6.)));
                                        arrow.close();
                                        if let Ok(path) = arrow.build() {
                                            window.paint_path(path, *col);
                                        }
                                    }
                                },
                            )
                            .absolute()
                            .inset_0()
                            .size_full(),
                        )
                        .children(nodes.iter().enumerate().map(|(i, node)| {
                            let col = i % cols;
                            let row = i / cols;
                            let x = 24.0 + (col as f32) * (card_w + gap_x);
                            let y = 24.0 + (row as f32) * (card_h + gap_y);
                            let is_sel =
                                app.bp_selected_node_id.as_deref() == Some(node.id.as_str());
                            let nid = node.id.clone();
                            div()
                                .id(("bp-node-card", i))
                                .absolute()
                                .left(px(x))
                                .top(px(y))
                                .w(px(card_w))
                                .h(px(card_h))
                                .p(px(11.))
                                .rounded(px(12.))
                                .bg(p.card_bg)
                                .border_1()
                                .border_color(if is_sel { p.brand } else { p.card_border })
                                .hover(move |s| s.border_color(p.brand))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_blueprint_node_inspector(nid.clone(), cx);
                                }))
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(px(13.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(p.text_primary)
                                                .truncate()
                                                .child(node.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded(px(5.))
                                                .bg(p.active_pill)
                                                .text_size(px(10.5))
                                                .text_color(p.sprout_strong)
                                                .child(node.namespace.clone()),
                                        ),
                                )
                                .when_some(node.extends.clone(), |el, ext| {
                                    el.child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(p.file_link)
                                            .truncate()
                                            .child(format!("◆ extends {ext}")),
                                    )
                                })
                                .when(!node.anchors.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(p.text_muted)
                                            .truncate()
                                            .child(format!("锚点：{}", node.anchors.join(", "))),
                                    )
                                })
                                .children(node.rules.iter().take(2).map(|r| {
                                    div()
                                        .text_size(px(11.))
                                        .text_color(p.amber)
                                        .truncate()
                                        .child(format!("· {r}"))
                                }))
                        }))
                        .into_any_element()
                }),
        )
        .when_some(selected_node, |el, node| {
            // Blueprint InspectorDrawer (`InspectorDrawer.tsx` parity)
            let nid_imp = node.id.clone();
            el.child(
                div()
                    .id("bp-inspector-scroll")
                    .w(px(330.))
                    .h_full()
                    .flex_none()
                    .overflow_y_scroll()
                    .border_l_1()
                    .border_color(p.border_subtle)
                    .bg(p.bg_main)
                    .p(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child(format!("{}.{}", node.namespace, node.name)),
                            )
                            .child(
                                div()
                                    .id("bp-insp-close")
                                    .text_size(px(12.))
                                    .text_color(p.text_muted)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.bp_selected_node_id = None;
                                        cx.notify();
                                    }))
                                    .child("✕"),
                            ),
                    )
                    .when(!node.anchors.is_empty(), |box_el| {
                        box_el.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.text_muted)
                                        .child("源码锚点"),
                                )
                                .children(node.anchors.iter().enumerate().map(|(ai, a)| {
                                    let fp = a.split(':').next().unwrap_or(a).to_owned();
                                    div()
                                        .id(("bp-insp-anchor", ai))
                                        .text_size(px(11.5))
                                        .text_color(p.file_link)
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.dock_tab = crate::app::DockTab::Home;
                                            this.open_doc_in_editor(fp.clone(), window, cx);
                                        }))
                                        .child(a.clone())
                                })),
                        )
                    })
                    .when(!node.rules.is_empty(), |box_el| {
                        box_el.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.text_muted)
                                        .child("架构约束规则"),
                                )
                                .children(node.rules.iter().map(|r| {
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(p.amber)
                                        .child(format!("· {r}"))
                                })),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(
                                div()
                                    .id("bp-insp-impact")
                                    .flex_1()
                                    .px(px(10.))
                                    .py(px(5.))
                                    .rounded(px(7.))
                                    .bg(p.active_pill)
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.sprout_strong)
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.load_blueprint_impact_action(nid_imp.clone(), cx);
                                    }))
                                    .child("影响面分析 (/impact)"),
                            )
                            .child({
                                let ns_jump = node.namespace.clone();
                                div()
                                    .id("bp-insp-edit-js")
                                    .px(px(10.))
                                    .py(px(5.))
                                    .rounded(px(7.))
                                    .bg(p.pill_track_bg)
                                    .text_size(px(11.5))
                                    .text_color(p.text_primary)
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.blueprint_sub_tab = BlueprintSubTab::JsEditor;
                                        if let Some(m) = this
                                            .kg
                                            .modules
                                            .iter()
                                            .find(|m| m.namespace == ns_jump)
                                            .cloned()
                                        {
                                            this.open_blueprint_module(
                                                m.namespace,
                                                m.code,
                                                window,
                                                cx,
                                            );
                                        }
                                        cx.notify();
                                    }))
                                    .child("编辑 JS 模块")
                            }),
                    )
                    .when(!app.bp_inspector_output.is_empty(), |box_el| {
                        box_el.child(
                            div()
                                .p(px(8.))
                                .rounded(px(8.))
                                .bg(p.sidebar_bg)
                                .border_1()
                                .border_color(p.border_subtle)
                                .text_size(px(11.))
                                .line_height(px(16.))
                                .text_color(p.text_secondary)
                                .child(
                                    app.bp_inspector_output
                                        .chars()
                                        .take(3000)
                                        .collect::<String>(),
                                ),
                        )
                    }),
            )
        })
}

fn render_playbooks_view(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let playbooks = &app.blueprint_state.playbooks;
    div()
        .id("bp-playbooks-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(20.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(
            div()
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text_primary)
                .child(format!("最短路径 Playbooks（{}）", playbooks.len())),
        )
        .when(playbooks.is_empty(), |el| {
            el.child(
                div()
                    .py(px(24.))
                    .text_size(px(12.5))
                    .text_color(p.text_muted)
                    .child("当前项目暂未生成 Playbook 最短路径，可在对话后通过观察者自动沉淀。"),
            )
        })
        .children(playbooks.iter().enumerate().map(|(pi, pb)| {
            let expanded = app.expanded_playbook_id.as_deref() == Some(pb.id.as_str());
            let pid = pb.id.clone();
            div()
                .id(("bp-pb-card", pi))
                .p(px(14.))
                .rounded(px(12.))
                .bg(p.card_bg)
                .border_1()
                .border_color(if expanded {
                    p.accent_border
                } else {
                    p.border_subtle
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.expanded_playbook_id.as_deref() == Some(pid.as_str()) {
                        this.expanded_playbook_id = None;
                    } else {
                        this.expanded_playbook_id = Some(pid.clone());
                    }
                    cx.notify();
                }))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(format!(
                                    "{} {}",
                                    if expanded { "▾" } else { "▸" },
                                    pb.title
                                )),
                        )
                        .child(
                            div()
                                .px(px(7.))
                                .py(px(2.))
                                .rounded(px(6.))
                                .bg(p.active_pill)
                                .text_size(px(11.))
                                .text_color(p.sprout_strong)
                                .child(format!("{} 步", pb.steps_count)),
                        ),
                )
                .when(!pb.summary.is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_secondary)
                            .child(pb.summary.clone()),
                    )
                })
                .when(expanded && !pb.steps.is_empty(), |el| {
                    el.child(
                        div()
                            .mt(px(4.))
                            .p(px(10.))
                            .rounded(px(8.))
                            .bg(p.sidebar_bg)
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .children(pb.steps.iter().map(|s| {
                                div()
                                    .text_size(px(12.))
                                    .line_height(px(18.))
                                    .text_color(p.text_primary)
                                    .child(s.clone())
                            })),
                    )
                })
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(p.text_muted)
                        .child(format!("ID: {} · 点击展开步骤", pb.id)),
                )
        }))
}

fn render_inbox_view(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let inbox = &app.blueprint_state.inbox;
    div()
        .id("bp-inbox-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(20.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_primary)
                        .child(format!("观察者蓝图提案收件箱（{}）", inbox.len())),
                )
                .when(!inbox.is_empty(), |el| {
                    el.child(
                        div()
                            .id("bp-inbox-apply-all")
                            .px(px(12.))
                            .py(px(5.))
                            .rounded(px(7.))
                            .bg(p.brand)
                            .hover(move |s| s.bg(p.brand_hover))
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(gpui::white())
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.apply_all_blueprint_inbox_action(cx);
                            }))
                            .child("一键全部落盘"),
                    )
                }),
        )
        .when(inbox.is_empty(), |el| {
            el.child(
                div()
                    .py(px(24.))
                    .text_size(px(12.5))
                    .text_color(p.text_muted)
                    .child("收件箱为空，暂无待处理的观察者蓝图提案。"),
            )
        })
        .children(inbox.iter().enumerate().map(|(i, item)| {
            let id_undo = item.id.clone();
            let id_del = item.id.clone();
            div()
                .p(px(12.))
                .rounded(px(10.))
                .bg(p.card_bg)
                .border_1()
                .border_color(p.border_subtle)
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(item.title.clone()),
                        )
                        .child(
                            div()
                                .px(px(7.))
                                .py(px(1.))
                                .rounded(px(5.))
                                .bg(p.pill_track_bg)
                                .text_size(px(11.))
                                .text_color(p.text_secondary)
                                .child(item.status.clone()),
                        ),
                )
                .when(!item.summary.is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_muted)
                            .child(item.summary.clone()),
                    )
                })
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .id(("bp-inbox-undo", i))
                                .text_size(px(11.5))
                                .text_color(p.file_link)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.undo_blueprint_inbox_action(id_undo.clone(), cx);
                                }))
                                .child("撤销落盘"),
                        )
                        .child(
                            div()
                                .id(("bp-inbox-del", i))
                                .text_size(px(11.5))
                                .text_color(p.danger)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.delete_blueprint_inbox_action(id_del.clone(), cx);
                                }))
                                .child("删除"),
                        ),
                )
        }))
}
