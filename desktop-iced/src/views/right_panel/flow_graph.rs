//! Right Tonal Inspector (`预览 | 变更` — exact React `CodexRightPanel.tsx`),
//! interactive `FlowView` canvas, and detachable `BlueprintObserver` drawer —
//! all in Pure Paper Flat style.

use crate::icons::{UiIcon, ui_icon};
use crate::state::*;
use crate::theme::*;
use crate::views::{
    bold_font, mono_font, panel_resizer, semibold_font,
};
use crate::widgets::leaf_dot;
use iced::widget::{
    button, column, container, row, space, text,
};
use iced::{Alignment, Element, Length, Padding};


// =========================================================================
// T15 · REACT-ALIGNED `FlowView` (Turn Flow Graph Built Directly from Conversation Events)
// =========================================================================

#[derive(Clone)]
struct FlowCardNode {
    id: String,
    kind: &'static str,
    kind_label: &'static str,
    title: String,
    summary: String,
    status: &'static str,
    tools: Vec<(String, String, String)>,
    full_detail: String,
}

struct FlowTurnGroup {
    turn: usize,
    status: &'static str,
    steps_count: usize,
    tools_count: usize,
    nodes: Vec<FlowCardNode>,
}

fn plain_snippet(s: &str, max_chars: usize) -> String {
    let cleaned = s
        .lines()
        .map(|l| {
            l.trim()
                .trim_start_matches('#')
                .trim_start_matches('-')
                .trim_start_matches('*')
                .trim()
        })
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .replace('`', "")
        .replace("**", "");
    let cnt = cleaned.chars().count();
    if cnt > max_chars {
        format!("{}…", cleaned.chars().take(max_chars).collect::<String>())
    } else {
        cleaned
    }
}

