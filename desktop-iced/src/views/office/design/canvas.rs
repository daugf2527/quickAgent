//! Interactive infinite-viewport GPU canvas for Design Studio
//! (Vector Shapes + Cubic Bezier Pen/DirectSelect + Pencil Smoothing + Sparse Tiled Raster).

use super::canvas_draw::{
    ResizeHandle, build_canvas_bezier, compute_resized_bounds, constrain_shape_end,
    draw_bezier_handles, draw_design_node, draw_design_node_animated, draw_pen_action_badge,
    draw_pixel_rulers, ellipse_canvas_path, to_color,
};
use crate::state::{
    BezierHandleKind, DesignMessage, DesignStudioState, DesignTool, Message,
};
use crate::theme::Palette;
use crate::views::{mono_font, ui_font};
use iced::widget::canvas;
use iced::{Color, Event, Pixels, Point, Rectangle, Renderer, Size, Theme, keyboard, mouse};
use rust_design::{DesignNode, NodeKind};

#[derive(Debug, Clone)]
enum PenHoverHint {
    CutLastHandle(Point),
    DeleteAnchor(Point),
    InsertPoint(Point),
}

#[derive(Debug, Default)]
pub(super) struct CanvasInteraction {
    cursor_screen: Option<Point>,
    drag: Option<DragMode>,
    hovered_bezier: Option<(usize, BezierHandleKind)>,
    hovered_segment: Option<Point>,
    pen_hover: Option<PenHoverHint>,
    snap_x: Option<f32>,
    snap_y: Option<f32>,
    shift_held: bool,
    alt_held: bool,
    ctrl_held: bool,
    space_held: bool,
}

#[derive(Debug, Clone)]
enum DragMode {
    Pan {
        last_screen: Point,
    },
    Move {
        id: String,
        start_doc: [f32; 2],
        last_doc: [f32; 2],
        moved: bool,
        alt_cloned: bool,
    },
    MultiMove {
        start_doc: [f32; 2],
        last_doc: [f32; 2],
        moved: bool,
        alt_cloned: bool,
    },
    MarqueeSelect {
        start_doc: [f32; 2],
        cur_doc: [f32; 2],
    },
    Resize {
        id: String,
        handle: ResizeHandle,
        orig_bounds: [f32; 4],
        start_doc: [f32; 2],
        moved: bool,
    },
    MultiResize {
        handle: ResizeHandle,
        orig_union: [f32; 4],
        snapshots: Vec<(String, [f32; 4])>,
        start_doc: [f32; 2],
        moved: bool,
    },
    CropResize {
        handle: ResizeHandle,
        orig_rect: [f32; 4],
        start_doc: [f32; 2],
    },
    CropMove {
        orig_rect: [f32; 4],
        start_doc: [f32; 2],
    },
    CropDraw {
        start_doc: [f32; 2],
    },
    BezierDrag {
        id: String,
        index: usize,
        handle: BezierHandleKind,
        moved: bool,
    },
    SegmentBend {
        id: String,
        seg_index: usize,
        t: f32,
        last_doc: [f32; 2],
        moved: bool,
    },
    ShapeCreate {
        tool: DesignTool,
        start_doc: [f32; 2],
        cur_doc: [f32; 2],
    },
    PenHandleDrag {
        anchor: [f32; 2],
        handle_in: Option<[f32; 2]>,
        cur_doc: [f32; 2],
        broken: bool,
    },
    PencilDraw {
        points: Vec<[f32; 2]>,
    },
    RasterPaint {
        points: Vec<[f32; 2]>,
        erase: bool,
    },
}

pub(super) struct DesignCanvas<'a> {
    pub state: &'a DesignStudioState,
    pub palette: Palette,
}

impl<'a> DesignCanvas<'a> {
    fn artboard_rect(&self, bounds: Size) -> Rectangle {
        let aw = self.state.doc.artboard.width.max(1.0);
        let ah = self.state.doc.artboard.height.max(1.0);
        let pad = 44.0f32;
        let fit_w = (bounds.width - pad * 2.0).max(80.0);
        let fit_h = (bounds.height - pad * 2.0).max(80.0);
        let base_scale = (fit_w / aw).min(fit_h / ah).clamp(0.1, 2.0);
        let scale = (base_scale * self.state.zoom).clamp(0.08, 12.0);
        let w = aw * scale;
        let h = ah * scale;
        let (pan_x, pan_y) = if let Some([fx, fy]) = self.state.focus_doc_center {
            (
                (aw * 0.5 - fx) * scale + self.state.pan[0],
                (ah * 0.5 - fy) * scale + self.state.pan[1],
            )
        } else {
            (self.state.pan[0], self.state.pan[1])
        };
        let x = (bounds.width - w) * 0.5 + pan_x;
        let y = (bounds.height - h) * 0.5 + pan_y;
        Rectangle { x, y, width: w, height: h }
    }

    fn scale(&self, bounds: Size) -> f32 {
        let r = self.artboard_rect(bounds);
        (r.width / self.state.doc.artboard.width.max(1.0)).max(0.05)
    }

    fn screen_to_doc(&self, p: Point, bounds: Size) -> [f32; 2] {
        let r = self.artboard_rect(bounds);
        let s = self.scale(bounds);
        [(p.x - r.x) / s, (p.y - r.y) / s]
    }

    fn doc_to_screen(&self, d: [f32; 2], r: Rectangle, s: f32) -> Point {
        Point::new(r.x + d[0] * s, r.y + d[1] * s)
    }

    fn hit_rect_handle(&self, p: Point, rect: [f32; 4], r: Rectangle, s: f32) -> Option<ResizeHandle> {
        let [x, y, w, h] = rect;
        let corners = [
            (ResizeHandle::TopLeft, [x, y]),
            (ResizeHandle::Top, [x + w * 0.5, y]),
            (ResizeHandle::TopRight, [x + w, y]),
            (ResizeHandle::Right, [x + w, y + h * 0.5]),
            (ResizeHandle::BottomRight, [x + w, y + h]),
            (ResizeHandle::Bottom, [x + w * 0.5, y + h]),
            (ResizeHandle::BottomLeft, [x, y + h]),
            (ResizeHandle::Left, [x, y + h * 0.5]),
        ];
        for (handle, pt) in corners {
            let sp = self.doc_to_screen(pt, r, s);
            if (p.x - sp.x).abs() <= 8.0 && (p.y - sp.y).abs() <= 8.0 {
                return Some(handle);
            }
        }
        None
    }

    fn hit_bezier_handle(
        &self,
        p: Point,
        node: &DesignNode,
        r: Rectangle,
        s: f32,
    ) -> Option<(usize, BezierHandleKind)> {
        let NodeKind::Path { points, closed, .. } = &node.kind else {
            return None;
        };
        let last_idx = points.len().saturating_sub(1);
        let mut best_handle: Option<(f32, usize, BezierHandleKind)> = None;
        let mut best_anchor: Option<(f32, usize)> = None;
        for (idx, pt) in points.iter().enumerate() {
            if let Some(hi) = pt.handle_in.filter(|_| *closed || idx > 0) {
                let sp = self.doc_to_screen(hi, r, s);
                let d = (p.x - sp.x).hypot(p.y - sp.y);
                if d <= 13.0 && best_handle.is_none_or(|(bd, _, _)| d < bd) {
                    best_handle = Some((d, idx, BezierHandleKind::In));
                }
            }
            if let Some(ho) = pt.handle_out.filter(|_| *closed || idx < last_idx) {
                let sp = self.doc_to_screen(ho, r, s);
                let d = (p.x - sp.x).hypot(p.y - sp.y);
                if d <= 13.0 && best_handle.is_none_or(|(bd, _, _)| d < bd) {
                    best_handle = Some((d, idx, BezierHandleKind::Out));
                }
            }
            let sa = self.doc_to_screen(pt.anchor, r, s);
            let d = (p.x - sa.x).hypot(p.y - sa.y);
            if d <= 12.0 && best_anchor.is_none_or(|(bd, _)| d < bd) {
                best_anchor = Some((d, idx));
            }
        }
        // Prefer tangent handles over overlapping anchors so short handles remain easy to grab.
        if let Some((_, idx, kind)) = best_handle {
            return Some((idx, kind));
        }
        best_anchor.map(|(_, idx)| (idx, BezierHandleKind::Anchor))
    }

    fn hit_path_segment(
        &self,
        p: Point,
        node: &DesignNode,
        r: Rectangle,
        s: f32,
    ) -> Option<(usize, f32, Point)> {
        let NodeKind::Path { points, closed, .. } = &node.kind else {
            return None;
        };
        let doc_q = [(p.x - r.x) / s, (p.y - r.y) / s];
        let (seg, t, cp, dist_doc) = rust_design::closest_point_on_path(points, *closed, doc_q)?;
        if dist_doc * s <= 9.0 && (0.05..=0.95).contains(&t) {
            Some((seg, t, self.doc_to_screen(cp, r, s)))
        } else {
            None
        }
    }

