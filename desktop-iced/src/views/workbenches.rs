//! Built-in Engineering Workbenches in Pure-Paper Flat Poster Style:
//! 1. Blueprint Workbench (interactive Canvas + MiniMap + Inspector + Playbooks + Inbox)
//! 2. Git Workbench (Commit Graph Canvas + Working Tree Stage/Commit/Branch/Stash + Recursive Files)
//! 3. Daily Report Workbench (Monthly Calendar + History Load/Update + 3-Part Editor + Guide + Auth)

use crate::icons::{DockIcon, UiIcon, brand_mark, dock_icon, ui_icon};
use crate::kernel::{
    DiffLineKind, KgGraph, build_calendar_month_cells, compact_relative_time,
    compute_diff_render_lines, layout_git_graph, workspace_basename,
};
use crate::markdown_view::{MdBlock, parse_markdown_blocks};
use crate::state::*;
use crate::theme::*;
use crate::views::{bold_font, leaf_primary_btn, mono_font, semibold_font, ui_font};
use crate::widgets::leaf_dot;
use iced::mouse;
use iced::widget::canvas::{self, Canvas, Geometry, Path, Stroke};
use iced::widget::{button, column, container, row, space, text, text_editor, text_input};
use iced::{
    Alignment, Background, Border, Color, Element, Length, Padding, Point, Rectangle, Renderer,
    Size, Theme,
};

// =========================================================================
// PHASE 5 (T24–T29) · BLUEPRINT WORKBENCH (Aligned to `builtin_plugins/blueprint/page.tsx`)
// =========================================================================

struct BlueprintCanvas<'a> {
    graph: &'a KgGraph,
    selected_id: Option<&'a str>,
    zoom: f32,
    pan_x: f32,
    pan_y: f32,
    scope_query: &'a str,
    scope_namespace: &'a str,
    p: Palette,
}

#[derive(Default)]
struct BlueprintCanvasState {
    dragging_node: Option<(String, Point, f32, f32)>,
    panning: Option<(Point, f32, f32)>,
}

impl<'a> BlueprintCanvas<'a> {
    fn node_world_rect(&self, i: usize, n: &crate::kernel::KgNode) -> (f32, f32, f32, f32) {
        let wx = n.x.unwrap_or(36.0 + (i % 3) as f32 * 304.0);
        let wy = n.y.unwrap_or(36.0 + (i / 3) as f32 * 150.0);
        (wx, wy, 248.0, 108.0)
    }

    fn hit_test_node(&self, cursor_in_bounds: Point) -> Option<(String, f32, f32)> {
        let z = self.zoom.clamp(0.45, 2.0);
        let wx_cur = (cursor_in_bounds.x - self.pan_x) / z;
        let wy_cur = (cursor_in_bounds.y - self.pan_y) / z;
        for (i, n) in self.graph.nodes.iter().enumerate().rev() {
            let (nx, ny, nw, nh) = self.node_world_rect(i, n);
            if wx_cur >= nx && wx_cur <= nx + nw && wy_cur >= ny && wy_cur <= ny + nh {
                return Some((n.id.clone(), nx, ny));
            }
        }
        None
    }

    fn node_matches_scope(&self, n: &crate::kernel::KgNode) -> bool {
        let q = self.scope_query.trim().to_ascii_lowercase();
        let ns = self.scope_namespace.trim().to_ascii_lowercase();
        let ns_ok = ns.is_empty() || n.namespace.to_ascii_lowercase().contains(&ns);
        let q_ok = q.is_empty()
            || n.name.to_ascii_lowercase().contains(&q)
            || n.id.to_ascii_lowercase().contains(&q)
            || n.namespace.to_ascii_lowercase().contains(&q)
            || n.anchors.iter().any(|a| a.to_ascii_lowercase().contains(&q));
        ns_ok && q_ok
    }
}

impl<'a> canvas::Program<Message> for BlueprintCanvas<'a> {
    type State = BlueprintCanvasState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let z = self.zoom.clamp(0.45, 2.0);
        match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let pos = cursor.position_in(bounds)?;
                if let Some((nid, orig_x, orig_y)) = self.hit_test_node(pos) {
                    state.dragging_node = Some((nid.clone(), pos, orig_x, orig_y));
                    state.panning = None;
                    return Some(
                        canvas::Action::publish(Message::SelectBlueprintNode(Some(nid)))
                            .and_capture(),
                    );
                } else {
                    state.panning = Some((pos, self.pan_x, self.pan_y));
                    state.dragging_node = None;
                    return Some(canvas::Action::capture());
                }
            }
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Middle)) => {
                let pos = cursor.position_in(bounds)?;
                state.panning = Some((pos, self.pan_x, self.pan_y));
                state.dragging_node = None;
                return Some(canvas::Action::capture());
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let pos = cursor.position_in(bounds)?;
                if let Some((ref nid, start, orig_x, orig_y)) = state.dragging_node {
                    let dx = (pos.x - start.x) / z;
                    let dy = (pos.y - start.y) / z;
                    return Some(
                        canvas::Action::publish(Message::BlueprintMoveNode {
                            id: nid.clone(),
                            x: (orig_x + dx).max(8.0),
                            y: (orig_y + dy).max(8.0),
                        })
                        .and_capture(),
                    );
                }
                if let Some((start, orig_px, orig_py)) = state.panning {
                    let dx = pos.x - start.x;
                    let dy = pos.y - start.y;
                    return Some(
                        canvas::Action::publish(Message::BlueprintPan(
                            orig_px + dx,
                            orig_py + dy,
                        ))
                        .and_capture(),
                    );
                }
            }
            canvas::Event::Mouse(
                mouse::Event::ButtonReleased(mouse::Button::Left)
                | mouse::Event::ButtonReleased(mouse::Button::Middle),
            ) => {
                let was_node_drag = state.dragging_node.take().is_some();
                let was_pan = state.panning.take().is_some();
                if was_node_drag {
                    return Some(
                        canvas::Action::publish(Message::BlueprintCommitLayout).and_capture(),
                    );
                }
                if was_pan {
                    return Some(canvas::Action::capture());
                }
            }
            canvas::Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                if cursor.position_in(bounds).is_some() {
                    let dy = match delta {
                        mouse::ScrollDelta::Lines { y, .. } => *y * 0.10,
                        mouse::ScrollDelta::Pixels { y, .. } => *y * 0.002,
                    };
                    if dy.abs() > 0.001 {
                        let next_z = (self.zoom + dy).clamp(0.45, 2.0);
                        return Some(
                            canvas::Action::publish(Message::BlueprintZoom(next_z)).and_capture(),
                        );
                    }
                }
            }
            _ => {}
        }
        None
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.dragging_node.is_some() || state.panning.is_some() {
            return mouse::Interaction::Grabbing;
        }
        if let Some(pos) = cursor.position_in(bounds) {
            if self.hit_test_node(pos).is_some() {
                return mouse::Interaction::Pointer;
            }
            return mouse::Interaction::Grab;
        }
        mouse::Interaction::None
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let z = self.zoom.clamp(0.45, 2.0);
        let nw = 248.0 * z;
        let nh = 108.0 * z;

        let mut coords: std::collections::HashMap<&str, (f32, f32)> =
            std::collections::HashMap::new();
        for (i, n) in self.graph.nodes.iter().enumerate() {
            let (wx, wy, _, _) = self.node_world_rect(i, n);
            let sx = self.pan_x + wx * z;
            let sy = self.pan_y + wy * z;
            coords.insert(n.id.as_str(), (sx, sy));
        }

        // Smooth semantic Bezier edges with relation colors & labels
        for e in &self.graph.edges {
            if let (Some(&(sx, sy)), Some(&(tx, ty))) = (
                coords.get(e.source_entity.as_str()),
                coords.get(e.target_entity.as_str()),
            ) {
                let connected = self.selected_id.is_some_and(|sid| {
                    sid == e.source_entity.as_str() || sid == e.target_entity.as_str()
                });
                let base_alpha = if self.selected_id.is_none() || connected {
                    0.84
                } else {
                    0.22
                };
                let edge_color = match e.relation.to_ascii_lowercase().as_str() {
                    "extends" => Color::from_rgba8(0x6D, 0x5A, 0xCD, base_alpha),
                    "guards" | "must_sync" => Color::from_rgba8(
                        self.p.coral[0],
                        self.p.coral[1],
                        self.p.coral[2],
                        base_alpha,
                    ),
                    "composes" => Color::from_rgba8(0x0E, 0x8A, 0x9C, base_alpha),
                    _ => Color::from_rgba8(
                        self.p.brand[0],
                        self.p.brand[1],
                        self.p.brand[2],
                        base_alpha,
                    ),
                };

                let vertical_flow = (tx - sx).abs() < nw * 0.7 && (ty - sy).abs() > nh * 0.8;
                let (p0, p1, c1, c2) = if vertical_flow {
                    let top_to_bottom = ty >= sy;
                    let p0 = if top_to_bottom {
                        Point::new(sx + nw * 0.5, sy + nh)
                    } else {
                        Point::new(sx + nw * 0.5, sy)
                    };
                    let p1 = if top_to_bottom {
                        Point::new(tx + nw * 0.5, ty)
                    } else {
                        Point::new(tx + nw * 0.5, ty + nh)
                    };
                    let dy = ((p1.y - p0.y).abs() * 0.45).max(28.0 * z);
                    let dir = if top_to_bottom { 1.0 } else { -1.0 };
                    (p0, p1, Point::new(p0.x, p0.y + dy * dir), Point::new(p1.x, p1.y - dy * dir))
                } else {
                    let left_to_right = tx >= sx;
                    let p0 = if left_to_right {
                        Point::new(sx + nw, sy + nh * 0.5)
                    } else {
                        Point::new(sx, sy + nh * 0.5)
                    };
                    let p1 = if left_to_right {
                        Point::new(tx, ty + nh * 0.5)
                    } else {
                        Point::new(tx + nw, ty + nh * 0.5)
                    };
                    let dx = ((p1.x - p0.x).abs() * 0.45).max(38.0 * z);
                    let dir = if left_to_right { 1.0 } else { -1.0 };
                    (p0, p1, Point::new(p0.x + dx * dir, p0.y), Point::new(p1.x - dx * dir, p1.y))
                };
                let curve = Path::new(|b| {
                    b.move_to(p0);
                    b.bezier_curve_to(c1, c2, p1);
                });
                frame.stroke(
                    &curve,
                    Stroke::default()
                        .with_width(if connected { 2.3 } else { 1.6 })
                        .with_color(edge_color),
                );

                // Endpoint dots
                frame.fill(&Path::circle(p0, 3.0 * z), edge_color);
                frame.fill(&Path::circle(p1, 3.3 * z), edge_color);

                // Midpoint relation label
                let rel_label = if !e.label.trim().is_empty() {
                    e.label.as_str()
                } else {
                    e.relation.as_str()
                };
                if !rel_label.is_empty() && z >= 0.65 {
                    let mid_x = (p0.x + p1.x) * 0.5 - 26.0 * z;
                    let mid_y = (p0.y + p1.y) * 0.5 - 10.0 * z;
                    frame.fill(
                        &Path::rounded_rectangle(
                            Point::new(mid_x - 4.0 * z, mid_y - 2.0 * z),
                            Size::new((rel_label.chars().count().min(12) as f32 * 6.5 + 12.0) * z, 16.0 * z),
                            (6.0 * z).into(),
                        ),
                        self.p.bg_paper,
                    );
                    frame.fill_text(canvas::Text {
                        content: rel_label.chars().take(12).collect(),
                        position: Point::new(mid_x + 2.0 * z, mid_y + 1.0 * z),
                        color: edge_color,
                        size: (9.5 * z).into(),
                        ..canvas::Text::default()
                    });
                }
            }
        }

        // Pure-Paper flat UE-style class / entity cards
        for n in &self.graph.nodes {
            if let Some(&(x, y)) = coords.get(n.id.as_str()) {
                let sel = self.selected_id == Some(n.id.as_str());
                let in_scope = self.node_matches_scope(n);
                let is_js = n.source_kind == "js";
                let bg = if sel {
                    self.p.brand_soft
                } else if !in_scope {
                    self.p.bg_tint_solid
                } else {
                    self.p.bg_paper
                };
                let card = Path::rounded_rectangle(
                    Point::new(x, y),
                    Size::new(nw, nh),
                    (14.0 * z).into(),
                );
                frame.fill(&card, bg);

                // Subtle selected outline
                if sel {
                    frame.stroke(
                        &card,
                        Stroke::default()
                            .with_width(1.6)
                            .with_color(rgba(self.p.brand)),
                    );
                }

                // Left botanical accent bar inside card
                let accent_c = if !in_scope {
                    rgba(self.p.ink_4)
                } else if !n.rules.is_empty() {
                    rgba(self.p.ochre)
                } else if is_js {
                    rgba(self.p.brand)
                } else {
                    rgba(self.p.ink_3)
                };
                let accent = Path::rounded_rectangle(
                    Point::new(x + 7.0 * z, y + 12.0 * z),
                    Size::new(3.5 * z, nh - 24.0 * z),
                    (2.0 * z).into(),
                );
                frame.fill(&accent, accent_c);

                // Row 1: Class / Entity title + JS badge
                let name_short: String = n.name.chars().take(18).collect();
                frame.fill_text(canvas::Text {
                    content: name_short,
                    position: Point::new(x + 18.0 * z, y + 10.0 * z),
                    color: if in_scope { rgba(self.p.ink_1) } else { rgba(self.p.ink_3) },
                    size: (12.8 * z).into(),
                    font: semibold_font(),
                    ..canvas::Text::default()
                });
                if is_js {
                    let bx = x + nw - 34.0 * z;
                    let by = y + 9.0 * z;
                    frame.fill(
                        &Path::rounded_rectangle(
                            Point::new(bx, by),
                            Size::new(24.0 * z, 15.0 * z),
                            (5.0 * z).into(),
                        ),
                        if sel { self.p.bg_paper } else { self.p.brand_soft },
                    );
                    frame.fill_text(canvas::Text {
                        content: "JS".into(),
                        position: Point::new(bx + 5.5 * z, by + 2.0 * z),
                        color: rgba(self.p.brand_deep),
                        size: (9.2 * z).into(),
                        font: mono_font(),
                        ..canvas::Text::default()
                    });
                }

                // Row 2: namespace + optional extends
                let clip_text = |s: &str, max_chars: usize| -> String {
                    if s.chars().count() <= max_chars {
                        s.to_owned()
                    } else {
                        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
                        out.push('…');
                        out
                    }
                };
                let ns_line = match n.extends.as_deref().filter(|s| !s.is_empty()) {
                    Some(ext) => format!("{}  ◆ {}", n.namespace, ext),
                    None => n.namespace.clone(),
                };
                frame.fill_text(canvas::Text {
                    content: clip_text(&ns_line, 32),
                    position: Point::new(x + 18.0 * z, y + 31.0 * z),
                    color: if n.extends.is_some() {
                        rgba(self.p.brand_deep)
                    } else {
                        rgba(self.p.ink_3)
                    },
                    size: (9.8 * z).into(),
                    font: mono_font(),
                    ..canvas::Text::default()
                });

                // Row 3: Class internals preview (properties / methods) or summary
                let detail_line = if !n.properties.is_empty() || !n.ports.is_empty() {
                    let mut parts: Vec<String> = Vec::new();
                    for prop in n.properties.iter().take(1) {
                        if let Some(cref) = prop.class_ref.as_deref() {
                            parts.push(format!("{}:{}", prop.name, cref));
                        } else {
                            parts.push(prop.name.clone());
                        }
                    }
                    for pt in n.ports.iter().take(1) {
                        parts.push(format!("{}()", pt.name));
                    }
                    parts.join(" · ")
                } else {
                    n.summary.clone()
                };
                if !detail_line.is_empty() {
                    frame.fill_text(canvas::Text {
                        content: clip_text(&detail_line, 30),
                        position: Point::new(x + 18.0 * z, y + 52.0 * z),
                        color: rgba(self.p.ink_2),
                        size: (10.0 * z).into(),
                        font: mono_font(),
                        ..canvas::Text::default()
                    });
                }

                // Row 4: Bottom meta pill strip
                let mut meta_parts = vec![format!("{} 锚点", n.anchors.len())];
                if !n.ports.is_empty() {
                    meta_parts.push(format!("{} 方法", n.ports.len()));
                }
                if !n.rules.is_empty() {
                    meta_parts.push(format!("{} 红线", n.rules.len()));
                }
                frame.fill_text(canvas::Text {
                    content: meta_parts.join(" · "),
                    position: Point::new(x + 18.0 * z, y + 81.0 * z),
                    color: if sel {
                        rgba(self.p.brand_deep)
                    } else if !n.rules.is_empty() {
                        rgba(self.p.ochre)
                    } else {
                        rgba(self.p.ink_3)
                    },
                    size: (9.8 * z).into(),
                    ..canvas::Text::default()
                });
            }
        }

        // Minimal flat MiniMap in bottom-right corner (auto-scaled to world extent)
        if !self.graph.nodes.is_empty() && bounds.width > 240.0 && bounds.height > 160.0 {
            let mw = 126.0;
            let mh = 76.0;
            let mx = bounds.width - mw - 14.0;
            let my = bounds.height - mh - 14.0;
            frame.fill(
                &Path::rounded_rectangle(Point::new(mx, my), Size::new(mw, mh), 10.0.into()),
                self.p.bg_paper,
            );
            let max_wx = self
                .graph
                .nodes
                .iter()
                .enumerate()
                .map(|(i, n)| self.node_world_rect(i, n).0 + 232.0)
                .fold(960.0_f32, f32::max);
            let max_wy = self
                .graph
                .nodes
                .iter()
                .enumerate()
                .map(|(i, n)| self.node_world_rect(i, n).1 + 106.0)
                .fold(560.0_f32, f32::max);
            for (i, n) in self.graph.nodes.iter().enumerate() {
                let (wx, wy, _, _) = self.node_world_rect(i, n);
                let nx = mx + 8.0 + (wx / max_wx).clamp(0.0, 1.0) * (mw - 26.0);
                let ny = my + 8.0 + (wy / max_wy).clamp(0.0, 1.0) * (mh - 20.0);
                let is_sel = self.selected_id == Some(n.id.as_str());
                frame.fill(
                    &Path::rounded_rectangle(Point::new(nx, ny), Size::new(11.0, 6.0), 2.0.into()),
                    if is_sel {
                        rgba(self.p.brand_deep)
                    } else {
                        rgba(self.p.brand)
                    },
                );
            }
        }

        vec![frame.into_geometry()]
    }
}

