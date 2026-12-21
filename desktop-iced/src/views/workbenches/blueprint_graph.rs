//! Blueprint Knowledge Graph Canvas in Unreal Blueprint / Modern Node-Graph Style:
//! - Dark blueprint drafting board with crisp minor/major engineering grid
//! - Color-coded header cards with port pins (`in` / `out` / `extends` / `calls`)
//! - Smooth glowing port-to-port Bezier curves (non-overlapping layered layout)
//! - Bottom-left legend pill + aspect-preserving proportional dark MiniMap with live viewport box

use crate::kernel::{
    BLUEPRINT_CARD_H, BLUEPRINT_CARD_W, KgGraph, KgNode, auto_layout_blueprint_nodes,
    blueprint_nodes_need_layout,
};
use crate::state::*;
use crate::theme::*;
use crate::views::{mono_font, semibold_font, ui_font};
use iced::mouse;
use iced::widget::canvas::{self, Geometry, Path, Stroke};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};
use std::collections::HashMap;

pub(super) struct BlueprintCanvas<'a> {
    pub(super) graph: &'a KgGraph,
    pub(super) selected_id: Option<&'a str>,
    pub(super) highlight_turn: Option<&'a FlowBlueprintHighlight>,
    pub(super) zoom: f32,
    pub(super) pan_x: f32,
    pub(super) pan_y: f32,
    pub(super) scope_query: &'a str,
    pub(super) scope_namespace: &'a str,
    pub(super) tone: PaperTone,
    #[allow(dead_code)]
    pub(super) p: Palette,
}

#[derive(Clone, Copy)]
struct GraphTheme {
    board_bg: Color,
    board_border: Color,
    minor_grid: Color,
    major_grid: Color,
    card_body_bg: Color,
    card_dim_bg: Color,
    card_border: Color,
    card_shadow: Color,
    header_text: Color,
    kind_badge_bg: Color,
    chip_bg: Color,
    chip_text: Color,
    rule_bg: Color,
    rule_text: Color,
    text_body: Color,
    text_muted: Color,
    divider_col: Color,
    sel_border: Color,
    sel_halo: Color,
    turn_border: Color,
    turn_halo: Color,
    edge_extends: (u8, u8, u8),
    edge_calls: (u8, u8, u8),
    edge_guards: (u8, u8, u8),
    edge_semantic: (u8, u8, u8),
    edge_turn: (u8, u8, u8),
    edge_active_alpha: f32,
    edge_dim_alpha: f32,
    edge_glow_alpha: f32,
    pin_in_active: Color,
    pin_in_idle: Color,
    pin_out_active: Color,
    pin_out_leaf: Color,
    hud_bg: Color,
    hud_border: Color,
    hud_text: Color,
    minimap_vp_stroke: Color,
    minimap_vp_fill: Color,
}