    fn compute_snap_bounds(
        &self,
        bounds: [f32; 4],
        exclude_ids: &[String],
        dx: f32,
        dy: f32,
    ) -> (f32, f32, Option<f32>, Option<f32>) {
        if !self.state.snap_enabled {
            return (dx, dy, None, None);
        }
        let [x, y, w, h] = bounds;
        let nx = x + dx;
        let ny = y + dy;
        let ncx = nx + w * 0.5;
        let ncy = ny + h * 0.5;
        let nr = nx + w;
        let nb = ny + h;
        let aw = self.state.doc.artboard.width;
        let ah = self.state.doc.artboard.height;
        let threshold = 5.0f32;

        let mut targets_x = vec![0.0, aw * 0.5, aw];
        let mut targets_y = vec![0.0, ah * 0.5, ah];
        for other in &self.state.doc.layers {
            if !other.visible || other.is_raster() || exclude_ids.iter().any(|id| id == &other.id) {
                continue;
            }
            let [ox, oy, ow, oh] = other.bounds();
            targets_x.push(ox);
            targets_x.push(ox + ow * 0.5);
            targets_x.push(ox + ow);
            targets_y.push(oy);
            targets_y.push(oy + oh * 0.5);
            targets_y.push(oy + oh);
        }

        let mut best_dx = dx;
        let mut best_dy = dy;
        let mut best_dist_x = threshold + 0.1;
        let mut best_dist_y = threshold + 0.1;
        let mut snap_x = None;
        let mut snap_y = None;

        for target_x in targets_x {
            for candidate in [nx, ncx, nr] {
                let dist = (candidate - target_x).abs();
                if dist < best_dist_x {
                    best_dist_x = dist;
                    best_dx = dx + (target_x - candidate);
                    snap_x = Some(target_x);
                }
            }
        }
        for target_y in targets_y {
            for candidate in [ny, ncy, nb] {
                let dist = (candidate - target_y).abs();
                if dist < best_dist_y {
                    best_dist_y = dist;
                    best_dy = dy + (target_y - candidate);
                    snap_y = Some(target_y);
                }
            }
        }
        (best_dx, best_dy, snap_x, snap_y)
    }
}

impl<'a> canvas::Program<Message> for DesignCanvas<'a> {
    type State = CanvasInteraction;