pub fn view_blueprint<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let tab = app.blueprint.tab.unwrap_or(BlueprintTab::Canvas);
    let ws = app.active_workspace();
    let ws_name = if ws.trim().is_empty() {
        "未选择工作区".to_string()
    } else {
        workspace_basename(&ws)
    };

    let playbooks_count = app
        .blueprint
        .summary
        .as_ref()
        .map(|s| s.playbooks.len())
        .unwrap_or(0);
    let inbox_count = app
        .blueprint
        .summary
        .as_ref()
        .map(|s| s.inbox.len())
        .unwrap_or(0);
    let pending_inbox_count = app
        .blueprint
        .summary
        .as_ref()
        .map(|s| s.inbox.iter().filter(|i| i.status == "pending").count())
        .unwrap_or(0);
    let graphs_count = app
        .blueprint
        .summary
        .as_ref()
        .map(|s| s.graphs.len())
        .unwrap_or(0);
    let kg_nodes_count = app
        .blueprint
        .kg
        .as_ref()
        .map(|k| k.kg.nodes.len())
        .unwrap_or(0);
    let modules_count = app
        .blueprint
        .kg
        .as_ref()
        .map(|k| k.modules.len())
        .unwrap_or(0);

    // 1. Left Blueprint Navigation Rail (aligned to React `blueprint/page.tsx` KG + JS Modules + Graphs + Playbooks + Inbox)
    let mut rail_col = column![].spacing(14);

    // Opened Projects section
    if !app.projects.is_empty() {
        let mut pcol = column![
            row![
                text("已打开项目")
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
                space::horizontal(),
                container(
                    text(app.projects.len().to_string())
                        .size(10.0)
                        .font(mono_font())
                        .color(ink3),
                )
                .padding([1, 6])
                .style(move |_| flat_surface(p.bg_paper, 999.0.into())),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(4);

        for prj in &app.projects {
            let active = prj.path == ws;
            let name = if prj.title.trim().is_empty() {
                workspace_basename(&prj.path)
            } else {
                prj.title.clone()
            };
            pcol = pcol.push(
                button(
                    row![
                        ui_icon(UiIcon::Folder, 13.5, if active { brand } else { ink3 }),
                        text(name)
                            .size(12.0)
                            .font(if active { semibold_font() } else { ui_font() })
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(if active { ink1 } else { ink2 }),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
                )
                .width(Length::Fill)
                .padding([6, 9])
                .style(flat_button(
                    if active { p.bg_paper } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink1,
                    9.0.into(),
                ))
                .on_press(Message::SelectWorkspace(Some(prj.path.clone()))),
            );
        }
        rail_col = rail_col.push(pcol);
    }

    // Unified Knowledge Graph & Namespaces section
    {
        let kg_all_active = tab == BlueprintTab::Canvas
            && app.blueprint.view_kg_mode
            && app.blueprint.active_namespace.is_empty();
        let mut kg_col = column![
            row![
                text("知识图谱")
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
                space::horizontal(),
                container(
                    text(kg_nodes_count.to_string())
                        .size(10.0)
                        .font(mono_font())
                        .color(if kg_all_active { brand_deep } else { ink3 }),
                )
                .padding([1, 6])
                .style(move |_| {
                    flat_surface(
                        if kg_all_active { p.brand_soft } else { p.bg_paper },
                        999.0.into(),
                    )
                }),
            ]
            .align_y(Alignment::Center),
            button(
                row![
                    leaf_dot(6.5, if kg_all_active { brand } else { rgba(p.ink_4) }),
                    text("全部类与实体")
                        .size(12.0)
                        .font(if kg_all_active { semibold_font() } else { ui_font() })
                        .shaping(text::Shaping::Advanced)
                        .color(if kg_all_active { ink1 } else { ink2 }),
                ]
                .spacing(7)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .width(Length::Fill)
            .padding([6, 9])
            .style(flat_button(
                if kg_all_active { p.bg_paper } else { Color::TRANSPARENT },
                p.bg_tint_hover,
                ink1,
                9.0.into(),
            ))
            .on_press(Message::BlueprintSelectKg(String::new())),
        ]
        .spacing(4);

        if let Some(kg) = &app.blueprint.kg {
            for ns in &kg.kg.namespaces {
                let ns_active = tab == BlueprintTab::Canvas
                    && app.blueprint.view_kg_mode
                    && app.blueprint.active_namespace == *ns;
                let ns_count = kg
                    .kg
                    .nodes
                    .iter()
                    .filter(|n| n.namespace == *ns)
                    .count();
                kg_col = kg_col.push(
                    button(
                        row![
                            text("›")
                                .size(11.0)
                                .color(if ns_active { brand_deep } else { ink3 }),
                            text(ns.clone())
                                .size(11.4)
                                .font(mono_font())
                                .wrapping(text::Wrapping::None)
                                .color(if ns_active { ink1 } else { ink2 })
                                .width(Length::Fill),
                            text(ns_count.to_string())
                                .size(10.0)
                                .font(mono_font())
                                .color(ink3),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                    )
                    .width(Length::Fill)
                    .padding([4, 9])
                    .style(flat_button(
                        if ns_active { p.brand_soft } else { Color::TRANSPARENT },
                        p.bg_tint_hover,
                        ink1,
                        8.0.into(),
                    ))
                    .on_press(Message::BlueprintSelectKg(ns.clone())),
                );
            }
        }
        rail_col = rail_col.push(kg_col);
    }

    // Executable JS Blueprint Modules section
    {
        let mut mcol = column![
            row![
                text("可执行 JS 模块")
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
                space::horizontal(),
                container(
                    text(modules_count.to_string())
                        .size(10.0)
                        .font(mono_font())
                        .color(ink3),
                )
                .padding([1, 6])
                .style(move |_| flat_surface(p.bg_paper, 999.0.into())),
                button(ui_icon(UiIcon::Plus, 12.5, brand_deep))
                    .padding([2, 4])
                    .style(ghost_button(brand_deep, ink1))
                    .on_press(Message::BlueprintOpenModule(None)),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        ]
        .spacing(4);

        if let Some(kg) = &app.blueprint.kg {
            if kg.modules.is_empty() {
                mcol = mcol.push(
                    text("暂无 JS 类模块（点击 + 新建）")
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                );
            } else {
                for m in &kg.modules {
                    let active = tab == BlueprintTab::Modules
                        && app.blueprint.selected_module_ns.as_deref() == Some(m.namespace.as_str());
                    mcol = mcol.push(
                        button(
                            row![
                                container(
                                    text("JS")
                                        .size(9.0)
                                        .font(mono_font())
                                        .color(brand_deep),
                                )
                                .padding([1, 4])
                                .style(move |_| flat_surface(p.brand_soft, 4.0.into())),
                                text(m.namespace.clone())
                                    .size(11.4)
                                    .font(mono_font())
                                    .wrapping(text::Wrapping::None)
                                    .color(if active { ink1 } else { ink2 })
                                    .width(Length::Fill),
                                text(format!("{} 类", m.class_names.len()))
                                    .size(9.8)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                            ]
                            .spacing(5)
                            .align_y(Alignment::Center)
                            .width(Length::Fill),
                        )
                        .width(Length::Fill)
                        .padding([5, 8])
                        .style(flat_button(
                            if active { p.bg_paper } else { Color::TRANSPARENT },
                            p.bg_tint_hover,
                            ink1,
                            8.0.into(),
                        ))
                        .on_press(Message::BlueprintOpenModule(Some(m.namespace.clone()))),
                    );
                }
            }
        }
        rail_col = rail_col.push(mcol);
    }

    // Legacy custom Graphs section
    let mut gcol = column![
        row![
            text("自定义画布")
                .size(11.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            space::horizontal(),
            container(
                text(graphs_count.to_string())
                    .size(10.0)
                    .font(mono_font())
                    .color(ink3),
            )
            .padding([1, 6])
            .style(move |_| flat_surface(p.bg_paper, 999.0.into())),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(4);

    if let Some(summary) = &app.blueprint.summary {
        if summary.graphs.is_empty() {
            gcol = gcol.push(
                text("尚未构建画布")
                    .size(11.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            );
        } else {
            for (gid, gtitle) in &summary.graphs {
                let active = tab == BlueprintTab::Canvas
                    && !app.blueprint.view_kg_mode
                    && app.blueprint.active_graph_id == *gid;
                gcol = gcol.push(
                    button(
                        row![
                            leaf_dot(6.0, if active { brand } else { rgba(p.ink_4) }),
                            text(gtitle.clone())
                                .size(12.0)
                                .font(if active { semibold_font() } else { ui_font() })
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(if active { ink1 } else { ink2 }),
                        ]
                        .spacing(7)
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                    )
                    .width(Length::Fill)
                    .padding([6, 9])
                    .style(flat_button(
                        if active { p.bg_paper } else { Color::TRANSPARENT },
                        p.bg_tint_hover,
                        ink1,
                        9.0.into(),
                    ))
                    .on_press(Message::SelectBlueprintGraph(gid.clone())),
                );
            }
        }
    }

    // Inline create graph input inside rail
    gcol = gcol.push(
        container(
            row![
                text_input("新建画布名称…", &app.blueprint.new_graph_title)
                    .on_input(Message::BlueprintNewGraphTitleChanged)
                    .on_submit(Message::BlueprintCreateGraph)
                    .size(11.5)
                    .padding([3, 0])
                    .style(borderless_input(p)),
                button(ui_icon(UiIcon::Plus, 13.0, brand_deep))
                    .padding([2, 4])
                    .style(ghost_button(brand_deep, ink1))
                    .on_press(Message::BlueprintCreateGraph),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding([4, 9])
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_paper, 9.0.into())),
    );
    rail_col = rail_col.push(gcol);

    // Shortcuts to Playbooks & Observer Inbox
    let nav_shortcut = |target: BlueprintTab, label: &'static str, count: usize, highlight: bool| {
        let active = tab == target;
        button(
            row![
                text(label)
                    .size(12.0)
                    .font(if active { semibold_font() } else { ui_font() })
                    .shaping(text::Shaping::Advanced)
                    .color(if active { ink1 } else { ink2 }),
                space::horizontal(),
                container(
                    text(count.to_string())
                        .size(10.0)
                        .font(mono_font())
                        .color(if highlight {
                            rgba(p.ochre)
                        } else if active {
                            brand_deep
                        } else {
                            ink3
                        }),
                )
                .padding([1, 6])
                .style(move |_| {
                    flat_surface(
                        if highlight {
                            p.ochre_soft
                        } else if active {
                            p.brand_soft
                        } else {
                            p.bg_paper
                        },
                        999.0.into(),
                    )
                }),
            ]
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .padding([7, 10])
        .style(flat_button(
            if active { p.bg_paper } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink1,
            9.0.into(),
        ))
        .on_press(Message::SelectBlueprintTab(target))
    };

    rail_col = rail_col.push(
        column![
            nav_shortcut(BlueprintTab::Playbooks, "最短路径 Playbook", playbooks_count, false),
            nav_shortcut(
                BlueprintTab::Inbox,
                "观察者呈报",
                inbox_count,
                pending_inbox_count > 0,
            ),
        ]
        .spacing(4),
    );

    let left_rail = container(
        column![
            container(
                row![
                    dock_icon(DockIcon::Workbench, 16.0, brand),
                    text("架构蓝图")
                        .size(14.0)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .height(Length::Fixed(52.0))
            .align_y(Alignment::Center),
            paper_scroll(rail_col, p).height(Length::Fill),
        ]
        .spacing(4)
        .height(Length::Fill),
    )
    .width(Length::Fixed(242.0))
    .height(Length::Fill)
    .padding(Padding {
        top: 0.0,
        right: 12.0,
        bottom: 14.0,
        left: 14.0,
    })
    .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()));

    // 2. Right Top 52px Header (matching CodexHeader & GitHeader)
    let seg_btn = |target: BlueprintTab, label: &'static str| {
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
        .on_press(Message::SelectBlueprintTab(target))
    };

    let mode_switch = container(
        row![
            seg_btn(BlueprintTab::Canvas, "知识图谱"),
            seg_btn(BlueprintTab::Modules, "JS 模块"),
            seg_btn(BlueprintTab::Playbooks, "最短路径"),
            seg_btn(BlueprintTab::Inbox, "观察者呈报"),
        ]
        .spacing(2),
    )
    .padding(3)
    .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into()));

    let top_header = container(
        row![
            row![
                ui_icon(UiIcon::Folder, 14.5, brand_deep),
                text(ws_name)
                    .size(13.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            ]
            .spacing(7)
            .align_y(Alignment::Center),
            mode_switch,
            space::horizontal(),
            button(
                text("自动排版")
                    .size(11.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([5, 11])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
            .on_press(Message::BlueprintAutoLayout),
            button(
                text("校验蓝图")
                    .size(11.5)
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([5, 11])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
            .on_press(Message::BlueprintVerify),
            button(
                row![
                    ui_icon(
                        UiIcon::Chat,
                        12.5,
                        if app.blueprint.agent.open {
                            p.brand_ink
                        } else {
                            brand_deep
                        },
                    ),
                    text("蓝图助手")
                        .size(11.5)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(if app.blueprint.agent.open {
                            p.brand_ink
                        } else {
                            brand_deep
                        }),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .padding([5, 12])
            .style(flat_button(
                if app.blueprint.agent.open {
                    brand
                } else {
                    p.brand_soft
                },
                if app.blueprint.agent.open {
                    brand_deep
                } else {
                    p.bg_tint_hover
                },
                if app.blueprint.agent.open {
                    p.brand_ink
                } else {
                    brand_deep
                },
                capsule_cut_radius(),
            ))
            .on_press(Message::BlueprintToggleAgentDock),
            leaf_primary_btn("刷新", p, Message::LoadBlueprint),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .height(Length::Fixed(52.0))
    .width(Length::Fill)
    .padding(Padding::from([0, 18]))
    .align_y(Alignment::Center);

    // 3. Main Content Body per Tab
    let body: Element<'a, Message> = match tab {
        BlueprintTab::Canvas => {
            if let Some(kg) = app.blueprint.kg.as_ref().filter(|k| !k.kg.nodes.is_empty()) {
                let zoom_bar = row![
                    text(format!(
                        "{} 个实体 · {} 条关系 · 拖拽节点或空白平移 · 滚轮缩放",
                        kg.kg.nodes.len(),
                        kg.kg.edges.len()
                    ))
                    .size(11.2)
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
                    space::horizontal(),
                    button(
                        text("重置视角")
                            .size(11.0)
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                    )
                    .padding([3, 9])
                    .style(flat_button(
                        p.bg_tint_solid,
                        p.bg_tint_hover,
                        ink1,
                        capsule_cut_radius(),
                    ))
                    .on_press(Message::BlueprintResetView),
                    button(text("−").size(13.0).color(ink2))
                        .padding([3, 9])
                        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
                        .on_press(Message::BlueprintZoom((app.blueprint.zoom - 0.15).max(0.45))),
                    text(format!("{:.0}%", app.blueprint.zoom * 100.0))
                        .size(11.0)
                        .font(mono_font())
                        .color(ink3),
                    button(text("+").size(13.0).color(ink2))
                        .padding([3, 9])
                        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
                        .on_press(Message::BlueprintZoom((app.blueprint.zoom + 0.15).min(2.0))),
                ]
                .spacing(6)
                .align_y(Alignment::Center);

                let right_drawer: Element<'a, Message> = if app.blueprint.agent.open {
                    view_blueprint_agent_dock(app, p)
                } else {
                    view_blueprint_inspector_drawer(app, kg, p)
                };

                let mut canvas_col = column![zoom_bar].spacing(8).height(Length::Fill);

                if !kg.module_errors.is_empty() {
                    canvas_col = canvas_col.push(
                        container(
                            row![
                                text(format!(
                                    "JS 模块解析错误 ({}): {}",
                                    kg.module_errors.len(),
                                    kg.module_errors.first().cloned().unwrap_or_default()
                                ))
                                .size(11.2)
                                .font(mono_font())
                                .shaping(text::Shaping::Advanced)
                                .color(coral)
                                .width(Length::Fill),
                            ]
                            .align_y(Alignment::Center),
                        )
                        .padding([7, 12])
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.coral_soft, 10.0.into())),
                    );
                }

                if let Some(pair) = kg.kg.similar_pairs.first() {
                    let merge_prompt = format!(
                        "知识图谱检测到相似类 {} 与 {}（原因：{}），请检查是否需要合并或抽取基类，并更新对应 JS 蓝图模块。",
                        pair.a, pair.b, pair.reason
                    );
                    canvas_col = canvas_col.push(
                        container(
                            row![
                                text(format!(
                                    "相似类提示 ({})：{} ↔ {} · {}",
                                    kg.kg.similar_pairs.len(),
                                    pair.a,
                                    pair.b,
                                    pair.reason
                                ))
                                .size(11.2)
                                .shaping(text::Shaping::Advanced)
                                .color(rgba(p.ochre))
                                .width(Length::Fill),
                                button(
                                    text("交由助手复核 ↗")
                                        .size(10.8)
                                        .font(semibold_font())
                                        .wrapping(text::Wrapping::None)
                                        .shaping(text::Shaping::Advanced)
                                        .color(rgba(p.ochre)),
                                )
                                .padding([3, 9])
                                .style(flat_button(
                                    p.bg_paper,
                                    p.bg_tint_hover,
                                    ink1,
                                    capsule_cut_radius(),
                                ))
                                .on_press(Message::BlueprintAgentSend(Some(merge_prompt))),
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center),
                        )
                        .padding([6, 12])
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.ochre_soft, 10.0.into())),
                    );
                }

                canvas_col = canvas_col.push(
                    row![
                        container(
                            Canvas::new(BlueprintCanvas {
                                graph: &kg.kg,
                                selected_id: app.blueprint.selected_node_id.as_deref(),
                                zoom: app.blueprint.zoom,
                                pan_x: app.blueprint.pan_x,
                                pan_y: app.blueprint.pan_y,
                                scope_query: &app.blueprint.scope_query,
                                scope_namespace: &app.blueprint.scope_namespace,
                                p,
                            })
                            .width(Length::Fill)
                            .height(Length::Fill),
                        )
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into())),
                        right_drawer,
                    ]
                    .spacing(12)
                    .height(Length::Fill),
                );
                canvas_col.into()
            } else {
                // Exact React `blueprint/page.tsx` Empty Hero
                container(
                    column![
                        container(dock_icon(DockIcon::Workbench, 32.0, brand))
                            .width(Length::Fixed(60.0))
                            .height(Length::Fixed(60.0))
                            .align_x(Alignment::Center)
                            .align_y(Alignment::Center)
                            .style(move |_| flat_surface(p.brand_soft, leaf_stamp_radius())),
                        text(if app.blueprint.loading {
                            "正在加载架构蓝图…"
                        } else {
                            "尚未构建当前项目的架构蓝图"
                        })
                        .size(17.5)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                        text("架构蓝图会沉淀项目的可执行 JS 类模型、调用链、红线约束与最短路径，替代零散的项目备注与记忆。")
                            .size(12.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                        row![
                            leaf_primary_btn(
                                "启动全项目蓝图分析 ↗",
                                p,
                                Message::BlueprintAgentSend(Some(
                                    "对当前项目执行全项目架构蓝图分析。".into()
                                )),
                            ),
                            button(
                                text("新建 JS 类模块")
                                    .size(12.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(brand_deep),
                            )
                            .padding([8, 16])
                            .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, capsule_cut_radius()))
                            .on_press(Message::BlueprintOpenModule(None)),
                            button(
                                text("刷新状态")
                                    .size(12.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink2),
                            )
                            .padding([8, 16])
                            .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, capsule_cut_radius()))
                            .on_press(Message::LoadBlueprint),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    ]
                    .spacing(12)
                    .align_x(Alignment::Center)
                    .max_width(520.0),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| flat_surface(p.bg_tint_panel, 18.0.into()))
                .into()
            }
        }
        BlueprintTab::Modules => {
            let active_mod = app
                .blueprint
                .kg
                .as_ref()
                .and_then(|k| {
                    app.blueprint
                        .selected_module_ns
                        .as_deref()
                        .and_then(|ns| k.modules.iter().find(|m| m.namespace == ns))
                });
            let rel_preview = if app.blueprint.module_ns.trim().is_empty() {
                ".quickagent/blueprint/modules/<namespace>.js".to_string()
            } else {
                format!(
                    ".quickagent/blueprint/modules/{}.js",
                    app.blueprint.module_ns.trim().replace('.', "/")
                )
            };

            let mut header_bar = row![
                column![
                    text("可执行 JS 类蓝图模块")
                        .size(13.5)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    text(rel_preview)
                        .size(11.0)
                        .font(mono_font())
                        .color(ink3),
                ]
                .spacing(2),
                space::horizontal(),
                button(
                    text("新建模块")
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .padding([6, 12])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
                .on_press(Message::BlueprintOpenModule(None)),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            if let Some(existing_ns) = app.blueprint.selected_module_ns.clone() {
                header_bar = header_bar.push(
                    button(
                        text("删除模块")
                            .size(11.5)
                            .shaping(text::Shaping::Advanced)
                            .color(coral),
                    )
                    .padding([6, 12])
                    .style(flat_button(Color::TRANSPARENT, p.coral_soft, coral, capsule_cut_radius()))
                    .on_press(Message::RequestConfirm(ConfirmDialogState {
                        title: format!("删除 JS 蓝图模块「{existing_ns}」？"),
                        body: "删除后将移除 .quickagent/blueprint/modules 下对应的 JS 文件并重建知识图谱。".into(),
                        confirm_label: "确认删除".into(),
                        action: ConfirmAction::DeleteBlueprintModule(existing_ns),
                    })),
                );
            }

            header_bar = header_bar.push(leaf_primary_btn(
                if app.blueprint.module_saving {
                    "校验保存中…"
                } else {
                    "SWC 校验并保存"
                },
                p,
                Message::BlueprintSaveModule,
            ));

            let mut meta_row = row![
                text("命名空间")
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
                container(
                    text_input("例如 plugin.blueprint 或 core.auth", &app.blueprint.module_ns)
                        .on_input(|v| Message::BlueprintFieldChanged(BlueprintField::ModuleNamespace, v))
                        .size(12.0)
                        .font(mono_font())
                        .padding([5, 9])
                        .style(borderless_input(p)),
                )
                .width(Length::Fixed(240.0))
                .style(move |_| flat_surface(p.bg_paper, 8.0.into())),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            if let Some(m) = active_mod {
                for cname in &m.class_names {
                    meta_row = meta_row.push(
                        container(
                            text(format!("class {cname}"))
                                .size(10.8)
                                .font(mono_font())
                                .color(brand_deep),
                        )
                        .padding([3, 8])
                        .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
                    );
                }
            }

            let mut mod_col = column![
                header_bar,
                container(meta_row)
                    .padding([10, 14])
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_tint_panel, 12.0.into())),
            ]
            .spacing(10)
            .width(Length::Fill)
            .height(Length::Fill);

            if !app.blueprint.module_error.is_empty() {
                mod_col = mod_col.push(
                    container(
                        text(format!("SWC 语法校验失败：{}", app.blueprint.module_error))
                            .size(11.5)
                            .font(mono_font())
                            .shaping(text::Shaping::Advanced)
                            .color(coral),
                    )
                    .padding([9, 13])
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.coral_soft, 10.0.into())),
                );
            }

            let editor_pane = container(
                text_editor(&app.blueprint.module_editor)
                    .placeholder("export class ExampleService {\n  static anchors = ['src/main.rs:1'];\n  static rules = ['声明业务红线'];\n}")
                    .on_action(Message::BlueprintModuleEditorAction)
                    .font(mono_font())
                    .size(13.0)
                    .padding(14)
                    .height(Length::Fill)
                    .style(daily_editor_style(p.bg_tint_solid, p)),
            )
            .width(Length::Fill)
            .height(Length::Fill);

            // Right-side parsed class outline for the active namespace
            let ns_trim = app.blueprint.module_ns.trim();
            let mut outline_col = column![
                text("SWC 解析大纲")
                    .size(12.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            ]
            .spacing(8);

            let ns_nodes: Vec<&crate::kernel::KgNode> = app
                .blueprint
                .kg
                .as_ref()
                .map(|k| {
                    k.kg.nodes
                        .iter()
                        .filter(|n| !ns_trim.is_empty() && n.namespace == ns_trim)
                        .collect()
                })
                .unwrap_or_default();

            if ns_nodes.is_empty() {
                outline_col = outline_col.push(
                    text("保存模块后将自动解析类继承、属性组合、方法签名、代码锚点与红线约束，并挂载为 BP.<namespace>.<Class>。")
                        .size(11.3)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                );
            } else {
                for node in ns_nodes {
                    let mut ccol = column![
                        row![
                            text(format!("class {}", node.name))
                                .size(12.0)
                                .font(mono_font())
                                .color(ink1),
                            space::horizontal(),
                            container(
                                text("BP")
                                    .size(9.5)
                                    .font(mono_font())
                                    .color(brand_deep),
                            )
                            .padding([1, 6])
                            .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
                        ]
                        .align_y(Alignment::Center),
                    ]
                    .spacing(4);

                    if let Some(ext) = node.extends.as_deref().filter(|s| !s.is_empty()) {
                        ccol = ccol.push(
                            text(format!("◆ extends {ext}"))
                                .size(10.6)
                                .font(mono_font())
                                .color(brand_deep),
                        );
                    }
                    if !node.summary.is_empty() {
                        ccol = ccol.push(
                            text(node.summary.clone())
                                .size(11.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                        );
                    }
                    for prop in &node.properties {
                        let line = if let Some(cref) = prop.class_ref.as_deref() {
                            format!("• {} : {} (组合)", prop.name, cref)
                        } else {
                            format!("• {} = {}", prop.name, prop.value)
                        };
                        ccol = ccol.push(
                            text(line)
                                .size(10.5)
                                .font(mono_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                        );
                    }
                    for pt in &node.ports {
                        let sig = if !pt.signature.is_empty() {
                            pt.signature.clone()
                        } else {
                            format!("{}()", pt.name)
                        };
                        ccol = ccol.push(
                            text(format!("fn {sig}"))
                                .size(10.5)
                                .font(mono_font())
                                .color(brand_deep),
                        );
                    }
                    for rule in &node.rules {
                        ccol = ccol.push(
                            text(format!("! {rule}"))
                                .size(10.6)
                                .shaping(text::Shaping::Advanced)
                                .color(coral),
                        );
                    }
                    outline_col = outline_col.push(
                        container(ccol)
                            .padding([10, 12])
                            .width(Length::Fill)
                            .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
                    );
                }
            }

            let outline_pane = container(paper_scroll(outline_col, p).height(Length::Fill))
                .width(Length::Fixed(296.0))
                .height(Length::Fill)
                .padding(12)
                .style(move |_| flat_surface(p.bg_tint_panel, 14.0.into()));

            mod_col = mod_col.push(
                row![editor_pane, outline_pane]
                    .spacing(12)
                    .width(Length::Fill)
                    .height(Length::Fill),
            );

            mod_col = mod_col.push(
                text("语法约定：使用纯 ES2022 JS，支持 export class / extends / 属性组合（prop = new Class()）/ static anchors / static rules；保存后自动预加载为 BP.<namespace>.<Class>。")
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            );

            mod_col.into()
        }
        BlueprintTab::Playbooks => {
            let mut col = column![].spacing(10);
            if let Some(summary) = &app.blueprint.summary {
                if summary.drifted_playbooks > 0 {
                    col = col.push(
                        container(
                            text(format!(
                                "检测到 {} 份最短路径存在源码锚点漂移，建议同步校验",
                                summary.drifted_playbooks
                            ))
                            .size(12.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(coral),
                        )
                        .padding(Padding::from([10, 14]))
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.coral_soft, 12.0.into())),
                    );
                }
                if summary.playbooks.is_empty() {
                    col = col.push(
                        container(
                            column![
                                ui_icon(UiIcon::Doc, 24.0, ink3),
                                text("暂无最短路径 Playbook")
                                    .size(13.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink2),
                                text("可从历史成功会话或观察者呈报中提炼可复用的最短执行路径。")
                                    .size(12.0)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                            ]
                            .spacing(8)
                            .align_x(Alignment::Center),
                        )
                        .padding(40)
                        .width(Length::Fill)
                        .align_x(Alignment::Center)
                        .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into())),
                    );
                }
                for pb in &summary.playbooks {
                    col = col.push(
                        container(
                            column![
                                row![
                                    leaf_dot(7.0, brand),
                                    text(pb.title.clone())
                                        .size(13.5)
                                        .font(bold_font())
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink1),
                                    space::horizontal(),
                                    container(
                                        text(format!("{} 步 · {} 锚点", pb.steps_count, pb.anchor_count))
                                            .size(11.0)
                                            .font(mono_font())
                                            .color(ink2),
                                    )
                                    .padding([2, 8])
                                    .style(move |_| flat_surface(p.bg_paper, 999.0.into())),
                                ]
                                .spacing(8)
                                .align_y(Alignment::Center),
                                text(pb.summary.clone())
                                    .size(12.5)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink2),
                                row![
                                    button(
                                        text("按路径执行 ↗")
                                            .size(11.5)
                                            .font(semibold_font())
                                            .shaping(text::Shaping::Advanced)
                                            .color(brand_deep),
                                    )
                                    .padding([5, 12])
                                    .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, capsule_cut_radius()))
                                    .on_press(Message::SendStarterPrompt(format!(
                                        "按 Playbook「{}」执行：\n{}",
                                        pb.title, pb.summary
                                    ))),
                                    button(
                                        text("删除")
                                            .size(11.5)
                                            .shaping(text::Shaping::Advanced)
                                            .color(coral),
                                    )
                                    .padding([5, 9])
                                    .style(flat_button(Color::TRANSPARENT, p.coral_soft, coral, capsule_cut_radius()))
                                    .on_press(Message::RequestConfirm(ConfirmDialogState {
                                        title: "删除最短路径？".into(),
                                        body: format!("确认删除「{}」？", pb.title),
                                        confirm_label: "删除".into(),
                                        action: ConfirmAction::DeleteBlueprintPlaybook(pb.id.clone()),
                                    })),
                                ]
                                .spacing(8),
                            ]
                            .spacing(8),
                        )
                        .padding(Padding::from([14, 16]))
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_tint_solid, 16.0.into())),
                    );
                }
            }
            paper_scroll(col, p).height(Length::Fill).into()
        }
        BlueprintTab::Inbox => {
            let filter_key = app.blueprint.inbox_filter.as_str();
            let filter_chip = |key: &'static str, label: &'static str| {
                let active = filter_key == key;
                button(
                    text(label)
                        .size(11.0)
                        .font(if active { semibold_font() } else { ui_font() })
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(if active { brand_deep } else { ink2 }),
                )
                .padding([4, 10])
                .style(flat_button(
                    if active { p.brand_soft } else { p.bg_tint_solid },
                    p.bg_tint_hover,
                    ink1,
                    capsule_cut_radius(),
                ))
                .on_press(Message::BlueprintSetInboxFilter(key.into()))
            };

            let mut col = column![
                row![
                    column![
                        text("观察者战地呈报收件箱")
                            .size(13.5)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        text("自动应用条目保留快照，可随时一键撤销；待处理条目可交由蓝图 AI 整理或直接合入。")
                            .size(11.2)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    ]
                    .spacing(2),
                    space::horizontal(),
                    leaf_primary_btn("全部合入蓝图", p, Message::BlueprintApplyAllInbox),
                ]
                .align_y(Alignment::Center),
                row![
                    filter_chip("", "全部"),
                    filter_chip("pending", "待处理"),
                    filter_chip("applied", "已自动应用"),
                    filter_chip("merged", "已合入"),
                    filter_chip("dismissed", "已忽略"),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            ]
            .spacing(10);

            if let Some(summary) = &app.blueprint.summary {
                let filtered: Vec<&crate::kernel::BlueprintInboxItem> = summary
                    .inbox
                    .iter()
                    .filter(|it| filter_key.is_empty() || it.status == filter_key)
                    .collect();

                if filtered.is_empty() {
                    col = col.push(
                        container(
                            column![
                                ui_icon(UiIcon::Doc, 24.0, ink3),
                                text(if summary.inbox.is_empty() {
                                    "暂无观察者呈报"
                                } else {
                                    "当前筛选状态下暂无呈报条目"
                                })
                                .size(13.0)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                                text("观察者在主会话轮次结束后自动复盘，提炼的避坑红线、JS 模块与验收命令会汇总于此。")
                                    .size(12.0)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                            ]
                            .spacing(8)
                            .align_x(Alignment::Center),
                        )
                        .padding(40)
                        .width(Length::Fill)
                        .align_x(Alignment::Center)
                        .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into())),
                    );
                }

                for item in filtered {
                    let (status_text, status_bg, status_fg) = match item.status.as_str() {
                        "applied" => ("已自动应用", p.brand_soft, brand_deep),
                        "merged" => ("已合入蓝图", p.brand_mist, brand_deep),
                        "dismissed" => ("已忽略", p.bg_paper, ink3),
                        _ => ("待处理", p.ochre_soft, rgba(p.ochre)),
                    };

                    let mut header_row = row![
                        container(
                            text(status_text)
                                .size(10.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(status_fg),
                        )
                        .padding([2, 8])
                        .style(move |_| flat_surface(status_bg, 999.0.into())),
                        container(
                            text(item.kind.clone())
                                .size(10.0)
                                .font(mono_font())
                                .color(ink2),
                        )
                        .padding([2, 7])
                        .style(move |_| flat_surface(p.bg_paper, 999.0.into())),
                        text(item.title.clone())
                            .size(13.2)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1)
                            .width(Length::Fill),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center);

                    if item.modules_count > 0 || item.relations_count > 0 {
                        header_row = header_row.push(
                            container(
                                text(format!(
                                    "{} 模块 · {} 关系",
                                    item.modules_count, item.relations_count
                                ))
                                .size(10.0)
                                .font(mono_font())
                                .color(brand_deep),
                            )
                            .padding([2, 7])
                            .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
                        );
                    }
                    if !item.created_at.is_empty() {
                        let ts_short = item
                            .created_at
                            .chars()
                            .take(16)
                            .collect::<String>()
                            .replace('T', " ");
                        header_row = header_row.push(
                            text(ts_short)
                                .size(10.5)
                                .font(mono_font())
                                .color(ink3),
                        );
                    }

                    let mut card_col = column![header_row].spacing(7);

                    if !item.trigger.trim().is_empty() {
                        card_col = card_col.push(
                            text(format!("适用场景：{}", item.trigger))
                                .size(11.6)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                        );
                    }
                    if !item.summary.trim().is_empty() {
                        card_col = card_col.push(
                            text(item.summary.clone())
                                .size(12.2)
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                        );
                    }

                    // Origin strip (source session jump + merged playbook badge)
                    if item.source_task_id.is_some() || item.merged_playbook_id.is_some() {
                        let mut origin_row = row![
                            text("战场来源")
                                .size(10.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        ]
                        .spacing(7)
                        .align_y(Alignment::Center);
                        if let Some(tid) = item.source_task_id.clone() {
                            let label = if !item.source_task_title.trim().is_empty() {
                                format!("{} ↗", item.source_task_title)
                            } else {
                                format!("{} ↗", tid.chars().take(14).collect::<String>())
                            };
                            origin_row = origin_row.push(
                                button(
                                    text(label)
                                        .size(10.8)
                                        .font(semibold_font())
                                        .shaping(text::Shaping::Advanced)
                                        .color(brand_deep),
                                )
                                .padding([2, 8])
                                .style(flat_button(
                                    p.bg_paper,
                                    p.brand_soft,
                                    brand_deep,
                                    999.0.into(),
                                ))
                                .on_press(Message::BlueprintOpenInboxSession(tid)),
                            );
                        }
                        if let Some(pb_id) = item.merged_playbook_id.as_deref() {
                            origin_row = origin_row.push(
                                container(
                                    text(format!("已关联路径：{pb_id}"))
                                        .size(10.5)
                                        .font(mono_font())
                                        .color(ink2),
                                )
                                .padding([2, 8])
                                .style(move |_| flat_surface(p.bg_paper, 999.0.into())),
                            );
                        }
                        card_col = card_col.push(origin_row);
                    }

                    // Structured details grid (anchors, pitfalls, verify commands)
                    if !item.anchor_files.is_empty()
                        || !item.pitfalls.is_empty()
                        || !item.verify_commands.is_empty()
                    {
                        let mut detail_box = column![].spacing(5);
                        if !item.anchor_files.is_empty() {
                            detail_box = detail_box.push(
                                text(format!("锚点文件：{}", item.anchor_files.join("  ·  ")))
                                    .size(10.8)
                                    .font(mono_font())
                                    .color(ink2),
                            );
                        }
                        for pf in item.pitfalls.iter().take(3) {
                            detail_box = detail_box.push(
                                text(format!("红线 / 避坑：{pf}"))
                                    .size(11.2)
                                    .shaping(text::Shaping::Advanced)
                                    .color(coral),
                            );
                        }
                        for cmd in item.verify_commands.iter().take(2) {
                            detail_box = detail_box.push(
                                text(format!("验收命令：$ {cmd}"))
                                    .size(10.8)
                                    .font(mono_font())
                                    .color(brand_deep),
                            );
                        }
                        card_col = card_col.push(
                            container(detail_box)
                                .padding([8, 11])
                                .width(Length::Fill)
                                .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
                        );
                    }

                    // Action bar (matching React ObserverInboxView)
                    let merge_prompt = format!(
                        "请核实源码并将观察者呈报「{}」整理合入当前项目蓝图（JS 类模块、关系边或最短路径）：\n场景：{}\n摘要：{}\n锚点：{}",
                        item.title,
                        item.trigger,
                        item.summary,
                        item.anchor_files.join(", ")
                    );
                    let mut actions = row![
                        button(
                            text("交由蓝图 AI 整理合入 ↗")
                                .size(11.3)
                                .font(semibold_font())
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
                        .on_press(Message::BlueprintAgentSend(Some(merge_prompt))),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center);

                    if item.status == "pending" {
                        actions = actions.push(
                            button(
                                text("直接存为最短路径")
                                    .size(11.3)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink2),
                            )
                            .padding([5, 11])
                            .style(flat_button(
                                p.bg_paper,
                                p.bg_tint_hover,
                                ink1,
                                capsule_cut_radius(),
                            ))
                            .on_press(Message::BlueprintSaveInboxAsPlaybook(item.id.clone())),
                        );
                    }

                    if item.status == "applied" {
                        actions = actions.push(
                            button(
                                text("撤销自动应用")
                                    .size(11.3)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(coral),
                            )
                            .padding([5, 11])
                            .style(flat_button(
                                p.coral_soft,
                                p.bg_tint_hover,
                                coral,
                                capsule_cut_radius(),
                            ))
                            .on_press(Message::BlueprintUndoInbox(item.id.clone())),
                        );
                    }

                    if item.status == "pending" {
                        actions = actions.push(
                            button(
                                text("忽略")
                                    .size(11.2)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                            )
                            .padding([5, 9])
                            .style(flat_button(
                                Color::TRANSPARENT,
                                p.bg_tint_hover,
                                ink1,
                                capsule_cut_radius(),
                            ))
                            .on_press(Message::BlueprintSetInboxStatus(
                                item.id.clone(),
                                "dismissed".into(),
                            )),
                        );
                    } else {
                        actions = actions.push(
                            button(
                                text("恢复待处理")
                                    .size(11.2)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink2),
                            )
                            .padding([5, 9])
                            .style(flat_button(
                                Color::TRANSPARENT,
                                p.bg_tint_hover,
                                ink1,
                                capsule_cut_radius(),
                            ))
                            .on_press(Message::BlueprintSetInboxStatus(
                                item.id.clone(),
                                "pending".into(),
                            )),
                        );
                    }

                    actions = actions.push(space::horizontal()).push(
                        button(
                            text("删除")
                                .size(11.2)
                                .shaping(text::Shaping::Advanced)
                                .color(coral),
                        )
                        .padding([5, 9])
                        .style(flat_button(
                            Color::TRANSPARENT,
                            p.coral_soft,
                            coral,
                            capsule_cut_radius(),
                        ))
                        .on_press(Message::BlueprintDeleteInbox(item.id.clone())),
                    );

                    card_col = card_col.push(actions);

                    col = col.push(
                        container(card_col)
                            .padding(Padding::from([14, 16]))
                            .width(Length::Fill)
                            .style(move |_| flat_surface(p.bg_tint_solid, 16.0.into())),
                    );
                }
            }
            paper_scroll(col, p).height(Length::Fill).into()
        }
    };

    let mut right_col = column![top_header]
        .spacing(6)
        .width(Length::Fill)
        .height(Length::Fill);
    if !app.blueprint.status_banner.is_empty() {
        right_col = right_col.push(
            container(
                text(app.blueprint.status_banner.clone())
                    .size(12.0)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding(Padding::from([8, 14]))
            .width(Length::Fill)
            .style(move |_| flat_surface(p.brand_mist, 10.0.into())),
        );
    }
    right_col = right_col.push(
        container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding {
                top: 4.0,
                right: 18.0,
                bottom: 14.0,
                left: 18.0,
            }),
    );

    row![left_rail, right_col]
        .spacing(0)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn bp_input<'a>(
    label: &'static str,
    placeholder: &'static str,
    val: &'a str,
    field: BlueprintField,
    p: Palette,
) -> Element<'a, Message> {
    let ink2 = rgba(p.ink_2);
    column![
        text(label)
            .size(10.5)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink2),
        container(
            text_input(placeholder, val)
                .on_input(move |v| Message::BlueprintFieldChanged(field, v))
                .size(11.5)
                .padding([5, 8])
                .style(borderless_input(p)),
        )
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_paper, 8.0.into())),
    ]
    .spacing(3)
    .into()
}