impl GraphTheme {
    fn for_tone(tone: PaperTone) -> Self {
        match tone {
            PaperTone::PureWhite => Self {
                board_bg: Color::from_rgb8(0xFF, 0xFF, 0xFF),
                board_border: Color::TRANSPARENT,
                minor_grid: Color::from_rgba8(0x94, 0xA3, 0xB8, 0.24),
                major_grid: Color::from_rgba8(0x94, 0xA3, 0xB8, 0.34),
                card_body_bg: Color::from_rgb8(0xFF, 0xFF, 0xFF),
                card_dim_bg: Color::from_rgb8(0xF8, 0xFA, 0xFB),
                card_border: Color::from_rgba8(0x0F, 0x17, 0x2A, 0.09),
                card_shadow: Color::from_rgba8(0x0F, 0x17, 0x2A, 0.055),
                header_text: Color::from_rgb8(0x11, 0x18, 0x27),
                kind_badge_bg: Color::from_rgba8(0x0F, 0x17, 0x2A, 0.05),
                chip_bg: Color::TRANSPARENT,
                chip_text: Color::from_rgb8(0x64, 0x74, 0x8B),
                rule_bg: Color::TRANSPARENT,
                rule_text: Color::from_rgb8(0xB4, 0x53, 0x09),
                text_body: Color::from_rgb8(0x33, 0x41, 0x55),
                text_muted: Color::from_rgb8(0x64, 0x74, 0x8B),
                divider_col: Color::from_rgba8(0x0F, 0x17, 0x2A, 0.06),
                sel_border: Color::from_rgb8(0x1D, 0x9E, 0x75),
                sel_halo: Color::from_rgba8(0x1D, 0x9E, 0x75, 0.16),
                turn_border: Color::from_rgb8(0xD9, 0x77, 0x06),
                turn_halo: Color::from_rgba8(0xD9, 0x77, 0x06, 0.20),
                edge_extends: (0x1D, 0x9E, 0x75),
                edge_calls: (0xD9, 0x77, 0x06),
                edge_guards: (0xE1, 0x1D, 0x48),
                edge_semantic: (0x64, 0x74, 0x8B),
                edge_turn: (0xD9, 0x77, 0x06),
                edge_active_alpha: 0.90,
                edge_dim_alpha: 0.44,
                edge_glow_alpha: 0.14,
                pin_in_active: Color::from_rgb8(0x1D, 0x9E, 0x75),
                pin_in_idle: Color::from_rgb8(0xCB, 0xD5, 0xE1),
                pin_out_active: Color::from_rgb8(0x1D, 0x9E, 0x75),
                pin_out_leaf: Color::from_rgb8(0xCB, 0xD5, 0xE1),
                hud_bg: Color::from_rgba8(0xFF, 0xFF, 0xFF, 0.96),
                hud_border: Color::from_rgba8(0x0F, 0x17, 0x2A, 0.08),
                hud_text: Color::from_rgb8(0x47, 0x55, 0x69),
                minimap_vp_stroke: Color::from_rgb8(0x1D, 0x9E, 0x75),
                minimap_vp_fill: Color::from_rgba8(0x1D, 0x9E, 0x75, 0.08),
            },
            PaperTone::WarmCotton => Self {
                board_bg: Color::from_rgb8(0xFA, 0xF8, 0xF3),
                board_border: Color::TRANSPARENT,
                minor_grid: Color::from_rgba8(0x8B, 0x73, 0x55, 0.22),
                major_grid: Color::from_rgba8(0x8B, 0x73, 0x55, 0.30),
                card_body_bg: Color::from_rgb8(0xFF, 0xFD, 0xF8),
                card_dim_bg: Color::from_rgb8(0xF7, 0xF3, 0xEA),
                card_border: Color::from_rgba8(0x3C, 0x30, 0x1E, 0.10),
                card_shadow: Color::from_rgba8(0x3C, 0x30, 0x1E, 0.06),
                header_text: Color::from_rgb8(0x29, 0x25, 0x24),
                kind_badge_bg: Color::from_rgba8(0x29, 0x25, 0x24, 0.06),
                chip_bg: Color::TRANSPARENT,
                chip_text: Color::from_rgb8(0x78, 0x71, 0x6C),
                rule_bg: Color::TRANSPARENT,
                rule_text: Color::from_rgb8(0x9A, 0x5B, 0x06),
                text_body: Color::from_rgb8(0x44, 0x40, 0x3C),
                text_muted: Color::from_rgb8(0x78, 0x71, 0x6C),
                divider_col: Color::from_rgba8(0x3C, 0x30, 0x1E, 0.07),
                sel_border: Color::from_rgb8(0x1B, 0x93, 0x6D),
                sel_halo: Color::from_rgba8(0x1B, 0x93, 0x6D, 0.18),
                turn_border: Color::from_rgb8(0xC2, 0x6D, 0x0A),
                turn_halo: Color::from_rgba8(0xC2, 0x6D, 0x0A, 0.20),
                edge_extends: (0x1B, 0x93, 0x6D),
                edge_calls: (0xC2, 0x6D, 0x0A),
                edge_guards: (0xC2, 0x3B, 0x2B),
                edge_semantic: (0x78, 0x71, 0x6C),
                edge_turn: (0xC2, 0x6D, 0x0A),
                edge_active_alpha: 0.90,
                edge_dim_alpha: 0.44,
                edge_glow_alpha: 0.14,
                pin_in_active: Color::from_rgb8(0x1B, 0x93, 0x6D),
                pin_in_idle: Color::from_rgb8(0xC4, 0xBC, 0xAE),
                pin_out_active: Color::from_rgb8(0x1B, 0x93, 0x6D),
                pin_out_leaf: Color::from_rgb8(0xC4, 0xBC, 0xAE),
                hud_bg: Color::from_rgba8(0xFD, 0xFA, 0xF4, 0.95),
                hud_border: Color::from_rgba8(0x3C, 0x30, 0x1E, 0.10),
                hud_text: Color::from_rgb8(0x44, 0x40, 0x3C),
                minimap_vp_stroke: Color::from_rgb8(0x1B, 0x93, 0x6D),
                minimap_vp_fill: Color::from_rgba8(0x1B, 0x93, 0x6D, 0.09),
            },
            PaperTone::FlatInk => Self {
                board_bg: Color::from_rgb8(0x0E, 0x13, 0x12),
                board_border: Color::TRANSPARENT,
                minor_grid: Color::from_rgba8(0x94, 0xA3, 0xB8, 0.16),
                major_grid: Color::from_rgba8(0x94, 0xA3, 0xB8, 0.24),
                card_body_bg: Color::from_rgb8(0x15, 0x1C, 0x1B),
                card_dim_bg: Color::from_rgb8(0x11, 0x17, 0x16),
                card_border: Color::from_rgba8(0xFF, 0xFF, 0xFF, 0.08),
                card_shadow: Color::from_rgba8(0x00, 0x00, 0x00, 0.30),
                header_text: Color::from_rgb8(0xF1, 0xF5, 0xF9),
                kind_badge_bg: Color::from_rgba8(0xFF, 0xFF, 0xFF, 0.06),
                chip_bg: Color::TRANSPARENT,
                chip_text: Color::from_rgb8(0x94, 0xA3, 0xB8),
                rule_bg: Color::TRANSPARENT,
                rule_text: Color::from_rgb8(0xFB, 0xBF, 0x24),
                text_body: Color::from_rgb8(0xCB, 0xD5, 0xE1),
                text_muted: Color::from_rgb8(0x94, 0xA3, 0xB8),
                divider_col: Color::from_rgba8(0xFF, 0xFF, 0xFF, 0.06),
                sel_border: Color::from_rgb8(0x34, 0xD3, 0x99),
                sel_halo: Color::from_rgba8(0x34, 0xD3, 0x99, 0.22),
                turn_border: Color::from_rgb8(0xFB, 0xBF, 0x24),
                turn_halo: Color::from_rgba8(0xFB, 0xBF, 0x24, 0.22),
                edge_extends: (0x34, 0xD3, 0x99),
                edge_calls: (0xF5, 0x9E, 0x0B),
                edge_guards: (0xFB, 0x71, 0x85),
                edge_semantic: (0x94, 0xA3, 0xB8),
                edge_turn: (0xFB, 0xBF, 0x24),
                edge_active_alpha: 0.92,
                edge_dim_alpha: 0.38,
                edge_glow_alpha: 0.20,
                pin_in_active: Color::from_rgb8(0x34, 0xD3, 0x99),
                pin_in_idle: Color::from_rgb8(0x47, 0x55, 0x69),
                pin_out_active: Color::from_rgb8(0x34, 0xD3, 0x99),
                pin_out_leaf: Color::from_rgb8(0x47, 0x55, 0x69),
                hud_bg: Color::from_rgba8(0x15, 0x1C, 0x1B, 0.94),
                hud_border: Color::from_rgba8(0xFF, 0xFF, 0xFF, 0.08),
                hud_text: Color::from_rgb8(0xCB, 0xD5, 0xE1),
                minimap_vp_stroke: Color::from_rgb8(0x34, 0xD3, 0x99),
                minimap_vp_fill: Color::from_rgba8(0x34, 0xD3, 0x99, 0.12),
            },
        }
    }
}