fn build_flow_turns(app: &AppRuntime) -> Vec<FlowTurnGroup> {
    let mut turns: Vec<FlowTurnGroup> = Vec::new();
    let mut cur_turn: usize = 0;
    let mut nodes: Vec<FlowCardNode> = Vec::new();
    let mut pending_tools: Vec<(String, String, String)> = Vec::new();
    let mut step_idx: usize = 0;
    let mut total_tools: usize = 0;
    let mut turn_status: &'static str = "done";

    let flush_tools_as_step = |nodes: &mut Vec<FlowCardNode>,
                               pending_tools: &mut Vec<(String, String, String)>,
                               cur_turn: usize,
                               step_idx: &mut usize| {
        if pending_tools.is_empty() {
            return;
        }
        *step_idx += 1;
        let count = pending_tools.len();
        let has_err = pending_tools.iter().any(|(_, _, st)| st == "error");
        let has_run = pending_tools.iter().any(|(_, _, st)| st == "running");
        let st = if has_run {
            "running"
        } else if has_err {
            "failed"
        } else {
            "done"
        };
        let first_title = pending_tools
            .first()
            .map(|(t, _, _)| t.clone())
            .unwrap_or_else(|| "工具调用".into());
        let title = if count == 1 {
            first_title
        } else {
            format!("{first_title} 等 {count} 项操作")
        };
        let summary = pending_tools
            .iter()
            .take(3)
            .map(|(t, s, _)| {
                if s.is_empty() {
                    t.clone()
                } else {
                    format!("{t} · {}", plain_snippet(s, 28))
                }
            })
            .collect::<Vec<_>>()
            .join(" / ");
        let detail = pending_tools
            .iter()
            .enumerate()
            .map(|(i, (t, s, st))| format!("{}. [{}] {} — {}", i + 1, st, t, s))
            .collect::<Vec<_>>()
            .join("\n");
        let tools_owned = std::mem::take(pending_tools);
        nodes.push(FlowCardNode {
            id: format!("t{cur_turn}-step-{}", *step_idx),
            kind: "step",
            kind_label: "AI 步骤",
            title,
            summary,
            status: st,
            tools: tools_owned,
            full_detail: detail,
        });
    };

    let finish_turn = |turns: &mut Vec<FlowTurnGroup>,
                       cur_turn: usize,
                       nodes: &mut Vec<FlowCardNode>,
                       pending_tools: &mut Vec<(String, String, String)>,
                       step_idx: &mut usize,
                       total_tools: &mut usize,
                       turn_status: &'static str| {
        flush_tools_as_step(nodes, pending_tools, cur_turn, step_idx);
        if nodes.is_empty() {
            return;
        }
        nodes.push(FlowCardNode {
            id: format!("t{cur_turn}-end"),
            kind: "end",
            kind_label: "结束",
            title: match turn_status {
                "running" => "进行中".into(),
                "failed" => "执行失败".into(),
                "interrupted" => "已中断".into(),
                _ => "本轮完成".into(),
            },
            summary: format!("{} 步 · {} 次工具", *step_idx, *total_tools),
            status: turn_status,
            tools: Vec::new(),
            full_detail: String::new(),
        });
        turns.push(FlowTurnGroup {
            turn: cur_turn,
            status: turn_status,
            steps_count: *step_idx,
            tools_count: *total_tools,
            nodes: std::mem::take(nodes),
        });
        *step_idx = 0;
        *total_tools = 0;
    };

    for blk in &app.transcript_blocks {
        match blk {
            TranscriptBlock::User {
                turn,
                text,
                interjection: false,
                ..
            } => {
                if cur_turn > 0 && !nodes.is_empty() {
                    finish_turn(
                        &mut turns,
                        cur_turn,
                        &mut nodes,
                        &mut pending_tools,
                        &mut step_idx,
                        &mut total_tools,
                        turn_status,
                    );
                }
                cur_turn = if *turn > 0 { *turn } else { turns.len() + 1 };
                turn_status = "done";
                nodes.push(FlowCardNode {
                    id: format!("t{cur_turn}-req"),
                    kind: "request",
                    kind_label: "用户请求",
                    title: plain_snippet(text, 44),
                    summary: plain_snippet(text, 90),
                    status: "done",
                    tools: Vec::new(),
                    full_detail: text.clone(),
                });
            }
            TranscriptBlock::Tool {
                meta, status, ..
            } => {
                if cur_turn == 0 {
                    cur_turn = 1;
                }
                total_tools += 1;
                pending_tools.push((
                    meta.title.clone(),
                    meta.summary.clone(),
                    status.clone(),
                ));
                if status == "running" {
                    turn_status = "running";
                }
            }
            TranscriptBlock::Subagent {
                title,
                status,
                summary,
                ..
            } => {
                if cur_turn == 0 {
                    cur_turn = 1;
                }
                total_tools += 1;
                pending_tools.push((
                    format!("子代理 · {title}"),
                    summary.clone(),
                    status.clone(),
                ));
            }
            TranscriptBlock::Assistant {
                seq,
                text,
                reasoning,
                streaming,
                ..
            } => {
                if cur_turn == 0 {
                    cur_turn = 1;
                }
                flush_tools_as_step(&mut nodes, &mut pending_tools, cur_turn, &mut step_idx);
                if *streaming {
                    turn_status = "running";
                }
                if !text.trim().is_empty() {
                    step_idx += 1;
                    nodes.push(FlowCardNode {
                        id: format!("t{cur_turn}-reply-{seq}"),
                        kind: "reply",
                        kind_label: "回复",
                        title: plain_snippet(text, 48),
                        summary: if !reasoning.trim().is_empty() {
                            format!("含思考过程 · {}", plain_snippet(text, 76))
                        } else {
                            plain_snippet(text, 92)
                        },
                        status: if *streaming { "running" } else { "done" },
                        tools: Vec::new(),
                        full_detail: text.clone(),
                    });
                }
            }
            TranscriptBlock::TurnError {
                message,
                interrupted,
                ..
            } => {
                turn_status = if *interrupted { "interrupted" } else { "failed" };
                flush_tools_as_step(&mut nodes, &mut pending_tools, cur_turn, &mut step_idx);
                nodes.push(FlowCardNode {
                    id: format!("t{cur_turn}-err"),
                    kind: "step",
                    kind_label: if *interrupted { "已中断" } else { "错误" },
                    title: plain_snippet(message, 46),
                    summary: plain_snippet(message, 90),
                    status: turn_status,
                    tools: Vec::new(),
                    full_detail: message.clone(),
                });
            }
            _ => {}
        }
    }

    if app.is_active_running() {
        turn_status = "running";
    }
    if cur_turn > 0 || !nodes.is_empty() || !pending_tools.is_empty() {
        if cur_turn == 0 {
            cur_turn = 1;
        }
        finish_turn(
            &mut turns,
            cur_turn,
            &mut nodes,
            &mut pending_tools,
            &mut step_idx,
            &mut total_tools,
            turn_status,
        );
    }

    turns
}