/// G10 · 9-mode Pure-Paper `InspectorDrawer` for Blueprint Workbench.
fn view_blueprint_inspector_drawer<'a>(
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

    let mut mode_row = row![].spacing(4).align_y(Alignment::Center);
    for (m, label) in modes {
        let active = mode == m;
        mode_row = mode_row.push(
            button(
                text(label)
                    .size(10.8)
                    .font(if active { semibold_font() } else { ui_font() })
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if active { brand_deep } else { ink2 }),
            )
            .padding([4, 8])
            .style(flat_button(
                if active { p.brand_soft } else { p.bg_paper },
                p.bg_tint_hover,
                ink1,
                8.0.into(),
            ))
            .on_press(Message::BlueprintSetInspectorMode(m)),
        );
    }

    let body: Element<'a, Message> = match mode {
        BlueprintInspectorMode::Entities => {
            let mut node_list = column![].spacing(3);
            for n in &kg.kg.nodes {
                let sel = app.blueprint.selected_node_id.as_deref() == Some(n.id.as_str());
                node_list = node_list.push(
                    button(
                        row![
                            leaf_dot(6.0, if sel { brand } else { rgba(p.ink_4) }),
                            text(n.name.clone())
                                .size(11.8)
                                .font(if sel { semibold_font() } else { ui_font() })
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(if sel { ink1 } else { ink2 }),
                            space::horizontal(),
                            text(n.namespace.clone())
                                .size(10.0)
                                .font(mono_font())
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
                    .padding(6)
                    .width(Length::Fill)
                    .height(Length::Fixed(164.0))
                    .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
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
                            p.bg_paper,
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

                // Structured JS class summary / properties / methods card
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

                ecol = ecol.push(
                    container(erow)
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
                text("蓝图检查器")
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
            paper_scroll_x(
                mode_row.padding(Padding {
                    bottom: 4.0,
                    ..Padding::ZERO
                }),
                p,
            )
            .width(Length::Fill),
            body,
        ]
        .spacing(8)
        .height(Length::Fill),
    )
    .width(Length::Fixed(326.0))
    .height(Length::Fill)
    .padding(12)
    .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into()))
    .into()
}

/// G10 · Dedicated isolated `BlueprintAgentDock` mounted on the right of Blueprint Workbench.
fn view_blueprint_agent_dock<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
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
            "对当前项目执行全项目架构蓝图分析，梳理核心实体、调用链与业务红线。".into()
        ))),
        button(
            text("校验锚点")
                .size(10.5)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        )
        .padding([4, 9])
        .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, capsule_cut_radius()))
        .on_press(Message::BlueprintAgentSend(Some(
            "校验当前蓝图所有源码锚点与 Playbook 是否存在漂移，并修复失效引用。".into()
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
    .style(move |_| flat_surface(p.bg_paper, 12.0.into()));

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
    .width(Length::Fixed(356.0))
    .height(Length::Fill)
    .padding(12)
    .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into()))
    .into()
}