#[derive(Default)]
pub(super) struct BlueprintCanvasState {
    dragging_node: Option<(String, Point, f32, f32)>,
    panning: Option<(Point, f32, f32)>,
}

fn clip_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_owned()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn wrap_two_lines(s: &str, max_per_line: usize) -> (String, String) {
    let clean = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = clean.chars().collect();
    if chars.len() <= max_per_line {
        return (clean, String::new());
    }
    let line1: String = chars[..max_per_line].iter().collect();
    let rest = &chars[max_per_line..];
    let line2: String = if rest.len() <= max_per_line {
        rest.iter().collect()
    } else {
        let mut l: String = rest[..max_per_line.saturating_sub(1)].iter().collect();
        l.push('…');
        l
    };
    (line1, line2)
}

/// Color-coded Unreal Blueprint node header palette based on entity role / domain.
fn node_header_color(n: &KgNode, is_base_or_hub: bool) -> Color {
    let kind = n.entity_kind.as_deref().unwrap_or(&n.kind).to_ascii_lowercase();
    if is_base_or_hub || n.extends.as_deref().is_none_or(str::is_empty) && n.source_kind == "js" {
        if n.name.ends_with("Module") || n.name.contains("Hub") || n.name.contains("Forwarder") {
            return Color::from_rgb8(0x1D, 0x6F, 0xE8); // Royal Blueprint Blue
        }
    }
    match kind.as_str() {
        "policy" | "decision" | "rule" => Color::from_rgb8(0xD9, 0x77, 0x06), // Amber
        "host" | "incident" => Color::from_rgb8(0xDC, 0x26, 0x26),            // Crimson
        "document" | "dataset" => Color::from_rgb8(0x08, 0x91, 0xB2),         // Cyan
        _ => {
            if n.namespace.contains("observer") || n.namespace.contains("decision") {
                Color::from_rgb8(0x7C, 0x3A, 0xED) // Vivid Violet
            } else if n.namespace.contains("db_") || n.namespace.contains("data") {
                Color::from_rgb8(0x25, 0x63, 0xEB) // Electric Blue
            } else if n.namespace.contains("office") || n.namespace.contains("workspace") {
                Color::from_rgb8(0x0D, 0x94, 0x88) // Emerald Teal
            } else {
                Color::from_rgb8(0x6D, 0x28, 0xD9) // Deep Purple
            }
        }
    }
}