pub fn view_flow_canvas<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let ochre = rgba(p.ochre);

    let turns = build_flow_turns(app);
    let shown = app
        .flow
        .selected_turn
        .and_then(|t| turns.iter().find(|g| g.turn == t))
        .or_else(|| turns.last());

    // Top bar matching React `FlowView.tsx`
    let mut top_bar = row![
        text("流程图")
            .size(14.5)
            .font(bold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    if !turns.is_empty() {
        let mut picker = row![].spacing(4).align_y(Alignment::Center);
        for g in &turns {
            let active = shown.is_some_and(|s| s.turn == g.turn);
            let archive = app.flow.turn_statuses.iter().find(|item| item.turn == g.turn);
            let mut picker_label = row![text(format!("第 {} 轮", g.turn))]
                .spacing(5).align_y(Alignment::Center);
            if let Some(archive) = archive {
                let status_color = match archive.status.as_str() {
                    "applied" | "completed" => brand,
                    "failed" => coral,
                    "queued" | "summarizing" => ochre,
                    _ => ink4,
                };
                picker_label = picker_label.push(leaf_dot(5.0, status_color));
                let touched = archive.touched_nodes.len() + archive.touched_edges.len();
                if touched > 0 {
                    picker_label = picker_label.push(text(touched.to_string()).size(10.0).font(mono_font()).color(status_color));
                }
            }
            picker = picker.push(
                button(picker_label)
                    .padding([4, 10])
                    .style(flat_button(
                        if active { brand } else { p.bg_tint_solid },
                        p.bg_tint_hover,
                        if active { p.brand_ink } else { ink2 },
                        capsule_cut_radius(),
                    ))
                    .on_press(Message::SelectFlowTurn(Some(g.turn))),
            );
        }
        top_bar = top_bar.push(picker);
    }

    if let Some(g) = shown {
        let state_lbl = match g.status {
            "running" => "进行中",
            "failed" => "失败",
            "interrupted" => "已中断",
            _ => "完成",
        };
        let sum = if g.tools_count > 0 {
            format!("{state_lbl} · {} 步 · {} 次工具", g.steps_count, g.tools_count)
        } else {
            format!("{state_lbl} · {} 步", g.steps_count)
        };
        top_bar = top_bar.push(
            text(sum)
                .size(11.5)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
        if let Some(archivist) = app.flow.turn_statuses.iter().find(|item| item.turn == g.turn) {
            let status = match archivist.status.as_str() {
                "queued" | "summarizing" => "处理中",
                "completed" | "applied" => "已归档",
                "failed" => "归档失败",
                "skipped" => "无需归档",
                _ => "待归档",
            };
            top_bar = top_bar.push(
                text(format!("知识图谱：{status}"))
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(if archivist.status == "failed" { coral } else { ink3 }),
            );
            if (!archivist.touched_nodes.is_empty() || !archivist.touched_edges.is_empty())
                && let Some(task_id) = app.flow.task_id.clone()
            {
                top_bar = top_bar.push(
                    button(text("查看图谱").size(11.0).font(semibold_font()))
                        .padding([4, 9])
                        .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, capsule_cut_radius()))
                        .on_press(Message::OpenBlueprintTurn { task_id, turn: g.turn }),
                );
            }
        }
    }

    top_bar = top_bar.push(space::horizontal());

    if app.is_active_running() {
        top_bar = top_bar.push(
            container(
                row![
                    leaf_dot(6.0, brand),
                    text("运行中")
                        .size(11.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .padding([3, 9])
            .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
        );
    }

    let Some(turn_group) = shown else {
        return container(
            column![
                top_bar,
                container(
                    column![
                        ui_icon(UiIcon::Doc, 26.0, ink3),
                        text("当前会话暂无可展示的执行流程")
                            .size(13.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    ]
                    .spacing(10)
                    .align_x(Alignment::Center),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| flat_surface(p.bg_tint_panel, 20.0.into())),
            ]
            .spacing(12)
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::from([10, 22]))
        .into();
    };

    // Vertical Pure-Paper Flow Cards with clean vertical connectors
    let mut flow_col = column![]
        .spacing(0)
        .align_x(Alignment::Center)
        .width(Length::Fixed(520.0))
        .padding(Padding::from([20, 0]));

    let total_nodes = turn_group.nodes.len();
    for (idx, node) in turn_group.nodes.iter().enumerate() {
        let is_sel = app.flow.selected_frame_id.as_deref() == Some(node.id.as_str());
        let dot_c = match node.status {
            "running" => ochre,
            "failed" => coral,
            "interrupted" => ochre,
            _ => brand,
        };

        let card: Element<'a, Message> = if node.kind == "end" {
            let (bg, fg) = match node.status {
                "failed" => (p.coral_soft, coral),
                "running" | "interrupted" => (p.ochre_soft, ink1),
                _ => (p.brand_soft, brand_deep),
            };
            container(
                row![
                    leaf_dot(6.5, dot_c),
                    text(node.title.clone())
                        .size(12.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(fg),
                    text(format!("· {}", node.summary))
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(7)
                .align_y(Alignment::Center),
            )
            .padding([6, 16])
            .style(move |_| flat_surface(bg, 999.0.into()))
            .into()
        } else {
            let base_bg = if is_sel {
                p.brand_soft
            } else if node.kind == "request" {
                p.bg_user
            } else {
                p.bg_paper
            };
            let eyebrow_c = match node.kind {
                "request" => brand_deep,
                "reply" => brand_deep,
                _ => ink3,
            };
            let mut inner = column![
                row![
                    leaf_dot(6.5, dot_c),
                    text(node.kind_label)
                        .size(10.5)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(eyebrow_c),
                    space::horizontal(),
                    if !node.tools.is_empty() {
                        Element::from(
                            container(
                                text(format!("{} 次工具", node.tools.len()))
                                    .size(10.0)
                                    .font(mono_font())
                                    .color(brand_deep),
                            )
                            .padding([2, 7])
                            .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
                        )
                    } else {
                        space().into()
                    },
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                text(node.title.clone())
                    .size(13.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            ]
            .spacing(5)
            .width(Length::Fill);

            if !node.summary.is_empty()
                && node.summary != node.title
                && !node.summary.starts_with(node.title.trim_end_matches('…'))
            {
                inner = inner.push(
                    text(node.summary.clone())
                        .size(11.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                );
            }

            button(inner)
                .width(Length::Fill)
                .padding(Padding::from([12, 16]))
                .style(flat_button(base_bg, p.bg_tint_hover, ink1, 16.0.into()))
                .on_press(Message::SelectFlowFrame(Some(node.id.clone())))
                .into()
        };

        flow_col = flow_col.push(card);

        // Crisp vertical connector stem between cards
        if idx + 1 < total_nodes {
            flow_col = flow_col.push(
                column![
                    container(space())
                        .width(Length::Fixed(1.8))
                        .height(Length::Fixed(18.0))
                        .style(move |_| flat_surface(ink4, 999.0.into())),
                    ui_icon(UiIcon::ChevronDown, 11.0, ink4),
                ]
                .spacing(0)
                .align_x(Alignment::Center),
            );
        }
    }

    if let Some(archive) = app.flow.turn_statuses.iter().find(|item| item.turn == turn_group.turn) {
        let (label, color) = match archive.status.as_str() {
            "queued" | "summarizing" => ("图谱归档处理中", ochre),
            "applied" | "completed" => ("图谱已归档", brand),
            "failed" => ("图谱归档失败", coral),
            "skipped" => ("本轮无需更新图谱", ink3),
            _ => ("等待图谱归档", ink3),
        };
        let touched = archive.touched_nodes.len() + archive.touched_edges.len();
        let summary = plain_snippet(&archive.summary, 96);
        let mut result_row = row![
            leaf_dot(6.0, color),
            text(label).size(11.5).font(semibold_font()).color(color),
            text(format!("{} 节点 · {} 关系", archive.touched_nodes.len(), archive.touched_edges.len()))
                .size(10.5).color(ink3),
            space::horizontal(),
        ].spacing(7).align_y(Alignment::Center);
        if archive.status == "applied" && touched > 0 {
            if let Some(task_id) = app.flow.task_id.clone().or_else(|| app.active_task_id.clone()) {
                result_row = result_row.push(button(text("查看图谱").size(10.5).font(semibold_font()))
                    .padding([4, 8])
                    .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, capsule_cut_radius()))
                    .on_press(Message::OpenBlueprintTurn { task_id, turn: turn_group.turn }));
            }
        }
        let mut result_content = column![result_row].spacing(5).width(Length::Fill);
        if !summary.is_empty() {
            result_content = result_content.push(text(summary).size(10.5).shaping(text::Shaping::Advanced).color(ink3));
        }
        flow_col = flow_col.push(container(result_content).width(Length::Fill)
            .padding([9, 12]).style(move |_| flat_surface(p.bg_paper, 8.0.into())));
    }

    let stage = container(
        paper_scroll(
            container(flow_col)
                .width(Length::Fill)
                .align_x(Alignment::Center),
            p,
        )
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_panel, 18.0.into()));

    let selected_node = app
        .flow
        .selected_frame_id
        .as_deref()
        .and_then(|id| turn_group.nodes.iter().find(|n| n.id == id));

    let body_area: Element<'a, Message> = if let Some(sel) = selected_node {
        let mut dcol = column![
            row![
                text(sel.kind_label)
                    .size(11.5)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
                space::horizontal(),
                button(ui_icon(UiIcon::Close, 14.0, ink3))
                    .padding(3)
                    .style(ghost_button(ink3, ink1))
                    .on_press(Message::SelectFlowFrame(None)),
            ]
            .align_y(Alignment::Center),
            text(sel.title.clone())
                .size(14.0)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        ]
        .spacing(10);

        if !sel.tools.is_empty() {
            let mut tcol = column![].spacing(6);
            for (title, summary, st) in &sel.tools {
                let st_c = if st == "error" {
                    coral
                } else if st == "running" {
                    ochre
                } else {
                    brand
                };
                tcol = tcol.push(
                    container(
                        column![
                            row![
                                leaf_dot(6.0, st_c),
                                text(title.clone())
                                    .size(12.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink1),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center),
                            if !summary.is_empty() {
                                Element::from(
                                    text(summary.clone())
                                        .size(11.0)
                                        .font(mono_font())
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink3),
                                )
                            } else {
                                space().into()
                            },
                        ]
                        .spacing(3),
                    )
                    .padding(Padding::from([8, 10]))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into())),
                );
            }
            dcol = dcol.push(paper_scroll(tcol, p).height(Length::Fill));
        } else if !sel.full_detail.is_empty() {
            dcol = dcol.push(
                container(
                    paper_scroll(
                        text(sel.full_detail.chars().take(4000).collect::<String>())
                            .size(12.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                        p,
                    )
                    .height(Length::Fill),
                )
                .padding(12)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(move |_| flat_surface(p.bg_tint_solid, 12.0.into())),
            );
        }

        let drawer = container(dcol)
            .width(Length::Fixed(app.splits.flow_right_width))
            .height(Length::Fill)
            .padding(14)
            .style(move |_| flat_surface(p.bg_paper, 18.0.into()));

        row![
            stage,
            panel_resizer(app, ResizeSide::FlowRight, p),
            drawer,
        ]
        .spacing(2)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    } else {
        stage.into()
    };

    container(
        column![top_bar, body_area]
            .spacing(10)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(Padding {
        top: 6.0,
        right: 18.0,
        bottom: 14.0,
        left: 18.0,
    })
    .into()
}

// =========================================================================