// =========================================================================
// PHASE 6 (T30–T32) · GIT WORKBENCH (Aligned to `builtin_plugins/git/page.tsx`)
// =========================================================================

const GIT_LANE_COLORS: [Color; 6] = [
    Color::from_rgb(0.114, 0.620, 0.459), // Emerald #1d9e75
    Color::from_rgb(0.231, 0.510, 0.965), // Blue #3b82f6
    Color::from_rgb(0.851, 0.467, 0.024), // Amber #d97706
    Color::from_rgb(0.545, 0.361, 0.965), // Violet #8b5cf6
    Color::from_rgb(0.925, 0.286, 0.600), // Rose #ec4899
    Color::from_rgb(0.055, 0.647, 0.914), // Sky #0ea5e9
];

struct GitLaneCell {
    column: usize,
    top: Vec<(usize, usize)>,
    bottom: Vec<(usize, usize)>,
    center_bg: Color,
}

impl canvas::Program<Message> for GitLaneCell {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let step = 14.0;
        let cy = bounds.height * 0.5;
        let x_of = |col: usize| 9.0 + col as f32 * step;
        let lane_c = |idx: usize| GIT_LANE_COLORS[idx % GIT_LANE_COLORS.len()];

        for &(a, b) in &self.top {
            let x0 = x_of(a);
            let x1 = x_of(b);
            let p = if a == b {
                Path::line(Point::new(x0, 0.0), Point::new(x1, cy))
            } else {
                Path::new(|builder| {
                    builder.move_to(Point::new(x0, 0.0));
                    builder.bezier_curve_to(
                        Point::new(x0, cy * 0.5),
                        Point::new(x1, cy * 0.5),
                        Point::new(x1, cy),
                    );
                })
            };
            frame.stroke(&p, Stroke::default().with_width(1.8).with_color(lane_c(a)));
        }
        for &(a, b) in &self.bottom {
            let x0 = x_of(a);
            let x1 = x_of(b);
            let p = if a == b {
                Path::line(Point::new(x0, cy), Point::new(x1, bounds.height))
            } else {
                Path::new(|builder| {
                    builder.move_to(Point::new(x0, cy));
                    builder.bezier_curve_to(
                        Point::new(x0, (cy + bounds.height) * 0.5),
                        Point::new(x1, (cy + bounds.height) * 0.5),
                        Point::new(x1, bounds.height),
                    );
                })
            };
            frame.stroke(&p, Stroke::default().with_width(1.8).with_color(lane_c(b)));
        }
        let c = Point::new(x_of(self.column), cy);
        frame.fill(&Path::circle(c, 5.2), lane_c(self.column));
        frame.fill(&Path::circle(c, 2.7), self.center_bg);
        vec![frame.into_geometry()]
    }
}