    fn update(
        &self,
        interaction: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let local = cursor.position_in(bounds);
        if let Some(pos) = local {
            interaction.cursor_screen = Some(pos);
        }

        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(mods)) => {
                interaction.shift_held = mods.shift();
                interaction.alt_held = mods.alt();
                interaction.ctrl_held = mods.command();
                return None;
            }
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                interaction.shift_held = modifiers.shift();
                interaction.alt_held = modifiers.alt();
                interaction.ctrl_held = modifiers.command();
                match key.as_ref() {
                    keyboard::Key::Named(keyboard::key::Named::Space) => {
                        interaction.space_held = true;
                        return Some(canvas::Action::request_redraw());
                    }
                    keyboard::Key::Named(keyboard::key::Named::Enter)
                        if self.state.tool == DesignTool::Crop
                            && self.state.crop_rect_draft.is_some() =>
                    {
                        return Some(
                            canvas::Action::publish(Message::Design(DesignMessage::ApplyCropDraft))
                                .and_capture(),
                        );
                    }
                    keyboard::Key::Named(keyboard::key::Named::Escape)
                        if self.state.tool == DesignTool::Crop =>
                    {
                        return Some(
                            canvas::Action::publish(Message::Design(
                                DesignMessage::CancelCropDraft,
                            ))
                            .and_capture(),
                        );
                    }
                    keyboard::Key::Named(keyboard::key::Named::Enter)
                        if self.state.tool == DesignTool::Pen
                            && !self.state.pen_draft.is_empty() =>
                    {
                        return Some(
                            canvas::Action::publish(Message::Design(DesignMessage::PenFinish {
                                closed: false,
                            }))
                            .and_capture(),
                        );
                    }
                    keyboard::Key::Named(keyboard::key::Named::Escape)
                        if self.state.tool == DesignTool::Pen
                            && !self.state.pen_draft.is_empty() =>
                    {
                        return Some(
                            canvas::Action::publish(Message::Design(DesignMessage::PenCancel))
                                .and_capture(),
                        );
                    }
                    _ => return None,
                }
            }
            Event::Keyboard(keyboard::Event::KeyReleased { key, modifiers, .. }) => {
                interaction.shift_held = modifiers.shift();
                interaction.alt_held = modifiers.alt();
                interaction.ctrl_held = modifiers.command();
                if matches!(key.as_ref(), keyboard::Key::Named(keyboard::key::Named::Space)) {
                    interaction.space_held = false;
                    return Some(canvas::Action::request_redraw());
                }
                return None;
            }
            _ => {}
        }

        let Event::Mouse(me) = event else {
            return None;
        };

        let ab = self.artboard_rect(bounds.size());
        let scale = self.scale(bounds.size());

        match *me {
            mouse::Event::WheelScrolled { delta } => {
                local?;
                let dy = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => y,
                    mouse::ScrollDelta::Pixels { y, .. } => y / 40.0,
                };
                if dy > 0.05 {
                    return Some(canvas::Action::publish(Message::Design(DesignMessage::ZoomIn)));
                } else if dy < -0.05 {
                    return Some(canvas::Action::publish(Message::Design(DesignMessage::ZoomOut)));
                }
                None
            }
            mouse::Event::ButtonPressed(mouse::Button::Middle) => {
                let pos = local?;
                interaction.drag = Some(DragMode::Pan { last_screen: pos });
                Some(canvas::Action::capture())
            }
            mouse::Event::ButtonPressed(mouse::Button::Right) => {
                local?;
                if self.state.tool == DesignTool::Pen && !self.state.pen_draft.is_empty() {
                    return Some(canvas::Action::publish(Message::Design(
                        DesignMessage::PenFinish { closed: false },
                    )));
                }
                None
            }
            mouse::Event::ButtonPressed(mouse::Button::Left) => {
                let pos = local?;
                let doc_pt = self.screen_to_doc(pos, bounds.size());
                if interaction.space_held || self.state.tool == DesignTool::Hand {
                    interaction.drag = Some(DragMode::Pan { last_screen: pos });
                    return Some(canvas::Action::capture());
                }
                match self.state.tool {
                    DesignTool::Hand => {
                        interaction.drag = Some(DragMode::Pan { last_screen: pos });
                        Some(canvas::Action::capture())
                    }
                    DesignTool::Crop => {
                        if let Some(cr) = self.state.crop_rect_draft {
                            if let Some(handle) = self.hit_rect_handle(pos, cr, ab, scale) {
                                interaction.drag = Some(DragMode::CropResize {
                                    handle,
                                    orig_rect: cr,
                                    start_doc: doc_pt,
                                });
                                return Some(canvas::Action::capture());
                            }
                            if doc_pt[0] >= cr[0]
                                && doc_pt[0] <= cr[0] + cr[2]
                                && doc_pt[1] >= cr[1]
                                && doc_pt[1] <= cr[1] + cr[3]
                            {
                                interaction.drag = Some(DragMode::CropMove {
                                    orig_rect: cr,
                                    start_doc: doc_pt,
                                });
                                return Some(canvas::Action::capture());
                            }
                        }
                        interaction.drag = Some(DragMode::CropDraw { start_doc: doc_pt });
                        Some(canvas::Action::capture())
                    }
                    DesignTool::Select => {
                        let sel_ids = self.state.effective_selected_ids();
                        // 1. Check 8 resize handles on current selection (single or multi-layer group!)
                        if sel_ids.len() > 1
                            && let Some(union) = self.state.doc.union_bounds(&sel_ids)
                            && let Some(handle) = self.hit_rect_handle(pos, union, ab, scale)
                        {
                            let snapshots: Vec<(String, [f32; 4])> = sel_ids
                                .iter()
                                .filter_map(|id| {
                                    let n = self.state.doc.find_node(id)?;
                                    if n.locked {
                                        return None;
                                    }
                                    Some((id.clone(), n.bounds()))
                                })
                                .collect();
                            if !snapshots.is_empty() {
                                interaction.drag = Some(DragMode::MultiResize {
                                    handle,
                                    orig_union: union,
                                    snapshots,
                                    start_doc: doc_pt,
                                    moved: false,
                                });
                                return Some(canvas::Action::capture());
                            }
                        } else if sel_ids.len() == 1
                            && let Some(sel) = self.state.doc.find_node(&sel_ids[0])
                            && !sel.locked
                            && let Some(handle) =
                                self.hit_rect_handle(pos, sel.bounds(), ab, scale)
                        {
                            interaction.drag = Some(DragMode::Resize {
                                id: sel.id.clone(),
                                handle,
                                orig_bounds: sel.bounds(),
                                start_doc: doc_pt,
                                moved: false,
                            });
                            return Some(canvas::Action::capture());
                        }

                        // 2. Hit-test top layer under cursor
                        if let Some(hit_id) = self.state.doc.hit_test_top(doc_pt[0], doc_pt[1]) {
                            if interaction.shift_held {
                                return Some(
                                    canvas::Action::publish(Message::Design(
                                        DesignMessage::ToggleSelectNode(hit_id),
                                    ))
                                    .and_capture(),
                                );
                            }
                            if sel_ids.len() > 1 && sel_ids.contains(&hit_id) {
                                interaction.drag = Some(DragMode::MultiMove {
                                    start_doc: doc_pt,
                                    last_doc: doc_pt,
                                    moved: false,
                                    alt_cloned: false,
                                });
                                return Some(canvas::Action::capture());
                            }
                            interaction.drag = Some(DragMode::Move {
                                id: hit_id.clone(),
                                start_doc: doc_pt,
                                last_doc: doc_pt,
                                moved: false,
                                alt_cloned: false,
                            });
                            return Some(
                                canvas::Action::publish(Message::Design(DesignMessage::SelectNode(
                                    Some(hit_id),
                                )))
                                .and_capture(),
                            );
                        }

                        // 3. Clicked empty space -> start Marquee Box Selection!
                        interaction.drag = Some(DragMode::MarqueeSelect {
                            start_doc: doc_pt,
                            cur_doc: doc_pt,
                        });
                        Some(canvas::Action::capture())
                    }
                    DesignTool::DirectSelect => {
                        if let Some(sel) = self.state.selected_node()
                            && !sel.locked
                        {
                            if let Some((index, handle)) = self.hit_bezier_handle(pos, sel, ab, scale) {
                                interaction.hovered_bezier = Some((index, handle));
                                interaction.drag = Some(DragMode::BezierDrag {
                                    id: sel.id.clone(),
                                    index,
                                    handle,
                                    moved: false,
                                });
                                return Some(
                                    canvas::Action::publish(Message::Design(
                                        DesignMessage::SelectBezierAnchor(Some((sel.id.clone(), index))),
                                    ))
                                    .and_capture(),
                                );
                            }
                            if let Some((seg_index, t, _)) = self.hit_path_segment(pos, sel, ab, scale) {
                                interaction.drag = Some(DragMode::SegmentBend {
                                    id: sel.id.clone(),
                                    seg_index,
                                    t,
                                    last_doc: doc_pt,
                                    moved: false,
                                });
                                return Some(canvas::Action::capture());
                            }
                        }
                        if let Some(hit_id) = self.state.doc.hit_test_top(doc_pt[0], doc_pt[1]) {
                            let is_unlocked = self
                                .state
                                .doc
                                .find_node(&hit_id)
                                .is_some_and(|n| !n.locked);
                            if is_unlocked {
                                interaction.drag = Some(DragMode::Move {
                                    id: hit_id.clone(),
                                    start_doc: doc_pt,
                                    last_doc: doc_pt,
                                    moved: false,
                                    alt_cloned: false,
                                });
                            }
                            return Some(
                                canvas::Action::publish(Message::Design(DesignMessage::SelectNode(
                                    Some(hit_id),
                                )))
                                .and_capture(),
                            );
                        }
                        Some(
                            canvas::Action::publish(Message::Design(
                                DesignMessage::SelectBezierAnchor(None),
                            ))
                            .and_capture(),
                        )
                    }
                    DesignTool::Pen => {
                        // 1. Clicking near first anchor closes the path!
                        if self.state.pen_draft.len() >= 2 {
                            let first = self.doc_to_screen(self.state.pen_draft[0].anchor, ab, scale);
                            if (pos.x - first.x).hypot(pos.y - first.y) <= 10.0 {
                                return Some(
                                    canvas::Action::publish(Message::Design(
                                        DesignMessage::PenFinish { closed: true },
                                    ))
                                    .and_capture(),
                                );
                            }
                        }
                        // 2. Clicking the last placed anchor cuts its out-handle for a sharp corner!
                        if let Some(last) = self.state.pen_draft.last()
                            && last.handle_out.is_some()
                        {
                            let sl = self.doc_to_screen(last.anchor, ab, scale);
                            if (pos.x - sl.x).hypot(pos.y - sl.y) <= 11.0 {
                                return Some(
                                    canvas::Action::publish(Message::Design(
                                        DesignMessage::PenCutLastHandleOut,
                                    ))
                                    .and_capture(),
                                );
                            }
                        }
                        // 3. When idle on a selected path: click anchor to delete (-), click curve to insert (+)
                        if self.state.pen_draft.is_empty()
                            && let Some(sel) = self.state.selected_node()
                            && !sel.locked
                            && let NodeKind::Path { points, .. } = &sel.kind
                        {
                            for (idx, pt) in points.iter().enumerate() {
                                let sa = self.doc_to_screen(pt.anchor, ab, scale);
                                if (pos.x - sa.x).hypot(pos.y - sa.y) <= 11.0 {
                                    return Some(
                                        canvas::Action::publish(Message::Design(
                                            DesignMessage::DeleteBezierPoint {
                                                id: sel.id.clone(),
                                                index: idx,
                                            },
                                        ))
                                        .and_capture(),
                                    );
                                }
                            }
                            if let Some((seg_index, t, _)) = self.hit_path_segment(pos, sel, ab, scale) {
                                return Some(
                                    canvas::Action::publish(Message::Design(
                                        DesignMessage::InsertBezierPoint {
                                            id: sel.id.clone(),
                                            seg_index,
                                            t,
                                        },
                                    ))
                                    .and_capture(),
                                );
                            }
                        }
                        interaction.drag = Some(DragMode::PenHandleDrag {
                            anchor: doc_pt,
                            handle_in: None,
                            cur_doc: doc_pt,
                            broken: false,
                        });
                        Some(canvas::Action::capture())
                    }
                    DesignTool::Pencil => {
                        interaction.drag = Some(DragMode::PencilDraw {
                            points: vec![doc_pt],
                        });
                        Some(canvas::Action::capture())
                    }
                    DesignTool::Brush | DesignTool::Eraser => {
                        interaction.drag = Some(DragMode::RasterPaint {
                            points: vec![doc_pt],
                            erase: self.state.tool == DesignTool::Eraser,
                        });
                        Some(canvas::Action::capture())
                    }
                    tool @ (DesignTool::Rect
                    | DesignTool::Ellipse
                    | DesignTool::Line
                    | DesignTool::Text) => {
                        interaction.drag = Some(DragMode::ShapeCreate {
                            tool,
                            start_doc: doc_pt,
                            cur_doc: doc_pt,
                        });
                        Some(canvas::Action::capture())
                    }
                }
            }
            mouse::Event::CursorMoved { .. } => {
                let pos = local?;
                let doc_pt = self.screen_to_doc(pos, bounds.size());
                let Some(drag) = interaction.drag.as_mut() else {
                    interaction.pen_hover = None;
                    if self.state.tool == DesignTool::DirectSelect {
                        let next_hov = self
                            .state
                            .selected_node()
                            .filter(|n| !n.locked)
                            .and_then(|sel| self.hit_bezier_handle(pos, sel, ab, scale));
                        let next_seg = if next_hov.is_none() {
                            self.state
                                .selected_node()
                                .filter(|n| !n.locked)
                                .and_then(|sel| self.hit_path_segment(pos, sel, ab, scale))
                                .map(|(_, _, sp)| sp)
                        } else {
                            None
                        };
                        if interaction.hovered_bezier != next_hov
                            || interaction.hovered_segment != next_seg
                        {
                            interaction.hovered_bezier = next_hov;
                            interaction.hovered_segment = next_seg;
                            return Some(canvas::Action::request_redraw());
                        }
                        return None;
                    }
                    interaction.hovered_bezier = None;
                    interaction.hovered_segment = None;
                    if self.state.tool == DesignTool::Pen {
                        if let Some(last) = self.state.pen_draft.last()
                            && last.handle_out.is_some()
                        {
                            let sl = self.doc_to_screen(last.anchor, ab, scale);
                            if (pos.x - sl.x).hypot(pos.y - sl.y) <= 11.0 {
                                interaction.pen_hover = Some(PenHoverHint::CutLastHandle(sl));
                            }
                        } else if self.state.pen_draft.is_empty()
                            && let Some(sel) = self.state.selected_node()
                            && !sel.locked
                            && let NodeKind::Path { points, .. } = &sel.kind
                        {
                            if let Some(sa) = points.iter().find_map(|pt| {
                                let p = self.doc_to_screen(pt.anchor, ab, scale);
                                ((pos.x - p.x).hypot(pos.y - p.y) <= 11.0).then_some(p)
                            }) {
                                interaction.pen_hover = Some(PenHoverHint::DeleteAnchor(sa));
                            } else if let Some((_, _, sp)) = self.hit_path_segment(pos, sel, ab, scale) {
                                interaction.pen_hover = Some(PenHoverHint::InsertPoint(sp));
                            }
                        }
                        return Some(canvas::Action::request_redraw());
                    }
                    return if matches!(self.state.tool, DesignTool::Brush | DesignTool::Eraser) {
                        Some(canvas::Action::request_redraw())
                    } else {
                        None
                    };
                };
                match drag {
                    DragMode::Pan { last_screen } => {
                        let dx = pos.x - last_screen.x;
                        let dy = pos.y - last_screen.y;
                        *last_screen = pos;
                        Some(
                            canvas::Action::publish(Message::Design(DesignMessage::PanDelta(
                                dx, dy,
                            )))
                            .and_capture(),
                        )
                    }
                    DragMode::Move {
                        id,
                        start_doc,
                        last_doc,
                        moved,
                        alt_cloned,
                    } => {
                        let target_pt = if interaction.shift_held {
                            let tdx = doc_pt[0] - start_doc[0];
                            let tdy = doc_pt[1] - start_doc[1];
                            if tdx.abs() >= tdy.abs() {
                                [doc_pt[0], start_doc[1]]
                            } else {
                                [start_doc[0], doc_pt[1]]
                            }
                        } else {
                            doc_pt
                        };
                        let raw_dx = target_pt[0] - last_doc[0];
                        let raw_dy = target_pt[1] - last_doc[1];
                        if raw_dx.abs() < 0.25 && raw_dy.abs() < 0.25 {
                            return Some(canvas::Action::capture());
                        }
                        let id_clone = id.clone();
                        let first_move = !*moved;
                        *moved = true;
                        *last_doc = target_pt;
                        if first_move && interaction.alt_held && !*alt_cloned {
                            *alt_cloned = true;
                            return Some(
                                canvas::Action::publish(Message::Design(
                                    DesignMessage::AltCloneSelectedAndMove {
                                        dx: raw_dx,
                                        dy: raw_dy,
                                    },
                                ))
                                .and_capture(),
                            );
                        }
                        let (sdx, sdy, sx, sy) = if *alt_cloned {
                            (raw_dx, raw_dy, None, None)
                        } else if let Some(n) = self.state.doc.find_node(&id_clone) {
                            self.compute_snap_bounds(n.bounds(), std::slice::from_ref(&id_clone), raw_dx, raw_dy)
                        } else {
                            (raw_dx, raw_dy, None, None)
                        };
                        interaction.snap_x = sx;
                        interaction.snap_y = sy;
                        let msg = if *alt_cloned {
                            DesignMessage::MoveSelectedNodes {
                                dx: sdx,
                                dy: sdy,
                                commit_undo: false,
                            }
                        } else {
                            DesignMessage::MoveNode {
                                id: id_clone,
                                dx: sdx,
                                dy: sdy,
                                commit_undo: first_move,
                            }
                        };
                        Some(canvas::Action::publish(Message::Design(msg)).and_capture())
                    }
                    DragMode::MultiMove {
                        start_doc,
                        last_doc,
                        moved,
                        alt_cloned,
                    } => {
                        let target_pt = if interaction.shift_held {
                            let tdx = doc_pt[0] - start_doc[0];
                            let tdy = doc_pt[1] - start_doc[1];
                            if tdx.abs() >= tdy.abs() {
                                [doc_pt[0], start_doc[1]]
                            } else {
                                [start_doc[0], doc_pt[1]]
                            }
                        } else {
                            doc_pt
                        };
                        let raw_dx = target_pt[0] - last_doc[0];
                        let raw_dy = target_pt[1] - last_doc[1];
                        if raw_dx.abs() < 0.25 && raw_dy.abs() < 0.25 {
                            return Some(canvas::Action::capture());
                        }
                        let first_move = !*moved;
                        *moved = true;
                        *last_doc = target_pt;
                        if first_move && interaction.alt_held && !*alt_cloned {
                            *alt_cloned = true;
                            return Some(
                                canvas::Action::publish(Message::Design(
                                    DesignMessage::AltCloneSelectedAndMove {
                                        dx: raw_dx,
                                        dy: raw_dy,
                                    },
                                ))
                                .and_capture(),
                            );
                        }
                        let sel_ids = self.state.effective_selected_ids();
                        let (sdx, sdy, sx, sy) = if let Some(u) = self.state.doc.union_bounds(&sel_ids) {
                            self.compute_snap_bounds(u, &sel_ids, raw_dx, raw_dy)
                        } else {
                            (raw_dx, raw_dy, None, None)
                        };
                        interaction.snap_x = sx;
                        interaction.snap_y = sy;
                        Some(
                            canvas::Action::publish(Message::Design(
                                DesignMessage::MoveSelectedNodes {
                                    dx: sdx,
                                    dy: sdy,
                                    commit_undo: first_move && !*alt_cloned,
                                },
                            ))
                            .and_capture(),
                        )
                    }
                    DragMode::MarqueeSelect { cur_doc, .. } => {
                        *cur_doc = doc_pt;
                        Some(canvas::Action::request_redraw().and_capture())
                    }
                    DragMode::Resize { id, handle, orig_bounds, start_doc, moved } => {
                        let dx = doc_pt[0] - start_doc[0];
                        let dy = doc_pt[1] - start_doc[1];
                        let keep_aspect = interaction.shift_held || self.state.lock_aspect_ratio;
                        let new_b = compute_resized_bounds(
                            *orig_bounds,
                            *handle,
                            dx,
                            dy,
                            keep_aspect,
                            interaction.alt_held,
                        );
                        let first_move = !*moved;
                        *moved = true;
                        Some(
                            canvas::Action::publish(Message::Design(DesignMessage::ResizeNode {
                                id: id.clone(),
                                bounds: new_b,
                                commit_undo: first_move,
                            }))
                            .and_capture(),
                        )
                    }
                    DragMode::MultiResize {
                        handle,
                        orig_union,
                        snapshots,
                        start_doc,
                        moved,
                    } => {
                        let dx = doc_pt[0] - start_doc[0];
                        let dy = doc_pt[1] - start_doc[1];
                        let keep_aspect = interaction.shift_held || self.state.lock_aspect_ratio;
                        let new_union = compute_resized_bounds(
                            *orig_union,
                            *handle,
                            dx,
                            dy,
                            keep_aspect,
                            interaction.alt_held,
                        );
                        let first_move = !*moved;
                        *moved = true;
                        Some(
                            canvas::Action::publish(Message::Design(
                                DesignMessage::ResizeSelectedGroup {
                                    orig_union: *orig_union,
                                    new_union,
                                    snapshots: snapshots.clone(),
                                    commit_undo: first_move,
                                },
                            ))
                            .and_capture(),
                        )
                    }
                    DragMode::CropResize { handle, orig_rect, start_doc } => {
                        let dx = doc_pt[0] - start_doc[0];
                        let dy = doc_pt[1] - start_doc[1];
                        let next = compute_resized_bounds(
                            *orig_rect,
                            *handle,
                            dx,
                            dy,
                            interaction.shift_held,
                            interaction.alt_held,
                        );
                        Some(
                            canvas::Action::publish(Message::Design(
                                DesignMessage::UpdateCropDraft(next),
                            ))
                            .and_capture(),
                        )
                    }
                    DragMode::CropMove { orig_rect, start_doc } => {
                        let dx = doc_pt[0] - start_doc[0];
                        let dy = doc_pt[1] - start_doc[1];
                        let next = [orig_rect[0] + dx, orig_rect[1] + dy, orig_rect[2], orig_rect[3]];
                        Some(
                            canvas::Action::publish(Message::Design(
                                DesignMessage::UpdateCropDraft(next),
                            ))
                            .and_capture(),
                        )
                    }
                    DragMode::CropDraw { start_doc } => {
                        let end = constrain_shape_end(DesignTool::Rect, *start_doc, doc_pt, interaction.shift_held);
                        let x = start_doc[0].min(end[0]);
                        let y = start_doc[1].min(end[1]);
                        let w = (end[0] - start_doc[0]).abs().max(8.0);
                        let h = (end[1] - start_doc[1]).abs().max(8.0);
                        Some(
                            canvas::Action::publish(Message::Design(
                                DesignMessage::UpdateCropDraft([x, y, w, h]),
                            ))
                            .and_capture(),
                        )
                    }
                    DragMode::BezierDrag { id, index, handle, moved } => {
                        let first_move = !*moved;
                        *moved = true;
                        interaction.hovered_bezier = Some((*index, *handle));
                        Some(
                            canvas::Action::publish(Message::Design(
                                DesignMessage::UpdateBezierPoint {
                                    id: id.clone(),
                                    index: *index,
                                    handle: *handle,
                                    pos: doc_pt,
                                    break_tangent: interaction.alt_held,
                                    commit_undo: first_move,
                                },
                            ))
                            .and_capture(),
                        )
                    }
                    DragMode::SegmentBend { id, seg_index, t, last_doc, moved } => {
                        let dx = doc_pt[0] - last_doc[0];
                        let dy = doc_pt[1] - last_doc[1];
                        if dx.abs() < 0.2 && dy.abs() < 0.2 {
                            return Some(canvas::Action::capture());
                        }
                        let first_move = !*moved;
                        *moved = true;
                        *last_doc = doc_pt;
                        Some(
                            canvas::Action::publish(Message::Design(
                                DesignMessage::BendBezierSegment {
                                    id: id.clone(),
                                    seg_index: *seg_index,
                                    t: *t,
                                    delta: [dx, dy],
                                    commit_undo: first_move,
                                },
                            ))
                            .and_capture(),
                        )
                    }
                    DragMode::ShapeCreate { tool, start_doc, cur_doc } => {
                        *cur_doc = constrain_shape_end(*tool, *start_doc, doc_pt, interaction.shift_held);
                        Some(canvas::Action::request_redraw().and_capture())
                    }
                    DragMode::PenHandleDrag { anchor, handle_in, cur_doc, broken } => {
                        if interaction.alt_held && !*broken {
                            *handle_in = Some([
                                2.0 * anchor[0] - cur_doc[0],
                                2.0 * anchor[1] - cur_doc[1],
                            ]);
                            *broken = true;
                        }
                        *cur_doc = doc_pt;
                        Some(canvas::Action::request_redraw().and_capture())
                    }
                    DragMode::PencilDraw { points } | DragMode::RasterPaint { points, .. } => {
                        if points
                            .last()
                            .is_none_or(|p| (p[0] - doc_pt[0]).hypot(p[1] - doc_pt[1]) >= 1.5)
                        {
                            points.push(doc_pt);
                        }
                        Some(canvas::Action::request_redraw().and_capture())
                    }
                }
            }
            mouse::Event::ButtonReleased(mouse::Button::Left | mouse::Button::Middle) => {
                interaction.snap_x = None;
                interaction.snap_y = None;
                let Some(drag) = interaction.drag.take() else {
                    return None;
                };
                match drag {
                    DragMode::MarqueeSelect { start_doc, cur_doc } => {
                        let x = start_doc[0].min(cur_doc[0]);
                        let y = start_doc[1].min(cur_doc[1]);
                        let w = (cur_doc[0] - start_doc[0]).abs();
                        let h = (cur_doc[1] - start_doc[1]).abs();
                        if w < 4.0 && h < 4.0 {
                            return Some(
                                canvas::Action::publish(Message::Design(
                                    DesignMessage::SelectNode(None),
                                ))
                                .and_capture(),
                            );
                        }
                        let mut hits = self.state.doc.hit_test_rect(x, y, w, h);
                        if interaction.shift_held {
                            let mut combined = self.state.effective_selected_ids();
                            for id in hits {
                                if !combined.contains(&id) {
                                    combined.push(id);
                                }
                            }
                            hits = combined;
                        }
                        Some(
                            canvas::Action::publish(Message::Design(
                                DesignMessage::SetMultiSelection(hits),
                            ))
                            .and_capture(),
                        )
                    }
                    DragMode::ShapeCreate { tool, start_doc, cur_doc } => Some(
                        canvas::Action::publish(Message::Design(
                            DesignMessage::CreateShapeFromDrag {
                                tool,
                                start: start_doc,
                                end: cur_doc,
                            },
                        ))
                        .and_capture(),
                    ),
                    DragMode::PenHandleDrag { anchor, handle_in, cur_doc, broken } => {
                        let dist = (cur_doc[0] - anchor[0]).hypot(cur_doc[1] - anchor[1]);
                        let handle_out = (dist >= 4.0).then_some(cur_doc);
                        let resolved_in = if broken {
                            handle_in
                        } else {
                            handle_out.map(|ho| [2.0 * anchor[0] - ho[0], 2.0 * anchor[1] - ho[1]])
                        };
                        Some(
                            canvas::Action::publish(Message::Design(DesignMessage::PenAddPoint {
                                anchor,
                                handle_in: resolved_in,
                                handle_out,
                            }))
                            .and_capture(),
                        )
                    }
                    DragMode::PencilDraw { points } => Some(
                        canvas::Action::publish(Message::Design(
                            DesignMessage::CommitPencilStroke(points),
                        ))
                        .and_capture(),
                    ),
                    DragMode::RasterPaint { points, erase } => Some(
                        canvas::Action::publish(Message::Design(
                            DesignMessage::CommitRasterStroke { points, erase },
                        ))
                        .and_capture(),
                    ),
                    _ => Some(canvas::Action::request_redraw().and_capture()),
                }
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        interaction: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut bg_frame = canvas::Frame::new(renderer, bounds.size());
        let dark = self.palette.bg_paper.r < 0.5;

        // 1. Subtle pasteboard background + dot grid
        let board_bg = if dark {
            Color::from_rgb8(0x16, 0x19, 0x1E)
        } else {
            Color::from_rgb8(0xEE, 0xF2, 0xF0)
        };
        bg_frame.fill_rectangle(Point::ORIGIN, bounds.size(), board_bg);
        let dot_color = if dark {
            Color::from_rgba8(255, 255, 255, 0.08)
        } else {
            Color::from_rgba8(15, 23, 42, 0.09)
        };
        let step = 24.0f32;
        let mut gy = step * 0.5;
        while gy < bounds.height {
            let mut gx = step * 0.5;
            while gx < bounds.width {
                bg_frame.fill_rectangle(Point::new(gx, gy), Size::new(1.5, 1.5), dot_color);
                gx += step;
            }
            gy += step;
        }

        // 2. Artboard shadow + surface (separate Geometry so iced_wgpu `with_clip` never Z-inverts)
        let ab = self.artboard_rect(bounds.size());
        let scale = self.scale(bounds.size());
        bg_frame.fill_rectangle(
            Point::new(ab.x + 6.0, ab.y + 8.0),
            ab.size(),
            Color::from_rgba8(0, 0, 0, if dark { 0.36 } else { 0.10 }),
        );
        bg_frame.fill_rectangle(
            ab.position(),
            ab.size(),
            to_color(self.state.doc.artboard.background, 1.0),
        );

        // 3. Render either the selected Dynamic Art Textbook step snapshot or live layers
        let reveal_anim = self.state.reveal_anim.as_ref();
        let mut content_frame = canvas::Frame::new(renderer, bounds.size());
        content_frame.with_clip(ab, |clipped| {
            if let Some(step_idx) = self.state.active_step_index
                && let Some(Some(handle)) = self.state.step_textures.get(step_idx)
            {
                clipped.draw_image(ab, handle);
                return;
            }
            for (idx, node) in self.state.doc.layers.iter().enumerate() {
                let entering_progress = match reveal_anim.and_then(|a| a.layer_reveal_progress(idx)) {
                    Some(p) if p <= 0.0 => continue,
                    other => other,
                };
                if !node.visible || node.opacity <= 0.001 {
                    continue;
                }
                let mut eff_clip = ab;
                if let Some(bi) = self.state.doc.clip_base_index(idx)
                    && let Some(base) = self.state.doc.layers.get(bi)
                {
                    let [bx, by, bw, bh] = base.bounds();
                    let br = Rectangle {
                        x: ab.x + bx * scale,
                        y: ab.y + by * scale,
                        width: bw * scale,
                        height: bh * scale,
                    };
                    if let Some(inter) = eff_clip.intersection(&br) {
                        eff_clip = inter;
                    } else {
                        continue;
                    }
                }
                if let Some([cx, cy, cw, ch]) = node.clip_rect {
                    let cr = Rectangle {
                        x: ab.x + cx * scale,
                        y: ab.y + cy * scale,
                        width: cw * scale,
                        height: ch * scale,
                    };
                    if let Some(inter) = eff_clip.intersection(&cr) {
                        eff_clip = inter;
                    } else {
                        continue;
                    }
                }
                let tex = reveal_anim
                    .and_then(|a| a.raster_texture_override(&node.id))
                    .or_else(|| self.state.raster_textures.get(&node.id));
                if eff_clip != ab {
                    clipped.with_clip(eff_clip, |sub| {
                        if let Some(p) = entering_progress {
                            let _ = draw_design_node_animated(sub, node, ab, scale, tex, p);
                        } else {
                            draw_design_node(sub, node, ab, scale, tex);
                        }
                    });
                } else if let Some(p) = entering_progress {
                    let _ = draw_design_node_animated(clipped, node, ab, scale, tex, p);
                } else {
                    draw_design_node(clipped, node, ab, scale, tex);
                }
            }

            // Live raster stroke preview while painting (WYSIWYG exact brush color & opacity)
            if let Some(DragMode::RasterPaint { points, erase }) = &interaction.drag
                && !points.is_empty()
            {
                let preview_color = if *erase {
                    Color::from_rgba8(255, 255, 255, 0.75)
                } else {
                    to_color(self.state.brush_color, self.state.brush.opacity.clamp(0.18, 1.0))
                };
                let stroke_path = canvas::Path::new(|p| {
                    let p0 = self.doc_to_screen(points[0], ab, scale);
                    p.move_to(p0);
                    for pt in points.iter().skip(1) {
                        p.line_to(self.doc_to_screen(*pt, ab, scale));
                    }
                });
                clipped.stroke(
                    &stroke_path,
                    canvas::Stroke::default()
                        .with_color(preview_color)
                        .with_width((self.state.brush_radius * 2.0 * scale).max(2.0))
                        .with_line_cap(canvas::LineCap::Round)
                        .with_line_join(canvas::LineJoin::Round),
                );
            }
        });

        // 4. Overlay Geometry: artboard frame, selection handles, Bezier controls, guides & cursors
        let mut frame = canvas::Frame::new(renderer, bounds.size());

        // Artboard subtle border + dimension caption
        frame.stroke(
            &canvas::Path::rectangle(ab.position(), ab.size()),
            canvas::Stroke::default()
                .with_color(Color::from_rgba8(15, 23, 42, if dark { 0.35 } else { 0.14 }))
                .with_width(1.0),
        );
        frame.fill_text(canvas::Text {
            content: format!(
                "{} · {}×{}",
                self.state.doc.artboard.name,
                self.state.doc.artboard.width.round() as i32,
                self.state.doc.artboard.height.round() as i32
            ),
            position: Point::new(
                ab.x,
                (ab.y - 18.0).max(if self.state.show_rulers { 24.0 } else { 4.0 }),
            ),
            color: if dark {
                Color::from_rgba8(203, 213, 225, 0.72)
            } else {
                Color::from_rgba8(71, 85, 105, 0.78)
            },
            size: Pixels(11.0),
            font: ui_font(),
            ..canvas::Text::default()
        });

        let accent = Color::from_rgb8(0x1D, 0x9E, 0x75);

        // Optional Artboard Layout Grid (toggleable from Options Bar)
        if self.state.show_grid {
            let minor = 32.0f32;
            let major = 128.0f32;
            let minor_c = Color::from_rgba8(14, 165, 233, if dark { 0.14 } else { 0.11 });
            let major_c = Color::from_rgba8(14, 165, 233, if dark { 0.28 } else { 0.22 });
            let mut gx = minor;
            while gx < self.state.doc.artboard.width {
                let sx = ab.x + gx * scale;
                let is_major = (gx % major).abs() < 0.5;
                frame.stroke(
                    &canvas::Path::line(Point::new(sx, ab.y), Point::new(sx, ab.y + ab.height)),
                    canvas::Stroke::default()
                        .with_color(if is_major { major_c } else { minor_c })
                        .with_width(if is_major { 1.0 } else { 0.7 }),
                );
                gx += minor;
            }
            let mut gy = minor;
            while gy < self.state.doc.artboard.height {
                let sy = ab.y + gy * scale;
                let is_major = (gy % major).abs() < 0.5;
                frame.stroke(
                    &canvas::Path::line(Point::new(ab.x, sy), Point::new(ab.x + ab.width, sy)),
                    canvas::Stroke::default()
                        .with_color(if is_major { major_c } else { minor_c })
                        .with_width(if is_major { 1.0 } else { 0.7 }),
                );
                gy += minor;
            }
        }

        // 4. Smart snapping guides
        if self.state.snap_enabled && let Some(sx) = interaction.snap_x {
            let x = ab.x + sx * scale;
            let guide = canvas::Path::line(Point::new(x, ab.y), Point::new(x, ab.y + ab.height));
            frame.stroke(
                &guide,
                canvas::Stroke::default()
                    .with_color(Color::from_rgb8(0xEC, 0x48, 0x99))
                    .with_width(1.0),
            );
        }
        if self.state.snap_enabled && let Some(sy) = interaction.snap_y {
            let y = ab.y + sy * scale;
            let guide = canvas::Path::line(Point::new(ab.x, y), Point::new(ab.x + ab.width, y));
            frame.stroke(
                &guide,
                canvas::Stroke::default()
                    .with_color(Color::from_rgb8(0xEC, 0x48, 0x99))
                    .with_width(1.0),
            );
        }

        // 5. Selection (single or multi-layer group), Crop overlay & DirectSelect Bezier handles
        let sel_ids = self.state.effective_selected_ids();
        if self.state.tool != DesignTool::Crop && !sel_ids.is_empty() && reveal_anim.is_none() {
            // Subtle outline around each member when multi-selected
            if sel_ids.len() > 1 {
                for id in &sel_ids {
                    if let Some(n) = self.state.doc.find_node(id) {
                        let [x, y, w, h] = n.bounds();
                        let sr = Rectangle {
                            x: ab.x + x * scale,
                            y: ab.y + y * scale,
                            width: w * scale,
                            height: h * scale,
                        };
                        frame.stroke(
                            &canvas::Path::rectangle(sr.position(), sr.size()),
                            canvas::Stroke::default()
                                .with_color(accent.scale_alpha(0.55))
                                .with_width(1.0),
                        );
                    }
                }
            }

            if let Some([ux, uy, uw, uh]) = self.state.doc.union_bounds(&sel_ids) {
                let sr = Rectangle {
                    x: ab.x + ux * scale,
                    y: ab.y + uy * scale,
                    width: uw * scale,
                    height: uh * scale,
                };
                frame.stroke(
                    &canvas::Path::rectangle(sr.position(), sr.size()),
                    canvas::Stroke::default().with_color(accent).with_width(1.6),
                );

                // Show non-destructive clip_rect outline in subtle amber dashed line if present
                if sel_ids.len() == 1
                    && let Some(sel) = self.state.doc.find_node(&sel_ids[0])
                    && let Some([cx, cy, cw, ch]) = sel.clip_rect
                {
                    let cr = Rectangle {
                        x: ab.x + cx * scale,
                        y: ab.y + cy * scale,
                        width: cw * scale,
                        height: ch * scale,
                    };
                    let mut st = canvas::Stroke::default()
                        .with_color(Color::from_rgb8(0xF5, 0x9E, 0x0B))
                        .with_width(1.3);
                    st.line_dash = canvas::LineDash {
                        segments: &[5.0, 4.0],
                        offset: 0,
                    };
                    frame.stroke(&canvas::Path::rectangle(cr.position(), cr.size()), st);
                }

                let any_unlocked = sel_ids
                    .iter()
                    .any(|id| self.state.doc.find_node(id).is_some_and(|n| !n.locked));
                if self.state.tool == DesignTool::Select && any_unlocked {
                    for pt in [
                        Point::new(sr.x, sr.y),
                        Point::new(sr.center_x(), sr.y),
                        Point::new(sr.x + sr.width, sr.y),
                        Point::new(sr.x + sr.width, sr.center_y()),
                        Point::new(sr.x + sr.width, sr.y + sr.height),
                        Point::new(sr.center_x(), sr.y + sr.height),
                        Point::new(sr.x, sr.y + sr.height),
                        Point::new(sr.x, sr.center_y()),
                    ] {
                        let hr = Rectangle::new(Point::new(pt.x - 4.0, pt.y - 4.0), Size::new(8.0, 8.0));
                        frame.fill_rectangle(hr.position(), hr.size(), Color::WHITE);
                        frame.stroke(
                            &canvas::Path::rectangle(hr.position(), hr.size()),
                            canvas::Stroke::default().with_color(accent).with_width(1.5),
                        );
                    }
                    // Live dimension + multi-select / Shift aspect-lock badge
                    let aspect_tag = if (interaction.shift_held || self.state.lock_aspect_ratio)
                        && matches!(
                            interaction.drag,
                            Some(DragMode::Resize { .. } | DragMode::MultiResize { .. })
                        )
                    {
                        " · 等比锁定"
                    } else {
                        ""
                    };
                    let badge = if sel_ids.len() > 1 {
                        format!(
                            "已选 {} 层 · {:.0}×{:.0}{aspect_tag}",
                            sel_ids.len(),
                            uw,
                            uh
                        )
                    } else if !aspect_tag.is_empty() {
                        format!("{:.0}×{:.0}{aspect_tag}", uw, uh)
                    } else {
                        String::new()
                    };
                    if !badge.is_empty() {
                        let bx = sr.x;
                        let by = (sr.y + sr.height + 6.0).min(bounds.height - 20.0);
                        frame.fill_rectangle(
                            Point::new(bx, by),
                            Size::new((badge.chars().count() as f32 * 7.2 + 12.0).max(76.0), 18.0),
                            accent,
                        );
                        frame.fill_text(canvas::Text {
                            content: badge,
                            position: Point::new(bx + 6.0, by + 3.0),
                            color: Color::WHITE,
                            size: Pixels(10.0),
                            font: mono_font(),
                            ..canvas::Text::default()
                        });
                    }
                } else if self.state.tool == DesignTool::DirectSelect
                    && sel_ids.len() == 1
                    && let Some(sel) = self.state.doc.find_node(&sel_ids[0])
                    && let NodeKind::Path { points, closed, .. } = &sel.kind
                {
                    let sel_anchor_idx = self
                        .state
                        .selected_anchor
                        .as_ref()
                        .filter(|(aid, _)| aid == &sel.id)
                        .map(|(_, idx)| *idx);
                    draw_bezier_handles(
                        &mut frame,
                        points,
                        *closed,
                        ab,
                        scale,
                        accent,
                        interaction.hovered_bezier,
                        sel_anchor_idx,
                    );
                    if let Some(sp) = interaction.hovered_segment {
                        frame.fill(&canvas::Path::circle(sp, 7.0), accent.scale_alpha(0.24));
                        frame.fill(&canvas::Path::circle(sp, 3.8), Color::WHITE);
                        frame.stroke(
                            &canvas::Path::circle(sp, 3.8),
                            canvas::Stroke::default().with_color(accent).with_width(1.6),
                        );
                    }
                }
            }
        }

        // 5b. Marquee box selection overlay
        if let Some(DragMode::MarqueeSelect { start_doc, cur_doc }) = &interaction.drag {
            let p0 = self.doc_to_screen(*start_doc, ab, scale);
            let p1 = self.doc_to_screen(*cur_doc, ab, scale);
            let rx = p0.x.min(p1.x);
            let ry = p0.y.min(p1.y);
            let rw = (p1.x - p0.x).abs();
            let rh = (p1.y - p0.y).abs();
            if rw > 2.0 || rh > 2.0 {
                frame.fill_rectangle(Point::new(rx, ry), Size::new(rw, rh), accent.scale_alpha(0.12));
                frame.stroke(
                    &canvas::Path::rectangle(Point::new(rx, ry), Size::new(rw, rh)),
                    canvas::Stroke::default().with_color(accent).with_width(1.2),
                );
            }
        }

        // 5c. Interactive Photoshop-style Crop Tool overlay (darkened scrim + Rule-of-Thirds + 8 handles)
        if self.state.tool == DesignTool::Crop
            && let Some([cx, cy, cw, ch]) = self.state.crop_rect_draft
        {
            let cr = Rectangle {
                x: ab.x + cx * scale,
                y: ab.y + cy * scale,
                width: cw * scale,
                height: ch * scale,
            };
            let scrim = Color::from_rgba8(10, 15, 22, 0.48);
            // 4 darkened strips around the crop box within the artboard
            let top_h = (cr.y - ab.y).max(0.0);
            if top_h > 0.5 {
                frame.fill_rectangle(ab.position(), Size::new(ab.width, top_h), scrim);
            }
            let bot_y = (cr.y + cr.height).max(ab.y);
            let bot_h = (ab.y + ab.height - bot_y).max(0.0);
            if bot_h > 0.5 {
                frame.fill_rectangle(Point::new(ab.x, bot_y), Size::new(ab.width, bot_h), scrim);
            }
            let mid_y = cr.y.max(ab.y);
            let mid_h = ((cr.y + cr.height).min(ab.y + ab.height) - mid_y).max(0.0);
            let left_w = (cr.x - ab.x).max(0.0);
            if left_w > 0.5 && mid_h > 0.5 {
                frame.fill_rectangle(Point::new(ab.x, mid_y), Size::new(left_w, mid_h), scrim);
            }
            let right_x = (cr.x + cr.width).max(ab.x);
            let right_w = (ab.x + ab.width - right_x).max(0.0);
            if right_w > 0.5 && mid_h > 0.5 {
                frame.fill_rectangle(Point::new(right_x, mid_y), Size::new(right_w, mid_h), scrim);
            }

            // Rule-of-Thirds grid lines inside crop rect
            let grid_c = Color::from_rgba8(255, 255, 255, 0.48);
            for k in [1.0 / 3.0, 2.0 / 3.0] {
                frame.stroke(
                    &canvas::Path::line(
                        Point::new(cr.x + cr.width * k, cr.y),
                        Point::new(cr.x + cr.width * k, cr.y + cr.height),
                    ),
                    canvas::Stroke::default().with_color(grid_c).with_width(0.9),
                );
                frame.stroke(
                    &canvas::Path::line(
                        Point::new(cr.x, cr.y + cr.height * k),
                        Point::new(cr.x + cr.width, cr.y + cr.height * k),
                    ),
                    canvas::Stroke::default().with_color(grid_c).with_width(0.9),
                );
            }
            frame.stroke(
                &canvas::Path::rectangle(cr.position(), cr.size()),
                canvas::Stroke::default().with_color(Color::WHITE).with_width(2.0),
            );
            for pt in [
                Point::new(cr.x, cr.y),
                Point::new(cr.center_x(), cr.y),
                Point::new(cr.x + cr.width, cr.y),
                Point::new(cr.x + cr.width, cr.center_y()),
                Point::new(cr.x + cr.width, cr.y + cr.height),
                Point::new(cr.center_x(), cr.y + cr.height),
                Point::new(cr.x, cr.y + cr.height),
                Point::new(cr.x, cr.center_y()),
            ] {
                let hr = Rectangle::new(Point::new(pt.x - 4.5, pt.y - 4.5), Size::new(9.0, 9.0));
                frame.fill_rectangle(hr.position(), hr.size(), accent);
                frame.stroke(
                    &canvas::Path::rectangle(hr.position(), hr.size()),
                    canvas::Stroke::default().with_color(Color::WHITE).with_width(1.6),
                );
            }
            let crop_label = format!("裁剪 {:.0}×{:.0} px · Enter 确认 / Esc 取消", cw, ch);
            let ly = (cr.y - 24.0).max(24.0);
            frame.fill_rectangle(
                Point::new(cr.x, ly),
                Size::new(220.0, 20.0),
                Color::from_rgba8(15, 23, 42, 0.88),
            );
            frame.fill_text(canvas::Text {
                content: crop_label,
                position: Point::new(cr.x + 8.0, ly + 4.0),
                color: Color::WHITE,
                size: Pixels(10.5),
                font: ui_font(),
                ..canvas::Text::default()
            });
        }

        // 6. Live Pen draft overlay (WYSIWYG active stroke color/width + real-time cubic Bezier bend)
        let live_stroke_color = to_color(self.state.active_stroke, 1.0);
        let live_stroke_w = (self.state.active_stroke_width.max(2.0) * scale).max(1.5);
        if !self.state.pen_draft.is_empty() {
            let preview_path = build_canvas_bezier(&self.state.pen_draft, false, ab, scale);
            frame.stroke(
                &preview_path,
                canvas::Stroke::default()
                    .with_color(live_stroke_color)
                    .with_width(live_stroke_w)
                    .with_line_cap(canvas::LineCap::Round)
                    .with_line_join(canvas::LineJoin::Round),
            );
            draw_bezier_handles(&mut frame, &self.state.pen_draft, true, ab, scale, accent, None, None);
            if !matches!(interaction.drag, Some(DragMode::PenHandleDrag { .. }))
                && let Some(cur) = interaction.cursor_screen
                && let Some(last) = self.state.pen_draft.last()
            {
                let from = self.doc_to_screen(last.anchor, ab, scale);
                let rubber = canvas::Path::new(|b| {
                    b.move_to(from);
                    if let Some(ho) = last.handle_out {
                        let c1 = self.doc_to_screen(ho, ab, scale);
                        b.bezier_curve_to(c1, cur, cur);
                    } else {
                        b.line_to(cur);
                    }
                });
                frame.stroke(
                    &rubber,
                    canvas::Stroke::default()
                        .with_color(live_stroke_color.scale_alpha(0.55))
                        .with_width(live_stroke_w * 0.85)
                        .with_line_cap(canvas::LineCap::Round),
                );
            }
        }
        if let Some(DragMode::PenHandleDrag { anchor, handle_in, cur_doc, broken }) = &interaction.drag {
            let sa = self.doc_to_screen(*anchor, ab, scale);
            let so = self.doc_to_screen(*cur_doc, ab, scale);
            let si = if *broken {
                handle_in.map(|h| self.doc_to_screen(h, ab, scale)).unwrap_or(sa)
            } else {
                Point::new(2.0 * sa.x - so.x, 2.0 * sa.y - so.y)
            };
            // Show live curved Bezier segment bending in real time as user drags the tangent handle!
            if let Some(prev) = self.state.pen_draft.last() {
                let p0 = self.doc_to_screen(prev.anchor, ab, scale);
                let c1 = prev
                    .handle_out
                    .map(|h| self.doc_to_screen(h, ab, scale))
                    .unwrap_or(p0);
                let seg = canvas::Path::new(|b| {
                    b.move_to(p0);
                    b.bezier_curve_to(c1, si, sa);
                });
                frame.stroke(
                    &seg,
                    canvas::Stroke::default()
                        .with_color(live_stroke_color)
                        .with_width(live_stroke_w)
                        .with_line_cap(canvas::LineCap::Round),
                );
            }
            frame.stroke(
                &canvas::Path::line(sa, si),
                canvas::Stroke::default().with_color(accent).with_width(1.3),
            );
            frame.stroke(
                &canvas::Path::line(sa, so),
                canvas::Stroke::default()
                    .with_color(if *broken { Color::from_rgb8(0xF5, 0x9E, 0x0B) } else { accent })
                    .with_width(1.4),
            );
            frame.fill(&canvas::Path::circle(sa, 4.5), accent);
            for hpt in [si, so] {
                frame.fill(&canvas::Path::circle(hpt, 4.2), Color::WHITE);
                frame.stroke(
                    &canvas::Path::circle(hpt, 4.2),
                    canvas::Stroke::default().with_color(accent).with_width(1.5),
                );
            }
        }
        if self.state.tool == DesignTool::Pen
            && interaction.drag.is_none()
            && let Some(hint) = &interaction.pen_hover
        {
            match *hint {
                PenHoverHint::InsertPoint(p) => draw_pen_action_badge(&mut frame, p, 0, accent),
                PenHoverHint::DeleteAnchor(p) => draw_pen_action_badge(&mut frame, p, 1, accent),
                PenHoverHint::CutLastHandle(p) => draw_pen_action_badge(&mut frame, p, 2, accent),
            }
        }

        // 7a. Subtle fading callout frame + live art-process narration while a new block dissolves in
        if let Some(([bx, by, bw, bh], maybe_note, alpha)) =
            reveal_anim.and_then(|a| a.active_block_callout())
        {
            let sr = Rectangle {
                x: ab.x + bx * scale,
                y: ab.y + by * scale,
                width: (bw * scale).max(8.0),
                height: (bh * scale).max(8.0),
            };
            let mut st = canvas::Stroke::default()
                .with_color(accent.scale_alpha(0.68 * alpha))
                .with_width(1.3);
            st.line_dash = canvas::LineDash {
                segments: &[6.0, 4.0],
                offset: 0,
            };
            frame.stroke(&canvas::Path::rectangle(sr.position(), sr.size()), st);
            if let Some(label) = maybe_note {
                let text_label = format!("▶ {label}");
                let est_w = (text_label.chars().count() as f32 * 10.5 + 16.0).min(bounds.width - 36.0).max(96.0);
                let px = sr.x.clamp(24.0, (bounds.width - est_w - 12.0).max(24.0));
                let py = if sr.y > 46.0 {
                    sr.y - 24.0
                } else {
                    (sr.y + 6.0).min(bounds.height - 28.0)
                };
                frame.fill_rectangle(
                    Point::new(px, py),
                    Size::new(est_w, 20.0),
                    Color::from_rgba8(15, 118, 110, 0.90 * alpha),
                );
                frame.fill_text(canvas::Text {
                    content: text_label,
                    position: Point::new(px + 7.0, py + 3.5),
                    color: Color::WHITE.scale_alpha(alpha),
                    size: Pixels(10.5),
                    font: ui_font(),
                    ..canvas::Text::default()
                });
            }
        }

        // 7. Live ShapeCreate / PencilDrag / Brush cursor overlays (WYSIWYG actual color & width!)
        if let Some(DragMode::ShapeCreate { tool, start_doc, cur_doc }) = &interaction.drag {
            let p0 = self.doc_to_screen(*start_doc, ab, scale);
            let p1 = self.doc_to_screen(*cur_doc, ab, scale);
            let rx = p0.x.min(p1.x);
            let ry = p0.y.min(p1.y);
            let rw = (p1.x - p0.x).abs().max(2.0);
            let rh = (p1.y - p0.y).abs().max(2.0);
            let path = match tool {
                DesignTool::Ellipse => ellipse_canvas_path(Rectangle::new(Point::new(rx, ry), Size::new(rw, rh))),
                DesignTool::Line => canvas::Path::line(p0, p1),
                _ => canvas::Path::rectangle(Point::new(rx, ry), Size::new(rw, rh)),
            };
            if matches!(tool, DesignTool::Rect | DesignTool::Ellipse) {
                frame.fill(&path, to_color(self.state.active_fill, 0.35));
            }
            frame.stroke(
                &path,
                canvas::Stroke::default()
                    .with_color(live_stroke_color)
                    .with_width(live_stroke_w)
                    .with_line_cap(canvas::LineCap::Round)
                    .with_line_join(canvas::LineJoin::Round),
            );
        }
        if let Some(DragMode::PencilDraw { points }) = &interaction.drag
            && points.len() >= 2
        {
            let p = canvas::Path::new(|b| {
                b.move_to(self.doc_to_screen(points[0], ab, scale));
                for pt in points.iter().skip(1) {
                    b.line_to(self.doc_to_screen(*pt, ab, scale));
                }
            });
            frame.stroke(
                &p,
                canvas::Stroke::default()
                    .with_color(live_stroke_color)
                    .with_width(live_stroke_w)
                    .with_line_cap(canvas::LineCap::Round)
                    .with_line_join(canvas::LineJoin::Round),
            );
        }
        if matches!(self.state.tool, DesignTool::Brush | DesignTool::Eraser)
            && let Some(cur) = interaction.cursor_screen
        {
            let r = (self.state.brush_radius * scale).max(3.0);
            frame.stroke(
                &canvas::Path::circle(cur, r),
                canvas::Stroke::default()
                    .with_color(if self.state.tool == DesignTool::Eraser {
                        Color::from_rgb8(0xEC, 0x48, 0x99)
                    } else {
                        to_color(self.state.brush_color, 0.9)
                    })
                    .with_width(1.3),
            );
        }

        // 5. Krita / Illustrator Pixel Rulers (Top + Left 20px strips with live cursor tracking)
        if self.state.show_rulers {
            draw_pixel_rulers(
                &mut frame,
                bounds.size(),
                ab,
                scale,
                dark,
                accent,
                interaction.cursor_screen,
            );
        }

        vec![
            bg_frame.into_geometry(),
            content_frame.into_geometry(),
            frame.into_geometry(),
        ]
    }

    fn mouse_interaction(
        &self,
        interaction: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        let Some(pos) = cursor.position_in(bounds) else {
            return mouse::Interaction::default();
        };
        let resize_cursor = |h: ResizeHandle| match h {
            ResizeHandle::TopLeft | ResizeHandle::BottomRight => {
                mouse::Interaction::ResizingDiagonallyDown
            }
            ResizeHandle::TopRight | ResizeHandle::BottomLeft => {
                mouse::Interaction::ResizingDiagonallyUp
            }
            ResizeHandle::Left | ResizeHandle::Right => mouse::Interaction::ResizingHorizontally,
            ResizeHandle::Top | ResizeHandle::Bottom => mouse::Interaction::ResizingVertically,
        };

        // 1. Active drag states -> closed grabbing hand or directional resize cursor!
        match &interaction.drag {
            Some(
                DragMode::Pan { .. }
                | DragMode::Move { .. }
                | DragMode::MultiMove { .. }
                | DragMode::BezierDrag { .. }
                | DragMode::SegmentBend { .. }
                | DragMode::CropMove { .. },
            ) => return mouse::Interaction::Grabbing,
            Some(
                DragMode::Resize { handle, .. }
                | DragMode::MultiResize { handle, .. }
                | DragMode::CropResize { handle, .. },
            ) => return resize_cursor(*handle),
            Some(DragMode::PenHandleDrag { .. }) => return mouse::Interaction::Grabbing,
            _ => {}
        }

        if interaction.space_held || self.state.tool == DesignTool::Hand {
            return mouse::Interaction::Grab;
        }

        let ab = self.artboard_rect(bounds.size());
        let scale = self.scale(bounds.size());
        let doc_pt = self.screen_to_doc(pos, bounds.size());

        match self.state.tool {
            DesignTool::Select => {
                let sel_ids = self.state.effective_selected_ids();
                if sel_ids.len() > 1
                    && let Some(union) = self.state.doc.union_bounds(&sel_ids)
                    && let Some(h) = self.hit_rect_handle(pos, union, ab, scale)
                {
                    return resize_cursor(h);
                }
                if sel_ids.len() == 1
                    && let Some(sel) = self.state.doc.find_node(&sel_ids[0])
                    && !sel.locked
                    && let Some(h) = self.hit_rect_handle(pos, sel.bounds(), ab, scale)
                {
                    return resize_cursor(h);
                }
                if self.state.doc.hit_test_top(doc_pt[0], doc_pt[1]).is_some() {
                    mouse::Interaction::Grab
                } else {
                    mouse::Interaction::Pointer
                }
            }
            DesignTool::DirectSelect => {
                if let Some(sel) = self.state.selected_node()
                    && !sel.locked
                    && (self.hit_bezier_handle(pos, sel, ab, scale).is_some()
                        || self.hit_path_segment(pos, sel, ab, scale).is_some())
                {
                    return mouse::Interaction::Grab;
                }
                if self.state.doc.hit_test_top(doc_pt[0], doc_pt[1]).is_some() {
                    mouse::Interaction::Grab
                } else {
                    mouse::Interaction::Pointer
                }
            }
            DesignTool::Pen if interaction.pen_hover.is_some() => mouse::Interaction::Pointer,
            DesignTool::Crop => {
                if let Some(cr) = self.state.crop_rect_draft {
                    if let Some(h) = self.hit_rect_handle(pos, cr, ab, scale) {
                        return resize_cursor(h);
                    }
                    if doc_pt[0] >= cr[0]
                        && doc_pt[0] <= cr[0] + cr[2]
                        && doc_pt[1] >= cr[1]
                        && doc_pt[1] <= cr[1] + cr[3]
                    {
                        return mouse::Interaction::Grab;
                    }
                }
                mouse::Interaction::Crosshair
            }
            _ => mouse::Interaction::Crosshair,
        }
    }
}

