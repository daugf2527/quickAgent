//! Built-in Engineering Workbenches in Pure-Paper Flat Poster Style:
//! 1. Blueprint Workbench (interactive Canvas + MiniMap + Inspector + Playbooks + Inbox)
//! 2. Git Workbench (Commit Graph Canvas + Working Tree Stage/Commit/Branch/Stash + Recursive Files)
//! 3. Daily Report Workbench (Monthly Calendar + History Load/Update + 3-Part Editor + Guide + Auth)

use crate::kernel::KgGraph;
use crate::state::*;
use crate::theme::*;
use crate::views::{
    mono_font, semibold_font,
};
use iced::mouse;
use iced::widget::canvas::{self, Geometry, Path, Stroke};
use iced::{
    Color, Point, Rectangle,
    Renderer, Size, Theme,
};


// =========================================================================
// PHASE 5 (T24–T29) · BLUEPRINT WORKBENCH (Aligned to `builtin_plugins/blueprint/page.tsx`)
// =========================================================================

pub(super) struct BlueprintCanvas<'a> {
    pub(super) graph: &'a KgGraph,
    pub(super) selected_id: Option<&'a str>,
    pub(super) highlight_turn: Option<&'a FlowBlueprintHighlight>,
    pub(super) zoom: f32,
    pub(super) pan_x: f32,
    pub(super) pan_y: f32,
    pub(super) scope_query: &'a str,
    pub(super) scope_namespace: &'a str,
    pub(super) p: Palette,
}

#[derive(Default)]
pub(super) struct BlueprintCanvasState {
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

    fn provenance_matches(&self, entries: &[crate::kernel::BlueprintProvenance]) -> bool {
        self.highlight_turn.is_some_and(|highlight| {
            entries.iter().any(|item| {
                item.task_id == highlight.task_id && item.turn == highlight.turn
            })
        })
    }

    fn node_matches_scope(&self, n: &crate::kernel::KgNode) -> bool {
        let q = self.scope_query.trim().to_ascii_lowercase();
        let ns = self.scope_namespace.trim().to_ascii_lowercase();
        let ns_ok = ns.is_empty() || n.namespace.to_ascii_lowercase().contains(&ns);
        let q_ok = q.is_empty()
            || n.name.to_ascii_lowercase().contains(&q)
            || n.id.to_ascii_lowercase().contains(&q)
            || n.namespace.to_ascii_lowercase().contains(&q)
            || n.entity_kind.as_deref().unwrap_or(&n.kind).to_ascii_lowercase().contains(&q)
            || n.domain.to_ascii_lowercase().contains(&q)
            || n.tags.iter().any(|tag| tag.to_ascii_lowercase().contains(&q))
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
                let turn_match = self.provenance_matches(&e.provenance);
                let connected = turn_match || self.selected_id.is_some_and(|sid| {
                    sid == e.source_entity.as_str() || sid == e.target_entity.as_str()
                });
                let focused = self.selected_id.is_some() || self.highlight_turn.is_some();
                let base_alpha = if !focused || connected { 0.92 } else { 0.12 };
                let edge_color = if turn_match {
                    Color::from_rgba8(self.p.ochre[0], self.p.ochre[1], self.p.ochre[2], base_alpha)
                } else {
                    match e.relation.to_ascii_lowercase().as_str() {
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
                    }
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
                let rel_label = if !e.label.trim().is_empty() && e.label.to_ascii_lowercase() != e.relation.to_ascii_lowercase() {
                    e.label.as_str()
                } else { crate::kernel::kg_relation_label(&e.relation) };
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
                let turn_match = self.provenance_matches(&n.provenance);
                let in_scope = self.node_matches_scope(n);
                let is_js = n.source_kind == "js";
                let bg = if turn_match {
                    self.p.ochre_soft
                } else if sel {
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

                if sel || turn_match {
                    frame.stroke(
                        &card,
                        Stroke::default()
                            .with_width(if turn_match { 2.2 } else { 1.6 })
                            .with_color(if turn_match { rgba(self.p.ochre) } else { rgba(self.p.brand) }),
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

                // Row 2: entity kind and namespace; tags stay on a separate scan line.
                let clip_text = |s: &str, max_chars: usize| -> String {
                    if s.chars().count() <= max_chars {
                        s.to_owned()
                    } else {
                        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
                        out.push('…');
                        out
                    }
                };
                let kind = n.entity_kind.as_deref().unwrap_or(&n.kind);
                let kind_label = crate::kernel::kg_kind_label(kind);
                let kind_color = match kind.to_ascii_lowercase().as_str() {
                    "document" | "dataset" => rgba(self.p.brand_deep),
                    "policy" | "decision" => rgba(self.p.ochre),
                    "host" | "incident" => rgba(self.p.coral),
                    _ => rgba(self.p.brand),
                };
                let pill_w = (kind_label.chars().count() as f32 * 9.0 + 13.0) * z;
                frame.fill(&Path::rounded_rectangle(Point::new(x + 18.0 * z, y + 30.0 * z), Size::new(pill_w, 16.0 * z), (5.0 * z).into()), self.p.bg_tint_solid);
                frame.fill_text(canvas::Text { content: kind_label.into(), position: Point::new(x + 21.0 * z, y + 32.0 * z), color: kind_color, size: (9.2 * z).into(), font: semibold_font(), ..canvas::Text::default() });
                let ns_line = match n.extends.as_deref().filter(|s| !s.is_empty()) {
                    Some(ext) => format!("{} ◆ {}", n.namespace, ext),
                    None => n.namespace.clone(),
                };
                frame.fill_text(canvas::Text { content: clip_text(&ns_line, 24), position: Point::new(x + (24.0 + pill_w) * z, y + 32.0 * z), color: rgba(self.p.ink_3), size: (8.8 * z).into(), font: mono_font(), ..canvas::Text::default() });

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

                if !n.tags.is_empty() {
                    frame.fill_text(canvas::Text { content: clip_text(&n.tags.join(" · "), 30), position: Point::new(x + 18.0 * z, y + 67.0 * z), color: kind_color, size: (9.0 * z).into(), font: mono_font(), ..canvas::Text::default() });
                }

                // Row 4: Bottom metadata
                let mut meta_parts = vec![format!("{} 锚点", n.anchors.len())];
                if !n.ports.is_empty() {
                    meta_parts.push(format!("{} 方法", n.ports.len()));
                }
                if !n.rules.is_empty() {
                    meta_parts.push(format!("{} 红线", n.rules.len()));
                }
                frame.fill_text(canvas::Text {
                    content: meta_parts.join(" · "),
                    position: Point::new(x + 18.0 * z, y + 87.0 * z),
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
                    } else if self.provenance_matches(&n.provenance) {
                        rgba(self.p.ochre)
                    } else {
                        rgba(self.p.brand)
                    },
                );
            }
        }

        vec![frame.into_geometry()]
    }
}