pub fn view_git<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let ochre = rgba(p.ochre);
    let tab = app.git.tab.unwrap_or(GitTab::ChangesAndCommits);

    let ws = app.active_workspace();
    let repo_name = if ws.trim().is_empty() {
        "Git 仓库".to_string()
    } else {
        workspace_basename(&ws)
    };

    let (branch, ahead, behind, changes_cnt, stash_cnt) = app
        .git
        .snapshot
        .as_ref()
        .map(|s| {
            (
                s.branch.as_str(),
                s.ahead,
                s.behind,
                s.status.len(),
                s.stashes.len(),
            )
        })
        .unwrap_or(("—", 0, 0, 0, 0));

    // 1. Persistent Left Repository FileTree (`FileTree.tsx` parity)
    let changed_map: std::collections::HashMap<&str, &str> = app
        .git
        .snapshot
        .as_ref()
        .map(|s| {
            s.status
                .iter()
                .map(|st| (st.path.as_str(), st.code.as_str()))
                .collect()
        })
        .unwrap_or_default();

    let mut tree_col = column![].spacing(2);
    for f in app
        .git
        .repo_files
        .iter()
        .filter(|f| {
            !f.starts_with("target/")
                && !f.contains("/target/")
                && !f.starts_with("node_modules/")
                && !f.contains("/node_modules/")
        })
        .take(180)
    {
        let active = tab == GitTab::Files && app.git.active_file_path == *f;
        let code_opt = changed_map.get(f.as_str()).copied();
        let mut r = row![
            ui_icon(UiIcon::Doc, 12.5, if active { brand } else { ink3 }),
            text(f.clone())
                .size(11.5)
                .font(if active { semibold_font() } else { mono_font() })
                .wrapping(text::Wrapping::None)
                .color(if active { ink1 } else { ink2 }),
            space::horizontal(),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .width(Length::Fill);

        if let Some(code) = code_opt {
            let c = if code.contains('D') {
                coral
            } else if code.contains('?') || code.contains('A') {
                brand_deep
            } else {
                ochre
            };
            r = r.push(
                text(code.trim().to_string())
                    .size(10.0)
                    .font(mono_font())
                    .color(c),
            );
        }

        tree_col = tree_col.push(
            button(r)
                .width(Length::Fill)
                .padding([4, 8])
                .style(flat_button(
                    if active { p.bg_paper } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink1,
                    8.0.into(),
                ))
                .on_press(Message::GitSelectRepoFile(f.clone())),
        );
    }

    let left_tree = container(
        column![
            container(
                row![
                    ui_icon(UiIcon::Folder, 14.5, brand),
                    text(repo_name.clone())
                        .size(13.0)
                        .font(bold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    container(
                        text(app.git.repo_files.len().to_string())
                            .size(10.0)
                            .font(mono_font())
                            .color(ink3),
                    )
                    .padding([1, 6])
                    .style(move |_| flat_surface(p.bg_paper, 999.0.into())),
                ]
                .spacing(7)
                .align_y(Alignment::Center),
            )
            .height(Length::Fixed(52.0))
            .align_y(Alignment::Center),
            paper_scroll(tree_col, p).height(Length::Fill),
        ]
        .spacing(4)
        .height(Length::Fill),
    )
    .width(Length::Fixed(248.0))
    .height(Length::Fill)
    .padding(Padding {
        top: 0.0,
        right: 10.0,
        bottom: 14.0,
        left: 14.0,
    })
    .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()));

    // 2. Top 52px Git Header (matching React `git/page.tsx`)
    let pull_lbl = if behind > 0 {
        format!("拉取 {behind}")
    } else {
        "拉取".into()
    };
    let push_lbl = if ahead > 0 {
        format!("推送 {ahead}")
    } else {
        "推送".into()
    };

    let seg_btn = |target: GitTab, label: String| {
        let active = tab == target;
        button(
            text(label)
                .size(11.5)
                .font(if active { semibold_font() } else { ui_font() })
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
        .on_press(Message::SelectGitTab(target))
    };

    let tab_switch = container(
        row![
            seg_btn(
                GitTab::ChangesAndCommits,
                if changes_cnt > 0 {
                    format!("提交与变更 {changes_cnt}")
                } else {
                    "提交与变更".into()
                },
            ),
            seg_btn(GitTab::Files, "代码查看".into()),
            seg_btn(
                GitTab::BranchesAndStash,
                if stash_cnt > 0 {
                    format!("分支与储藏 {stash_cnt}")
                } else {
                    "分支与储藏".into()
                },
            ),
        ]
        .spacing(2),
    )
    .padding(3)
    .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into()));

    let branch_display: String = if app.code_chat.open && branch.chars().count() > 14 {
        format!("{}…", branch.chars().take(13).collect::<String>())
    } else {
        branch.to_string()
    };
    let top_header = container(
        row![
            container(
                row![
                    dock_icon(DockIcon::Git, 13.5, brand_deep),
                    text(branch_display)
                        .size(12.0)
                        .font(mono_font())
                        .wrapping(text::Wrapping::None)
                        .color(brand_deep),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .padding([4, 9])
            .style(move |_| flat_surface(p.brand_soft, capsule_cut_radius())),
            tab_switch,
            space::horizontal(),
            button(
                text("获取")
                    .size(11.5)
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([5, 9])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
            .on_press(Message::GitFetch),
            button(
                text(pull_lbl)
                    .size(11.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            )
            .padding([5, 9])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
            .on_press(Message::GitPull),
            button(
                text(push_lbl)
                    .size(11.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([5, 9])
            .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, capsule_cut_radius()))
            .on_press(Message::GitPush),
            button(
                text("刷新")
                    .size(12.0)
                    .font(bold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            )
            .padding([6, 13])
            .style(flat_button(
                rgba(p.brand),
                rgba(p.brand_deep),
                p.brand_ink,
                leaf_dual_radius(),
            ))
            .on_press(Message::LoadGit),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .height(Length::Fixed(52.0))
    .width(Length::Fill)
    .padding(Padding::from([0, 14]))
    .align_y(Alignment::Center);

    // 3. Body Content per Tab
    let body: Element<'a, Message> = match tab {
        GitTab::ChangesAndCommits => {
            let mut left_col = column![].spacing(12);

            if let Some(snap) = &app.git.snapshot {
                // Working tree changes + single-line Commit bar
                let mut status_col = column![
                    row![
                        text(format!("工作区变更 ({})", snap.status.len()))
                            .size(12.0)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        space::horizontal(),
                        button(
                            text("全部暂存")
                                .size(11.0)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(brand_deep),
                        )
                        .padding([3, 8])
                        .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 7.0.into()))
                        .on_press(Message::GitStageAll),
                    ]
                    .align_y(Alignment::Center),
                ]
                .spacing(4);

                if snap.status.is_empty() {
                    status_col = status_col.push(
                        text("工作区干净，暂无未提交变更。")
                            .size(11.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    );
                } else {
                    let mut st_rows = column![].spacing(3);
                    for st in snap.status.iter().take(40) {
                        let c = if st.staged {
                            brand_deep
                        } else if st.code.contains('D') {
                            coral
                        } else {
                            ochre
                        };
                        let bg = if st.staged { p.brand_soft } else { p.bg_paper };
                        st_rows = st_rows.push(
                            row![
                                container(
                                    text(st.code.trim().to_string())
                                        .size(10.0)
                                        .font(mono_font())
                                        .color(c),
                                )
                                .padding([2, 6])
                                .style(move |_| flat_surface(bg, 6.0.into())),
                                container(
                                    button(
                                        text(st.path.clone())
                                            .size(11.5)
                                            .font(mono_font())
                                            .wrapping(text::Wrapping::None)
                                            .color(ink1),
                                    )
                                    .width(Length::Fill)
                                    .padding([3, 4])
                                    .style(ghost_button(ink1, brand))
                                    .on_press(Message::GitSelectWorkingDiff(st.path.clone(), st.staged)),
                                )
                                .width(Length::Fill)
                                .clip(true),
                                button(
                                    text(if st.staged { "取消" } else { "暂存" })
                                        .size(10.5)
                                        .wrapping(text::Wrapping::None)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink2),
                                )
                                .padding([3, 8])
                                .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 6.0.into()))
                                .on_press(if st.staged {
                                    Message::GitUnstageFile(st.path.clone())
                                } else {
                                    Message::GitStageFile(st.path.clone())
                                }),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center),
                        );
                    }
                    status_col = status_col.push(
                        container(paper_scroll(st_rows, p)).max_height(150.0),
                    );
                }

                let commit_bar = container(
                    row![
                        text_input("输入 Commit 提交说明…", &app.git.commit_message)
                            .on_input(Message::GitCommitMsgChanged)
                            .on_submit(Message::GitCommitSubmit)
                            .size(12.5)
                            .padding([4, 0])
                            .style(borderless_input(p)),
                        leaf_primary_btn("提交", p, Message::GitCommitSubmit),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding([6, 12])
                .style(move |_| flat_surface(p.bg_paper, composer_radius()));

                left_col = left_col.push(
                    container(column![status_col, commit_bar].spacing(8))
                        .padding(12)
                        .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into())),
                );

                // Commit Graph list with multi-color lanes + search filter
                let q = app.git.filter.trim().to_lowercase();
                let filtered_commits: Vec<_> = snap
                    .commits
                    .iter()
                    .filter(|c| {
                        q.is_empty()
                            || c.subject.to_lowercase().contains(&q)
                            || c.author.to_lowercase().contains(&q)
                            || c.hash.to_lowercase().contains(&q)
                    })
                    .cloned()
                    .collect();
                let graph_rows = layout_git_graph(&filtered_commits);

                let mut gcol = column![
                    row![
                        text(format!("提交图谱 ({})", filtered_commits.len()))
                            .size(12.0)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        space::horizontal(),
                        container(
                            row![
                                ui_icon(UiIcon::Search, 12.5, ink3),
                                text_input("筛选作者或提交…", &app.git.filter)
                                    .on_input(Message::GitFilterChanged)
                                    .size(11.5)
                                    .width(Length::Fixed(145.0))
                                    .style(borderless_input(p)),
                            ]
                            .spacing(5)
                            .align_y(Alignment::Center),
                        )
                        .padding([3, 9])
                        .style(move |_| flat_surface(p.bg_paper, capsule_cut_radius())),
                    ]
                    .align_y(Alignment::Center),
                ]
                .spacing(3);

                let sel_hash = app
                    .git
                    .selected_commit
                    .as_ref()
                    .map(|d| d.hash.as_str());

                for (c, grow) in filtered_commits.iter().zip(graph_rows.iter()).take(50) {
                    let is_sel = sel_hash == Some(c.hash.as_str());
                    let lane_w = ((grow.width.max(1) as f32) * 14.0 + 12.0).min(88.0);
                    let lane: Element<'a, Message> = Canvas::new(GitLaneCell {
                        column: grow.column,
                        top: grow.top.clone(),
                        bottom: grow.bottom.clone(),
                        center_bg: if is_sel { p.brand_soft } else { p.bg_tint_panel },
                    })
                    .width(Length::Fixed(lane_w))
                    .height(Length::Fixed(30.0))
                    .into();

                    let max_subj_units = if app.code_chat.open { 18 } else { 34 };
                    let subj_short: String = {
                        let mut units = 0usize;
                        let mut out = String::new();
                        for ch in c.subject.chars() {
                            let w = if ch.is_ascii() { 1 } else { 2 };
                            if units + w > max_subj_units {
                                out.push('…');
                                break;
                            }
                            units += w;
                            out.push(ch);
                        }
                        out
                    };

                    gcol = gcol.push(
                        button(
                            row![
                                lane,
                                container(
                                    text(c.hash.clone())
                                        .size(10.5)
                                        .font(mono_font())
                                        .wrapping(text::Wrapping::None)
                                        .color(brand_deep),
                                )
                                .padding([1, 6])
                                .style(move |_| flat_surface(p.bg_paper, 5.0.into())),
                                container(
                                    text(subj_short)
                                        .size(12.0)
                                        .font(if is_sel { semibold_font() } else { ui_font() })
                                        .wrapping(text::Wrapping::None)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink1),
                                )
                                .width(Length::Fill)
                                .clip(true),
                                text(c.relative_time.clone())
                                    .size(10.5)
                                    .wrapping(text::Wrapping::None)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                            ]
                            .spacing(7)
                            .align_y(Alignment::Center),
                        )
                        .width(Length::Fill)
                        .padding([1, 6])
                        .style(flat_button(
                            if is_sel { p.brand_soft } else { Color::TRANSPARENT },
                            p.bg_tint_hover,
                            ink1,
                            8.0.into(),
                        ))
                        .on_press(Message::GitSelectCommit(c.full_hash.clone())),
                    );
                }

                left_col = left_col.push(
                    container(paper_scroll(gcol, p))
                        .padding(12)
                        .height(Length::Fill)
                        .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into())),
                );
            }

            // Right Diff / Commit Detail pane with colored unified diff lines
            let mut right_col = column![
                row![
                    ui_icon(UiIcon::Doc, 14.0, brand_deep),
                    text(if app.git.active_diff_title.is_empty() {
                        "选择左侧文件或提交查看 Diff"
                    } else {
                        app.git.active_diff_title.as_str()
                    })
                    .size(12.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                ]
                .spacing(7)
                .align_y(Alignment::Center),
            ]
            .spacing(10)
            .height(Length::Fill);

            if let Some(detail) = &app.git.selected_commit {
                right_col = right_col.push(
                    text(format!("{} · {} · {}", detail.hash, detail.author, detail.date))
                        .size(11.0)
                        .font(mono_font())
                        .color(brand_deep),
                );
                if !detail.files.is_empty() {
                    let mut frow = column![].spacing(3);
                    for (path, add, del) in detail.files.iter().take(15) {
                        frow = frow.push(
                            row![
                                text(path.clone())
                                    .size(11.0)
                                    .font(mono_font())
                                    .color(ink2)
                                    .width(Length::Fill),
                                text(format!("+{add}")).size(10.5).font(mono_font()).color(brand),
                                text(format!("-{del}")).size(10.5).font(mono_font()).color(coral),
                            ]
                            .spacing(6),
                        );
                    }
                    right_col = right_col.push(
                        container(paper_scroll(frow, p))
                            .padding(8)
                            .width(Length::Fill)
                            .max_height(104.0)
                            .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
                    );
                }
            }

            let diff_body: Element<'a, Message> = if app.git.active_diff_text.trim().is_empty() {
                container(
                    column![
                        ui_icon(UiIcon::Doc, 22.0, ink3),
                        text("点击左侧工作区变更文件或提交节点查看彩色 Diff")
                            .size(12.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    ]
                    .spacing(8)
                    .align_x(Alignment::Center),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| flat_surface(p.bg_paper, 14.0.into()))
                .into()
            } else {
                let mut dcol = column![].spacing(1);
                for line in app.git.active_diff_text.lines().take(360) {
                    let (fg, bg) = if line.starts_with("+++") || line.starts_with("---") {
                        (ink3, None)
                    } else if line.starts_with('+') {
                        (brand_deep, Some(p.brand_mist))
                    } else if line.starts_with('-') {
                        (coral, Some(p.coral_soft))
                    } else if line.starts_with("@@") {
                        (brand, Some(p.brand_soft))
                    } else {
                        (ink2, None)
                    };
                    let t = text(line.to_string())
                        .size(11.0)
                        .font(mono_font())
                        .shaping(text::Shaping::Advanced)
                        .color(fg);
                    if let Some(bg_c) = bg {
                        dcol = dcol.push(
                            container(t)
                                .width(Length::Fill)
                                .padding([1, 5])
                                .style(move |_| flat_surface(bg_c, 3.0.into())),
                        );
                    } else {
                        dcol = dcol.push(t);
                    }
                }
                container(paper_scroll(dcol, p))
                    .padding(12)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 14.0.into()))
                    .into()
            };

            right_col = right_col.push(diff_body);

            row![
                container(left_col).width(Length::FillPortion(5)).height(Length::Fill),
                container(right_col)
                    .width(Length::FillPortion(5))
                    .height(Length::Fill)
                    .padding(12)
                    .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into())),
            ]
            .spacing(12)
            .height(Length::Fill)
            .into()
        }
        GitTab::Files => {
            let active_path = app.git.active_file_path.as_str();
            let header_bar = row![
                ui_icon(UiIcon::Doc, 14.0, brand_deep),
                text(if active_path.is_empty() {
                    "点击左侧仓库文件树打开代码"
                } else {
                    active_path
                })
                .size(12.5)
                .font(semibold_font())
                .color(ink1),
                space::horizontal(),
                if !active_path.is_empty() {
                    Element::from(
                        button(
                            text("引用到 AI 对话 ↗")
                                .size(11.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(brand_deep),
                        )
                        .padding([4, 11])
                        .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, capsule_cut_radius()))
                        .on_press(Message::GitSendFileToChat(active_path.to_string())),
                    )
                } else {
                    space().into()
                },
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            container(
                column![
                    header_bar,
                    container(paper_scroll(
                        text(if app.git.active_file_text.is_empty() {
                            "在左侧文件树选择任意文件即可在此只读查看源码。".to_string()
                        } else {
                            app.git.active_file_text.chars().take(16000).collect::<String>()
                        })
                        .size(11.5)
                        .font(mono_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                        p,
                    ))
                    .padding(14)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 14.0.into())),
                ]
                .spacing(10)
                .height(Length::Fill),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(14)
            .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into()))
            .into()
        }
        GitTab::BranchesAndStash => {
            let mut bcol = column![
                text("本地分支")
                    .size(13.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            ]
            .spacing(6);
            let mut scol = column![
                row![
                    text("储藏 Stash")
                        .size(13.0)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    leaf_primary_btn("暂存当前改动", p, Message::GitStashPush),
                ]
                .align_y(Alignment::Center),
            ]
            .spacing(8);

            if let Some(snap) = &app.git.snapshot {
                for b in &snap.branches {
                    let is_cur = b == &snap.branch;
                    bcol = bcol.push(
                        container(
                            row![
                                leaf_dot(6.5, if is_cur { brand } else { rgba(p.ink_4) }),
                                text(b.clone())
                                    .size(12.0)
                                    .font(if is_cur { semibold_font() } else { mono_font() })
                                    .color(if is_cur { ink1 } else { ink2 }),
                                space::horizontal(),
                                if is_cur {
                                    Element::from(
                                        container(
                                            text("当前")
                                                .size(10.5)
                                                .font(semibold_font())
                                                .color(brand_deep),
                                        )
                                        .padding([2, 8])
                                        .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
                                    )
                                } else {
                                    Element::from(
                                        button(
                                            text("切换")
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
                                            capsule_cut_radius(),
                                        ))
                                        .on_press(Message::GitCheckout(b.clone())),
                                    )
                                },
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center),
                        )
                        .padding([8, 11])
                        .style(move |_| {
                            flat_surface(
                                if is_cur { p.brand_mist } else { p.bg_paper },
                                10.0.into(),
                            )
                        }),
                    );
                }

                if snap.stashes.is_empty() {
                    scol = scol.push(
                        container(
                            text("暂无储藏记录，点击右上角「暂存当前改动」可随时收起未提交修改。")
                                .size(12.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        )
                        .padding(16)
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
                    );
                } else {
                    for st in &snap.stashes {
                        scol = scol.push(
                            container(
                                row![
                                    text(format!("{} · {}", st.index, st.message))
                                        .size(12.0)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink1)
                                        .width(Length::Fill),
                                    button(text("应用").size(11.0).color(brand_deep))
                                        .padding([3, 8])
                                        .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 6.0.into()))
                                        .on_press(Message::GitStashApply(st.index.clone())),
                                    button(text("弹出").size(11.0).color(ink2))
                                        .padding([3, 8])
                                        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 6.0.into()))
                                        .on_press(Message::GitStashPop(st.index.clone())),
                                    button(text("删除").size(11.0).color(coral))
                                        .padding([3, 8])
                                        .style(flat_button(Color::TRANSPARENT, p.coral_soft, coral, 6.0.into()))
                                        .on_press(Message::GitStashDrop(st.index.clone())),
                                ]
                                .spacing(6)
                                .align_y(Alignment::Center),
                            )
                            .padding([9, 12])
                            .style(move |_| flat_surface(p.bg_paper, 11.0.into())),
                        );
                    }
                }
            }

            row![
                container(paper_scroll(bcol, p))
                    .width(Length::FillPortion(4))
                    .height(Length::Fill)
                    .padding(14)
                    .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into())),
                container(paper_scroll(scol, p))
                    .width(Length::FillPortion(6))
                    .height(Length::Fill)
                    .padding(14)
                    .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into())),
            ]
            .spacing(12)
            .height(Length::Fill)
            .into()
        }
    };

    let right_col = column![
        top_header,
        container(body)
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

    row![left_tree, right_col]
        .spacing(0)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

// =========================================================================
// 3. DAILY REPORT WORKBENCH
// =========================================================================
// G02 (T38) · DAILY REPORT PAGE (Pure-Paper React `daily-report/page.tsx` Parity)
// =========================================================================

fn daily_editor_style(bg: Color, p: Palette) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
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
                    text(nick)
                        .size(13.0)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    text(host_label)
                        .size(10.5)
                        .font(mono_font())
                        .color(ink3),
                ]
                .spacing(1),
            );
    } else {
        left_head = left_head.push(
            text("工作日报")
                .size(14.0)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        );
    }

    let center_tabs: Element<'a, Message> = if logged_in {
        let seg = |label: &'static str, active: bool, target: DailyReportTab| {
            button(
                text(label)
                    .size(12.5)
                    .font(if active { bold_font() } else { semibold_font() })
                    .shaping(text::Shaping::Advanced)
                    .color(if active { ink1 } else { ink3 }),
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
                        text("登录日报系统")
                            .size(16.0)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        text("使用公司日报服务的账号密码或个人 Token 登录")
                            .size(12.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    ]
                    .spacing(2),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
                daily_input_field("服务地址", "https://...", &app.daily.auth_url, DailyField::BaseUrl, p),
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
                        text("填报日期")
                            .size(10.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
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
                    container(
                        text(if is_update {
                            "当日已有日报 · 提交将更新"
                        } else {
                            "当日尚未提交"
                        })
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(if is_update { brand_deep } else { ink2 }),
                    )
                    .padding([6, 11])
                    .style(move |_| {
                        flat_surface(
                            if is_update { p.brand_soft } else { p.bg_paper },
                            999.0.into(),
                        )
                    }),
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
                    text("所属项目与工作内容")
                        .size(13.0)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    text(if catalog.is_empty() {
                        "可自由输入项目名".into()
                    } else {
                        format!("共 {} 个可选项目", catalog.len())
                    })
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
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
                .push(
                    text("今日工作内容（任务 / 完成情况 / 进度%）")
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                )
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
            let mut ot_row = row![
                text("加班")
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(5)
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

            let mut lv_row = row![
                text("请假")
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(5)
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
                text("遇到的问题")
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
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
                text("备注 / 明日计划")
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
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
                    text(month_title)
                        .size(13.5)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    button(text("‹").size(14.0).font(bold_font()).color(ink2))
                        .padding([2, 8])
                        .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 8.0.into()))
                        .on_press(Message::DailyReportShiftMonth(-1)),
                    button(text("›").size(14.0).font(bold_font()).color(ink2))
                        .padding([2, 8])
                        .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 8.0.into()))
                        .on_press(Message::DailyReportShiftMonth(1)),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                row![
                    text(format!("已填 {filled_days} 天"))
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                    if missed_days > 0 {
                        Element::from(
                            text(format!("· 漏填 {missed_days}"))
                                .size(11.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(coral),
                        )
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
                    text("本月我的日报")
                        .size(13.0)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    container(
                        text(format!("{reports_count} 条"))
                            .size(10.5)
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
                    hist_col = hist_col.push(
                        text("本月还没有已提交的日报。")
                            .size(12.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    );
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
            .width(Length::Fixed(318.0))
            .height(Length::Fill);

            row![left_form, right_rail]
                .spacing(14)
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        }
        DailyReportTab::Guide => {
            let guide_path = snap.map(|s| s.guide_path.as_str()).unwrap_or("");
            let guide_head = container(
                row![
                    column![
                        text("写作规范（guide.md）")
                            .size(14.5)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        text("AI 生成日报前会自动读取这份规范，保持团队统一口径。")
                            .size(12.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    ]
                    .spacing(2),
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
                            let sz = match level {
                                1 => 18.0,
                                2 => 15.5,
                                _ => 13.5,
                            };
                            preview_col = preview_col.push(
                                text(h)
                                    .size(sz)
                                    .font(bold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink1),
                            );
                        }
                        MdBlock::Paragraph(txt) => {
                            preview_col = preview_col.push(
                                text(txt)
                                    .size(13.0)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink2),
                            );
                        }
                        MdBlock::ListItem { marker, text: txt, .. } => {
                            let lead: Element<'a, Message> = if marker == "-" || marker == "*" || marker == "•" {
                                container(leaf_dot(5.0, brand))
                                    .padding(Padding { top: 6.0, ..Padding::ZERO })
                                    .into()
                            } else {
                                text(marker)
                                    .size(12.5)
                                    .font(mono_font())
                                    .color(brand_deep)
                                    .into()
                            };
                            preview_col = preview_col.push(
                                row![
                                    lead,
                                    text(txt)
                                        .size(13.0)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink2),
                                ]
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

            let mut guide_col = column![
                guide_head,
                row![editor_pane, preview_pane]
                    .spacing(14)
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
        text(count.to_string())
            .size(13.0)
            .font(bold_font())
            .color(rgba(p.ink_1)),
        text(label)
            .size(11.5)
            .shaping(text::Shaping::Advanced)
            .color(rgba(p.ink_3)),
    ]
    .spacing(3)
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
        text(label)
            .size(11.0)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(rgba(p.ink_3)),
        container(input)
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
    ]
    .spacing(4)
    .into()
}

// =========================================================================
// G04 (T24–T25) · DOCK #2 WORKBENCH SHELL + `SkillWorkbench` (历史编排与技能)
// =========================================================================

/// Dock #2 top-level shell mirroring React `App.tsx:452-510`:
/// Top 46px segmented switcher (`历史编排与技能` | `架构蓝图与最短路径`) + body.
pub fn view_workbench_shell<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let mode = app.workbench_mode;
    let mode_btn = |label: &'static str, target: WorkbenchMode| {
        let active = mode == target;
        button(
            text(label)
                .size(12.5)
                .font(if active { bold_font() } else { semibold_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { ink1 } else { ink3 }),
        )
        .padding([5, 14])
        .style(flat_button(
            if active { p.bg_paper } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink1,
            999.0.into(),
        ))
        .on_press(Message::SelectWorkbenchMode(target))
    };

    let tabs = container(
        row![
            mode_btn("历史编排与技能", WorkbenchMode::Flows),
            mode_btn("架构蓝图与最短路径", WorkbenchMode::Blueprint),
        ]
        .spacing(2),
    )
    .padding(3)
    .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into()));

    let hint = match mode {
        WorkbenchMode::Flows => "查看历史会话编排代码，或一键提炼为架构蓝图最短路径",
        WorkbenchMode::Blueprint => "代码表示蓝图 · 架构画布 + 从历史会话提炼的可复用最短路径",
    };

    let top_bar = container(
        row![
            tabs,
            space().width(Length::Fixed(14.0)),
            text(hint)
                .size(11.5)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            space::horizontal(),
            if mode == WorkbenchMode::Flows {
                Element::from(
                    button(
                        text("刷新草稿")
                            .size(11.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([5, 11])
                    .style(flat_button(
                        p.brand_soft,
                        p.bg_tint_hover,
                        brand_deep,
                        999.0.into(),
                    ))
                    .on_press(Message::SkillWbLoadDrafts),
                )
            } else {
                Element::from(space().width(0))
            },
        ]
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .height(Length::Fixed(46.0))
    .width(Length::Fill)
    .padding(Padding::from([0, 18]))
    .align_y(Alignment::Center);

    let body = match mode {
        WorkbenchMode::Blueprint => view_blueprint(app, p),
        WorkbenchMode::Flows => view_skill_workbench(app, p),
    };

    column![top_bar, body]
        .spacing(0)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// Pure-Paper `SkillWorkbench` (`frontend/src/components/SkillWorkbench.tsx`):
/// Left grouped session rail + Right turn/program code comparison (`原始流程 | 当前草稿 | 查看差异`)
/// + Distill to Blueprint + Create/Open Draft Companion Chat.
fn view_skill_workbench<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let wb = &app.skill_wb;
    let q = wb.query.trim().to_lowercase();

    // Draft lookup by source_task so sessions with existing drafts show a badge
    let draft_task_ids: std::collections::HashSet<&str> = wb
        .drafts
        .iter()
        .filter(|d| !d.source_task.is_empty())
        .map(|d| d.source_task.as_str())
        .collect();
    let hidden_chat_ids: std::collections::HashSet<&str> = wb
        .drafts
        .iter()
        .filter_map(|d| d.chat_task.as_deref())
        .collect();

    // 1. Left Session Rail (248px, bg_tint_panel)
    let mut rail_list = column![].spacing(4).width(Length::Fill);

    let visible_tasks: Vec<&crate::kernel::TaskItem> = app
        .tasks
        .iter()
        .filter(|t| !t.archived && !hidden_chat_ids.contains(t.task_id.as_str()))
        .filter(|t| {
            if q.is_empty() {
                return true;
            }
            t.title
                .as_deref()
                .unwrap_or("")
                .to_lowercase()
                .contains(&q)
                || t.prompt.to_lowercase().contains(&q)
                || t.workspace
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&q)
        })
        .take(50)
        .collect();

    if visible_tasks.is_empty() {
        rail_list = rail_list.push(
            container(
                text(if q.is_empty() {
                    "还没有历史会话"
                } else {
                    "没有匹配的会话"
                })
                .size(12.0)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            )
            .padding([16, 8]),
        );
    } else {
        for t in &visible_tasks {
            let is_sel = wb.selected_task_id.as_deref() == Some(t.task_id.as_str());
            let has_draft = draft_task_ids.contains(t.task_id.as_str());
            let raw = t
                .title
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(t.prompt.as_str());
            let clean: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
            let short: String = {
                let mut units = 0usize;
                let mut out = String::new();
                for ch in clean.chars() {
                    let w = if ch.is_ascii() { 1 } else { 2 };
                    if units + w > 24 {
                        out.push('…');
                        break;
                    }
                    units += w;
                    out.push(ch);
                }
                if out.is_empty() {
                    "未命名会话".into()
                } else {
                    out
                }
            };
            let rel = compact_relative_time(t.updated_at.max(t.created_at));
            let ws_tag = t
                .workspace
                .as_deref()
                .filter(|w| !w.trim().is_empty())
                .map(workspace_basename)
                .unwrap_or_else(|| "普通聊天".into());

            let mut meta_row = row![
                text(format!("{rel} · {ws_tag}"))
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink4),
                space::horizontal(),
            ]
            .spacing(4)
            .align_y(Alignment::Center);

            if has_draft {
                meta_row = meta_row.push(
                    container(
                        text("草稿")
                            .size(9.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([1, 6])
                    .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
                );
            }

            rail_list = rail_list.push(
                button(
                    column![
                        row![
                            leaf_dot(5.5, if is_sel { brand } else { ink4 }),
                            text(short)
                                .size(12.0)
                                .font(if is_sel { bold_font() } else { ui_font() })
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(if is_sel { ink1 } else { ink2 }),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                        meta_row,
                    ]
                    .spacing(3),
                )
                .width(Length::Fill)
                .padding([8, 10])
                .style(flat_button(
                    if is_sel { p.brand_mist } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink1,
                    10.0.into(),
                ))
                .on_press(Message::SkillWbSelectTask(t.task_id.clone())),
            );
        }
    }

    // Workbench-hosted plugin page shortcut (`工作日报`) matching React `WORKBENCH_PAGES`
    rail_list = rail_list.push(space().height(Length::Fixed(10.0)));
    rail_list = rail_list.push(
        text("插件页")
            .size(11.0)
            .font(bold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink3),
    );
    rail_list = rail_list.push(
        button(
            row![
                dock_icon(DockIcon::Plugins, 14.0, brand_deep),
                text("工作日报")
                    .size(12.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                space::horizontal(),
                text("↗").size(11.0).color(ink3),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([8, 10])
        .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 10.0.into()))
        .on_press(Message::OpenPluginPage(Some("daily-report".into()))),
    );

    let left_rail = container(
        column![
            row![
                text("历史会话")
                    .size(13.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                space::horizontal(),
                text(format!("{}", visible_tasks.len()))
                    .size(11.0)
                    .font(mono_font())
                    .color(ink4),
            ]
            .align_y(Alignment::Center),
            container(
                row![
                    ui_icon(UiIcon::Search, 13.0, ink3),
                    text_input("搜索会话标题与内容…", &wb.query)
                        .on_input(Message::SkillWbQueryChanged)
                        .size(12.0)
                        .padding([5, 4])
                        .style(borderless_input(p)),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(Padding::from([1, 8]))
            .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
            paper_scroll(rail_list, p)
                .width(Length::Fill)
                .height(Length::Fill),
        ]
        .spacing(10)
        .height(Length::Fill),
    )
    .width(Length::Fixed(248.0))
    .height(Length::Fill)
    .padding(14)
    .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()));

    // 2. Main Right Panel
    let sel_task = wb
        .selected_task_id
        .as_deref()
        .and_then(|id| app.tasks.iter().find(|t| t.task_id == id));

    let main_pane: Element<'a, Message> = if let Some(task) = sel_task {
        let task_id = task.task_id.clone();
        let title = task
            .title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(task.prompt.as_str());
        let clean_title: String = title.split_whitespace().collect::<Vec<_>>().join(" ");
        let short_title: String = if clean_title.chars().count() > 48 {
            format!("{}…", clean_title.chars().take(47).collect::<String>())
        } else {
            clean_title
        };
        let ws_badge = task
            .workspace
            .as_deref()
            .filter(|w| !w.trim().is_empty())
            .map(workspace_basename)
            .unwrap_or_else(|| "普通聊天".into());

        // Session header
        let session_header = container(
            row![
                ui_icon(UiIcon::Doc, 16.0, brand_deep),
                column![
                    text(short_title)
                        .size(14.5)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    text(ws_badge)
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(2),
                space::horizontal(),
                button(
                    text("打开原会话 ↗")
                        .size(12.0)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .padding([6, 12])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 999.0.into()))
                .on_press(Message::CodeChatOpenInMain(task_id.clone())),
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .padding(Padding::from([12, 16]))
        .style(move |_| flat_surface(p.bg_tint_solid, 16.0.into()));

        // Programs / Draft code area
        let content_area: Element<'a, Message> = if wb.loading_programs {
            container(
                text("正在读取本会话的编排代码记录…")
                    .size(13.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
        } else if !wb.load_error.is_empty() {
            container(
                text(format!("读取流程记录失败：{}", wb.load_error))
                    .size(12.5)
                    .shaping(text::Shaping::Advanced)
                    .color(coral),
            )
            .padding(20)
            .into()
        } else if wb.programs.is_empty() && wb.draft_files.is_empty() {
            container(
                container(
                    column![
                        ui_icon(UiIcon::Code, 24.0, ink3),
                        text("这个会话没有运行过流程代码")
                            .size(14.0)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        text("直接回答或在对话里直接用工具完成的工作不会留下流程代码；也可以直接一键提炼到架构蓝图。")
                            .size(12.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                        row![
                            leaf_primary_btn(
                                "提炼到架构蓝图 ↗",
                                p,
                                Message::SkillWbDistillToBlueprint(task_id.clone()),
                            ),
                        ]
                        .spacing(10),
                    ]
                    .spacing(10)
                    .align_x(Alignment::Center),
                )
                .width(Length::Fixed(440.0))
                .padding(24)
                .style(move |_| flat_surface(p.bg_tint_solid, arch_radius())),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
        } else {
            let active_idx = wb
                .selected_turn_idx
                .min(wb.programs.len().saturating_sub(1));
            let active_turn = wb.programs.get(active_idx);
            let active_draft = wb.active_draft_id.as_deref().and_then(|did| {
                wb.drafts.iter().find(|d| d.id == did)
            });

            // Turn switcher pills
            let mut turn_row = row![
                text(format!("流程代码 · 共 {} 轮", wb.programs.len()))
                    .size(12.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            ]
            .spacing(6)
            .align_y(Alignment::Center);
            for (idx, (turn_no, _)) in wb.programs.iter().take(10).enumerate() {
                let is_cur = idx == active_idx && wb.selected_file_path.is_none();
                turn_row = turn_row.push(
                    button(
                        text(format!("第 {turn_no} 轮"))
                            .size(11.5)
                            .font(if is_cur { bold_font() } else { semibold_font() })
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(if is_cur { brand_deep } else { ink3 }),
                    )
                    .padding([4, 10])
                    .style(flat_button(
                        if is_cur { p.brand_soft } else { p.bg_tint_solid },
                        p.bg_tint_hover,
                        ink1,
                        999.0.into(),
                    ))
                    .on_press(Message::SkillWbSelectTurn(idx)),
                );
            }

            // Pick original vs draft text
            let active_file = wb.selected_file_path.as_deref().and_then(|fp| {
                wb.draft_files.iter().find(|f| f.path == fp)
            }).or_else(|| wb.draft_files.first());

            let original_src = active_file
                .and_then(|f| f.original.as_deref())
                .or_else(|| active_turn.map(|(_, s)| s.as_str()))
                .unwrap_or("");
            let draft_src = active_file
                .map(|f| f.current.as_str())
                .unwrap_or(original_src);
            let has_draft = active_draft.is_some();

            let code_tab = if !has_draft {
                SkillCodeTab::Original
            } else {
                wb.code_tab
            };
            let displayed_src = match code_tab {
                SkillCodeTab::Original => original_src,
                SkillCodeTab::Draft => draft_src,
                SkillCodeTab::Diff => draft_src,
            };

            let code_tab_btn = |label: &'static str, target: SkillCodeTab, enabled: bool| {
                let active = code_tab == target;
                let mut b = button(
                    text(label)
                        .size(12.0)
                        .font(if active { bold_font() } else { semibold_font() })
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(if !enabled {
                            ink4
                        } else if active {
                            ink1
                        } else {
                            ink3
                        }),
                )
                .padding([5, 12])
                .style(flat_button(
                    if active { p.bg_paper } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink1,
                    999.0.into(),
                ));
                if enabled {
                    b = b.on_press(Message::SkillWbSelectCodeTab(target));
                }
                b
            };

            let diff_lines = if has_draft {
                compute_diff_render_lines(original_src, draft_src)
            } else {
                Vec::new()
            };
            let added_cnt = diff_lines
                .iter()
                .filter(|l| l.kind == DiffLineKind::Added)
                .count();
            let del_cnt = diff_lines
                .iter()
                .filter(|l| l.kind == DiffLineKind::Deleted)
                .count();

            // Code Panel Action Row
            let mut action_row = row![
                container(
                    row![
                        code_tab_btn("原始流程", SkillCodeTab::Original, true),
                        code_tab_btn("当前草稿", SkillCodeTab::Draft, has_draft),
                        code_tab_btn("查看差异", SkillCodeTab::Diff, has_draft),
                    ]
                    .spacing(2),
                )
                .padding(3)
                .style(move |_| flat_surface(p.bg_tint_hover, 999.0.into())),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            if has_draft && (added_cnt > 0 || del_cnt > 0) {
                action_row = action_row.push(
                    container(
                        row![
                            text(format!("+{added_cnt}"))
                                .size(11.0)
                                .font(mono_font())
                                .color(brand_deep),
                            text(format!("-{del_cnt}"))
                                .size(11.0)
                                .font(mono_font())
                                .color(coral),
                        ]
                        .spacing(5),
                    )
                    .padding([3, 8])
                    .style(move |_| flat_surface(p.bg_paper, 999.0.into())),
                );
            }

            action_row = action_row.push(space::horizontal());
            action_row = action_row.push(
                button(
                    text("复制代码")
                        .size(11.5)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .padding([5, 11])
                .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 999.0.into()))
                .on_press(Message::CopyToClipboard(
                    displayed_src.to_string(),
                    "已复制流程代码".into(),
                )),
            );
            action_row = action_row.push(
                button(
                    text("提炼到蓝图")
                        .size(11.5)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .padding([5, 11])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 999.0.into()))
                .on_press(Message::SkillWbDistillToBlueprint(task_id.clone())),
            );

            if let Some(d) = active_draft {
                action_row = action_row.push(leaf_primary_btn(
                    "伴随 AI 改草稿",
                    p,
                    Message::SkillWbOpenDraftChat(d.id.clone()),
                ));
            } else {
                action_row = action_row.push(leaf_primary_btn(
                    if wb.creating_draft {
                        "正在创建…"
                    } else {
                        "创建技能草稿"
                    },
                    p,
                    Message::SkillWbCreateDraft(task_id.clone()),
                ));
            }

            // Optional draft file pills when multiple files exist
            let mut code_card_col = column![action_row].spacing(10).height(Length::Fill);
            if wb.draft_files.len() > 1 {
                let mut frow = row![
                    text("草稿文件:")
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(6)
                .align_y(Alignment::Center);
                for f in wb.draft_files.iter().take(8) {
                    let is_f = active_file.map(|af| af.path == f.path).unwrap_or(false);
                    frow = frow.push(
                        button(
                            text(f.path.clone())
                                .size(11.0)
                                .font(mono_font())
                                .color(if is_f { brand_deep } else { ink2 }),
                        )
                        .padding([3, 9])
                        .style(flat_button(
                            if is_f { p.brand_soft } else { p.bg_paper },
                            p.bg_tint_hover,
                            ink1,
                            8.0.into(),
                        ))
                        .on_press(Message::SkillWbSelectFile(Some(f.path.clone()))),
                    );
                }
                code_card_col = code_card_col.push(frow);
            }

            // Code or Diff Body
            let viewer_col: Element<'a, Message> = if code_tab == SkillCodeTab::Diff {
                let mut dcol = column![].spacing(1).width(Length::Fill);
                if diff_lines.is_empty() {
                    dcol = dcol.push(
                        container(
                            text("当前草稿与原始流程代码一致，暂无改动差异。点击右上角「伴随 AI 改草稿」让 AI 整理成可复用技能。")
                                .size(12.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        )
                        .padding(18),
                    );
                } else {
                    for dl in diff_lines.iter().take(400) {
                        let (row_bg, prefix, fg) = match dl.kind {
                            DiffLineKind::Added => (p.brand_soft, "+", brand_deep),
                            DiffLineKind::Deleted => (p.coral_soft, "-", coral),
                            DiffLineKind::HunkHeader => (p.bg_tint_solid, "@@", ink3),
                            DiffLineKind::Context => (Color::TRANSPARENT, " ", ink2),
                        };
                        let ln = dl
                            .new_no
                            .or(dl.old_no)
                            .map(|n| format!("{n:>4}"))
                            .unwrap_or_else(|| "    ".into());
                        dcol = dcol.push(
                            container(
                                row![
                                    text(ln).size(11.0).font(mono_font()).color(ink4),
                                    text(prefix).size(11.5).font(mono_font()).color(fg),
                                    text(dl.text.clone()).size(11.5).font(mono_font()).color(fg),
                                ]
                                .spacing(8),
                            )
                            .width(Length::Fill)
                            .padding([2, 10])
                            .style(move |_| flat_surface(row_bg, 4.0.into())),
                        );
                    }
                }
                paper_scroll(dcol, p)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into()
            } else {
                let mut lines_col = column![].spacing(2).width(Length::Fill);
                for (i, line) in displayed_src.lines().take(500).enumerate() {
                    lines_col = lines_col.push(
                        row![
                            text(format!("{:>4}", i + 1))
                                .size(11.0)
                                .font(mono_font())
                                .color(ink4),
                            text(line.to_string())
                                .size(12.0)
                                .font(mono_font())
                                .color(ink1),
                        ]
                        .spacing(12),
                    );
                }
                paper_scroll(lines_col, p)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into()
            };

            code_card_col = code_card_col.push(
                container(viewer_col)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .padding(10)
                    .style(move |_| flat_surface(p.bg_paper, 14.0.into())),
            );

            let code_card = container(code_card_col)
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(14)
                .style(move |_| flat_surface(p.bg_tint_solid, 18.0.into()));

            column![turn_row, code_card]
                .spacing(10)
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        };

        container(
            column![session_header, content_area]
                .spacing(12)
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::from([10, 18]))
        .into()
    } else {
        // Centered Empty Hero matching React `SkillWorkbench.tsx:307`
        let card = container(
            column![
                container(ui_icon(UiIcon::Code, 22.0, brand_deep))
                    .width(Length::Fixed(46.0))
                    .height(Length::Fixed(46.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(move |_| flat_surface(p.brand_soft, leaf_stamp_radius())),
                text("选择一个历史会话")
                    .size(16.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text("查看它运行过的编排流程代码与改动差异，或一键创建技能草稿、提炼为架构蓝图最短路径。")
                    .size(12.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(10)
            .align_x(Alignment::Center),
        )
        .width(Length::Fixed(460.0))
        .padding(28)
        .style(move |_| flat_surface(p.bg_tint_solid, arch_radius()));

        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
    };

    row![left_rail, main_pane]
        .spacing(0)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}