impl<'a> BlueprintCanvas<'a> {
    fn resolved_positions(&self) -> HashMap<String, (f32, f32)> {
        if blueprint_nodes_need_layout(&self.graph.nodes) {
            return auto_layout_blueprint_nodes(&self.graph.nodes, &self.graph.edges);
        }
        self.graph
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let x = n.x.unwrap_or(40.0 + (i % 3) as f32 * (BLUEPRINT_CARD_W + 112.0));
                let y = n.y.unwrap_or(36.0 + (i / 3) as f32 * (BLUEPRINT_CARD_H + 24.0));
                (n.id.clone(), (x, y))
            })
            .collect()
    }

    fn hit_test_node(&self, cursor_in_bounds: Point) -> Option<(String, f32, f32)> {
        let z = self.zoom.clamp(0.40, 2.0);
        let wx_cur = (cursor_in_bounds.x - self.pan_x) / z;
        let wy_cur = (cursor_in_bounds.y - self.pan_y) / z;
        let pos_map = self.resolved_positions();
        for n in self.graph.nodes.iter().rev() {
            if let Some(&(nx, ny)) = pos_map.get(&n.id)
                && wx_cur >= nx
                && wx_cur <= nx + BLUEPRINT_CARD_W
                && wy_cur >= ny
                && wy_cur <= ny + BLUEPRINT_CARD_H
            {
                return Some((n.id.clone(), nx, ny));
            }
        }
        None
    }

    fn provenance_matches(&self, entries: &[crate::kernel::BlueprintProvenance]) -> bool {
        self.highlight_turn.is_some_and(|highlight| {
            entries
                .iter()
                .any(|item| item.task_id == highlight.task_id && item.turn == highlight.turn)
        })
    }

    fn node_matches_scope(&self, n: &KgNode) -> bool {
        let q = self.scope_query.trim().to_ascii_lowercase();
        let ns = self.scope_namespace.trim().to_ascii_lowercase();
        let ns_ok = ns.is_empty() || n.namespace.to_ascii_lowercase().contains(&ns);
        let q_ok = q.is_empty()
            || n.name.to_ascii_lowercase().contains(&q)
            || n.id.to_ascii_lowercase().contains(&q)
            || n.namespace.to_ascii_lowercase().contains(&q)
            || n.entity_kind
                .as_deref()
                .unwrap_or(&n.kind)
                .to_ascii_lowercase()
                .contains(&q)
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
        let z = self.zoom.clamp(0.40, 2.0);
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
                            x: (orig_x + dx).max(12.0),
                            y: (orig_y + dy).max(12.0),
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
                        let next_z = (self.zoom + dy).clamp(0.40, 2.0);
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
        let gt = GraphTheme::for_tone(self.tone);
        let z = self.zoom.clamp(0.40, 2.0);
        let nw = BLUEPRINT_CARD_W * z;
        let nh = BLUEPRINT_CARD_H * z;

        // 1. Clean Pure-Paper canvas backdrop with whisper-faint dot grid (no heavy green block or grid lines)
        let board_path = Path::rectangle(Point::ORIGIN, bounds.size());
        frame.fill(&board_path, gt.board_bg);

        let dot_step = (26.0 * z).max(16.0);
        let ox = self.pan_x.rem_euclid(dot_step);
        let oy = self.pan_y.rem_euclid(dot_step);
        let dot_r = (1.05 * z).clamp(0.85, 1.35);
        let mut gy = oy;
        while gy < bounds.height {
            let mut gx = ox;
            while gx < bounds.width {
                frame.fill(&Path::circle(Point::new(gx, gy), dot_r), gt.minor_grid);
                gx += dot_step;
            }
            gy += dot_step;
        }
        let _ = (gt.board_border, gt.major_grid);

        // Compute world & screen coords
        let pos_map = self.resolved_positions();
        let mut coords: HashMap<&str, (f32, f32)> = HashMap::with_capacity(self.graph.nodes.len());
        let mut in_counts: HashMap<&str, usize> = HashMap::new();
        let mut out_counts: HashMap<&str, usize> = HashMap::new();
        for n in &self.graph.nodes {
            if let Some(&(wx, wy)) = pos_map.get(&n.id) {
                coords.insert(n.id.as_str(), (self.pan_x + wx * z, self.pan_y + wy * z));
            }
        }
        for e in &self.graph.edges {
            *out_counts.entry(e.source_entity.as_str()).or_insert(0) += 1;
            *in_counts.entry(e.target_entity.as_str()).or_insert(0) += 1;
        }

        // 2. Smooth Port-to-Port Bezier Edges (theme-adaptive contrast & glow)
        let focused = self.selected_id.is_some() || self.highlight_turn.is_some();
        for e in &self.graph.edges {
            // Flip `extends` visually so base class (left) wires into child class (right)
            let is_extends = e.relation.eq_ignore_ascii_case("extends");
            let (from_id, to_id) = if is_extends {
                (e.target_entity.as_str(), e.source_entity.as_str())
            } else {
                (e.source_entity.as_str(), e.target_entity.as_str())
            };
            let (Some(&(sx, sy)), Some(&(tx, ty))) = (coords.get(from_id), coords.get(to_id))
            else {
                continue;
            };

            let turn_match = self.provenance_matches(&e.provenance);
            let connected = turn_match
                || self
                    .selected_id
                    .is_some_and(|sid| sid == from_id || sid == to_id);
            let alpha = if !focused || connected {
                gt.edge_active_alpha
            } else {
                gt.edge_dim_alpha
            };

            let (r, g, b) = if turn_match {
                gt.edge_turn
            } else {
                match e.relation.to_ascii_lowercase().as_str() {
                    "extends" => gt.edge_extends,
                    "calls" | "composes" => gt.edge_calls,
                    "guards" | "must_sync" => gt.edge_guards,
                    _ => gt.edge_semantic,
                }
            };
            let edge_color = Color::from_rgba8(r, g, b, alpha);

            // Connect from right port footer pin of source -> left port footer pin of target
            let port_y_off = nh - 16.0 * z;
            let (p0, p1, c1, c2) = if tx >= sx + nw * 0.5 {
                // Forward Left-to-Right flow (standard Unreal Blueprint wire)
                let p0 = Point::new(sx + nw, sy + port_y_off);
                let p1 = Point::new(tx, ty + port_y_off);
                let dx = ((p1.x - p0.x).abs() * 0.48).clamp(44.0 * z, 220.0 * z);
                (
                    p0,
                    p1,
                    Point::new(p0.x + dx, p0.y),
                    Point::new(p1.x - dx, p1.y),
                )
            } else if sx >= tx + nw * 0.5 {
                // Reverse feedback edge: route gracefully underneath to avoid slashing card text
                let p0 = Point::new(sx, sy + port_y_off);
                let p1 = Point::new(tx + nw, ty + port_y_off);
                let dx = ((p1.x - p0.x).abs() * 0.45).clamp(44.0 * z, 200.0 * z);
                let bend = 38.0 * z;
                (
                    p0,
                    p1,
                    Point::new(p0.x - dx, p0.y + bend),
                    Point::new(p1.x + dx, p1.y + bend),
                )
            } else {
                // Same-column edge: clean outward right-side C-loop that never crosses card bodies
                let p0 = Point::new(sx + nw, sy + port_y_off);
                let p1 = Point::new(tx + nw, ty + port_y_off);
                let bow = (46.0 * z + (ty - sy).abs() * 0.14).clamp(44.0 * z, 110.0 * z);
                (
                    p0,
                    p1,
                    Point::new(p0.x + bow, p0.y),
                    Point::new(p1.x + bow, p1.y),
                )
            };

            let curve = Path::new(|builder| {
                builder.move_to(p0);
                builder.bezier_curve_to(c1, c2, p1);
            });

            if connected {
                frame.stroke(
                    &curve,
                    Stroke::default()
                        .with_width((5.2 * z).max(3.0))
                        .with_color(Color::from_rgba8(r, g, b, gt.edge_glow_alpha)),
                );
            }
            frame.stroke(
                &curve,
                Stroke::default()
                    .with_width(if connected { (2.3 * z).max(1.6) } else { (1.4 * z).max(1.0) })
                    .with_color(edge_color),
            );

            // Endpoint pin dots
            frame.fill(&Path::circle(p0, (3.2 * z).max(2.0)), edge_color);
            frame.fill(&Path::circle(p1, (3.5 * z).max(2.2)), edge_color);
        }

        // 3. Theme-Adaptive Node Cards with Color-Coded Headers & Port Pins
        for n in &self.graph.nodes {
            let Some(&(x, y)) = coords.get(n.id.as_str()) else {
                continue;
            };
            // Skip completely offscreen cards for snappy panning on large graphs
            if x + nw < -40.0 || y + nh < -40.0 || x > bounds.width + 40.0 || y > bounds.height + 40.0
            {
                continue;
            }

            let sel = self.selected_id == Some(n.id.as_str());
            let turn_match = self.provenance_matches(&n.provenance);
            let in_scope = self.node_matches_scope(n);
            let deg_in = in_counts.get(n.id.as_str()).copied().unwrap_or(0);
            let deg_out = out_counts.get(n.id.as_str()).copied().unwrap_or(0);
            let is_hub = deg_out >= 2 || deg_in >= 2;
            let header_col = node_header_color(n, is_hub);

            let radius = 10.0 * z;
            let card_path = Path::rounded_rectangle(Point::new(x, y), Size::new(nw, nh), radius.into());

            // Subtle elevation shadow for crisp paper layering
            let shadow_path = Path::rounded_rectangle(
                Point::new(x, y + 2.5 * z),
                Size::new(nw, nh),
                radius.into(),
            );
            frame.fill(&shadow_path, gt.card_shadow);

            // Selection glow halo
            if sel || turn_match {
                let halo_col = if turn_match { gt.turn_halo } else { gt.sel_halo };
                frame.stroke(
                    &card_path,
                    Stroke::default()
                        .with_width((6.0 * z).max(3.5))
                        .with_color(halo_col),
                );
            }

            // Card body surface (clean pure-paper white card — NO solid purple header block!)
            frame.fill(&card_path, if in_scope { gt.card_body_bg } else { gt.card_dim_bg });

            // Outer hairline card border (crisp emerald when selected)
            frame.stroke(
                &card_path,
                Stroke::default()
                    .with_width(if sel || turn_match { 1.8 } else { 1.0 })
                    .with_color(if turn_match {
                        gt.turn_border
                    } else if sel {
                        gt.sel_border
                    } else {
                        gt.card_border
                    }),
            );

            // Header Row: tiny 6px semantic dot + bold dark title + quiet right-side kind label
            let header_h = 28.0 * z;
            let dot_col = if in_scope {
                header_col
            } else {
                header_col.scale_alpha(0.45)
            };
            frame.fill(
                &Path::circle(Point::new(x + 13.0 * z, y + header_h * 0.54), (3.2 * z).max(2.0)),
                dot_col,
            );
            frame.fill_text(canvas::Text {
                content: clip_chars(&n.name, 19),
                position: Point::new(x + 22.0 * z, y + 8.0 * z),
                color: if in_scope { gt.header_text } else { gt.text_muted },
                size: (12.2 * z).max(7.5).into(),
                font: semibold_font(),
                ..canvas::Text::default()
            });

            let kind_raw = n.entity_kind.as_deref().unwrap_or(&n.kind);
            let badge_txt = if n.source_kind == "js" {
                "JS类"
            } else {
                crate::kernel::kg_kind_label(kind_raw)
            };
            let badge_w = (badge_txt.chars().count() as f32 * 8.2 + 8.0) * z;
            let bx = x + nw - badge_w - 8.0 * z;
            let by = y + 8.5 * z;
            frame.fill_text(canvas::Text {
                content: badge_txt.to_owned(),
                position: Point::new(bx + 4.0 * z, by),
                color: gt.text_muted,
                size: (9.2 * z).max(6.5).into(),
                font: ui_font(),
                ..canvas::Text::default()
            });

            // Body Row 1: Clean monospace namespace text + subtle dot rule counter (zero colored pills!)
            let ns_chip_txt = clip_chars(&n.namespace, 24);
            frame.fill_text(canvas::Text {
                content: ns_chip_txt,
                position: Point::new(x + 12.0 * z, y + 32.5 * z),
                color: gt.chip_text,
                size: (9.2 * z).max(6.5).into(),
                font: mono_font(),
                ..canvas::Text::default()
            });

            if !n.rules.is_empty() {
                let rule_txt = format!("{} 红线", n.rules.len());
                let rw = 44.0 * z;
                let rx = x + nw - rw - 10.0 * z;
                frame.fill(
                    &Path::circle(Point::new(rx + 3.0 * z, y + 38.0 * z), (2.4 * z).max(1.5)),
                    gt.rule_text,
                );
                frame.fill_text(canvas::Text {
                    content: rule_txt,
                    position: Point::new(rx + 9.0 * z, y + 32.5 * z),
                    color: gt.text_muted,
                    size: (9.0 * z).max(6.5).into(),
                    font: ui_font(),
                    ..canvas::Text::default()
                });
            }
            let _ = (gt.kind_badge_bg, gt.chip_bg, gt.rule_bg);

            // Body Row 2 & 3: Clean 2-line readable summary (or first anchor)
            let summary_src = if !n.summary.trim().is_empty() {
                n.summary.as_str()
            } else if let Some(first_anchor) = n.anchors.first() {
                first_anchor.as_str()
            } else {
                ""
            };
            if !summary_src.is_empty() {
                let (l1, l2) = wrap_two_lines(summary_src, 22);
                frame.fill_text(canvas::Text {
                    content: l1,
                    position: Point::new(x + 11.0 * z, y + 58.0 * z),
                    color: if in_scope { gt.text_body } else { gt.text_muted },
                    size: (10.0 * z).max(6.8).into(),
                    font: ui_font(),
                    ..canvas::Text::default()
                });
                if !l2.is_empty() {
                    frame.fill_text(canvas::Text {
                        content: l2,
                        position: Point::new(x + 11.0 * z, y + 73.0 * z),
                        color: gt.text_muted,
                        size: (9.6 * z).max(6.5).into(),
                        font: ui_font(),
                        ..canvas::Text::default()
                    });
                }
            }

            // Bottom Port Footer Divider + Colored Port Pins (`● in` ... `out ●`)
            let footer_div_y = y + nh - 30.0 * z;
            frame.stroke(
                &Path::line(
                    Point::new(x + 10.0 * z, footer_div_y),
                    Point::new(x + nw - 10.0 * z, footer_div_y),
                ),
                Stroke::default().with_width(1.0).with_color(gt.divider_col),
            );

            let pin_y = y + nh - 16.0 * z;
            let left_pin_col = if deg_in > 0 { gt.pin_in_active } else { gt.pin_in_idle };
            frame.fill(&Path::circle(Point::new(x + 12.0 * z, pin_y), (3.6 * z).max(2.2)), left_pin_col);
            frame.fill_text(canvas::Text {
                content: format!("in · {} 锚点", n.anchors.len()),
                position: Point::new(x + 21.0 * z, pin_y - 6.0 * z),
                color: gt.text_muted,
                size: (9.0 * z).max(6.5).into(),
                font: mono_font(),
                ..canvas::Text::default()
            });

            let right_label = if !n.ports.is_empty() {
                format!("{} 方法", n.ports.len())
            } else if deg_out > 0 {
                format!("out({deg_out})")
            } else {
                "leaf".to_owned()
            };
            let right_pin_col = if deg_out > 0 { gt.pin_out_active } else { gt.pin_out_leaf };
            let right_txt_x = x + nw - (right_label.chars().count() as f32 * 6.5 + 22.0) * z;
            frame.fill_text(canvas::Text {
                content: right_label,
                position: Point::new(right_txt_x, pin_y - 6.0 * z),
                color: gt.text_muted,
                size: (9.0 * z).max(6.5).into(),
                font: mono_font(),
                ..canvas::Text::default()
            });
            frame.fill(
                &Path::circle(Point::new(x + nw - 12.0 * z, pin_y), (3.6 * z).max(2.2)),
                right_pin_col,
            );
        }

        // 4. Bottom-Left Legend Pill (theme-adaptive frosted surface)
        if bounds.width > 360.0 && bounds.height > 180.0 {
            let lx = 14.0;
            let ly = bounds.height - 34.0;
            let lw = 336.0_f32.min(bounds.width - 170.0);
            if lw > 180.0 {
                let leg_box = Path::rounded_rectangle(Point::new(lx, ly), Size::new(lw, 24.0), 7.0.into());
                frame.fill(&leg_box, gt.hud_bg);
                frame.stroke(
                    &leg_box,
                    Stroke::default().with_width(1.0).with_color(gt.hud_border),
                );
                let items = [
                    (Color::from_rgb8(gt.edge_extends.0, gt.edge_extends.1, gt.edge_extends.2), "继承/主干"),
                    (Color::from_rgb8(gt.edge_calls.0, gt.edge_calls.1, gt.edge_calls.2), "调用/组合"),
                    (Color::from_rgb8(gt.edge_semantic.0, gt.edge_semantic.1, gt.edge_semantic.2), "语义关联"),
                    (Color::from_rgb8(gt.edge_guards.0, gt.edge_guards.1, gt.edge_guards.2), "红线约束"),
                ];
                let mut cx = lx + 12.0;
                for (col, label) in items {
                    if cx + 70.0 > lx + lw {
                        break;
                    }
                    frame.fill(&Path::circle(Point::new(cx, ly + 12.0), 3.5), col);
                    frame.fill_text(canvas::Text {
                        content: label.to_owned(),
                        position: Point::new(cx + 7.0, ly + 6.0),
                        color: gt.hud_text,
                        size: 9.8.into(),
                        font: ui_font(),
                        ..canvas::Text::default()
                    });
                    cx += 78.0;
                }
            }
        }

        // 5. Aspect-Preserving Proportional MiniMap with Live Viewport Rectangle
        if !self.graph.nodes.is_empty() && bounds.width > 260.0 && bounds.height > 180.0 {
            let mw = 148.0;
            let mh = 94.0;
            let mx = bounds.width - mw - 14.0;
            let my = bounds.height - mh - 14.0;
            let pad = 8.0;

            let mm_box = Path::rounded_rectangle(Point::new(mx, my), Size::new(mw, mh), 9.0.into());
            frame.fill(&mm_box, gt.hud_bg);
            frame.stroke(
                &mm_box,
                Stroke::default().with_width(1.0).with_color(gt.hud_border),
            );

            let (mut min_x, mut min_y) = (f32::MAX, f32::MAX);
            let (mut max_x, mut max_y) = (f32::MIN, f32::MIN);
            for n in &self.graph.nodes {
                if let Some(&(wx, wy)) = pos_map.get(&n.id) {
                    min_x = min_x.min(wx);
                    min_y = min_y.min(wy);
                    max_x = max_x.max(wx + BLUEPRINT_CARD_W);
                    max_y = max_y.max(wy + BLUEPRINT_CARD_H);
                }
            }
            if min_x < max_x && min_y < max_y {
                let world_w = (max_x - min_x).max(400.0);
                let world_h = (max_y - min_y).max(260.0);
                let inner_w = mw - pad * 2.0;
                let inner_h = mh - pad * 2.0;
                // Uniform aspect-preserving scale so nodes never stretch into thin horizontal bars!
                let scale = (inner_w / world_w).min(inner_h / world_h);
                let draw_w = world_w * scale;
                let draw_h = world_h * scale;
                let off_x = mx + pad + (inner_w - draw_w) * 0.5;
                let off_y = my + pad + (inner_h - draw_h) * 0.5;

                for n in &self.graph.nodes {
                    if let Some(&(wx, wy)) = pos_map.get(&n.id) {
                        let nx = off_x + (wx - min_x) * scale;
                        let ny = off_y + (wy - min_y) * scale;
                        let rw = (BLUEPRINT_CARD_W * scale).max(4.5);
                        let rh = (BLUEPRINT_CARD_H * scale).max(3.0);
                        let is_sel = self.selected_id == Some(n.id.as_str());
                        let col = if is_sel {
                            gt.sel_border
                        } else {
                            gt.text_muted.scale_alpha(0.32)
                        };
                        frame.fill(
                            &Path::rounded_rectangle(Point::new(nx, ny), Size::new(rw, rh), 1.5.into()),
                            col,
                        );
                    }
                }

                // Live camera viewport box inside minimap
                let vx_w = (-self.pan_x / z - min_x) * scale;
                let vy_w = (-self.pan_y / z - min_y) * scale;
                let vw_w = (bounds.width / z) * scale;
                let vh_w = (bounds.height / z) * scale;
                let vx = (off_x + vx_w).clamp(mx + 2.0, mx + mw - 8.0);
                let vy = (off_y + vy_w).clamp(my + 2.0, my + mh - 8.0);
                let vw = vw_w.min((mx + mw - 2.0) - vx).max(6.0);
                let vh = vh_w.min((my + mh - 2.0) - vy).max(6.0);
                let vp_rect = Path::rounded_rectangle(Point::new(vx, vy), Size::new(vw, vh), 2.0.into());
                frame.fill(&vp_rect, gt.minimap_vp_fill);
                frame.stroke(
                    &vp_rect,
                    Stroke::default()
                        .with_width(1.2)
                        .with_color(gt.minimap_vp_stroke),
                );
            }
        }

        vec![frame.into_geometry()]
    }
}
