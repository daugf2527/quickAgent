//! Viewport math, mirror-view projection, hit-testing, and smart-snap helpers for `DesignCanvas`.

use super::canvas::DesignCanvas;
use super::canvas_draw::ResizeHandle;
use crate::state::BezierHandleKind;
use iced::{Point, Rectangle, Size};
use rust_design::{DesignNode, NodeKind};

impl<'a> DesignCanvas<'a> {
    pub(super) fn artboard_rect(&self, bounds: Size) -> Rectangle {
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
            let eff_fx = if self.state.mirror_view { aw - fx } else { fx };
            (
                (aw * 0.5 - eff_fx) * scale + self.state.pan[0],
                (ah * 0.5 - fy) * scale + self.state.pan[1],
            )
        } else {
            (self.state.pan[0], self.state.pan[1])
        };
        let x = (bounds.width - w) * 0.5 + pan_x;
        let y = (bounds.height - h) * 0.5 + pan_y;
        Rectangle {
            x,
            y,
            width: w,
            height: h,
        }
    }

    pub(super) fn scale(&self, bounds: Size) -> f32 {
        let r = self.artboard_rect(bounds);
        (r.width / self.state.doc.artboard.width.max(1.0)).max(0.05)
    }

    pub(super) fn mirror_w(&self) -> Option<f32> {
        self.state
            .mirror_view
            .then_some(self.state.doc.artboard.width.max(1.0))
    }

    pub(super) fn screen_to_doc(&self, p: Point, bounds: Size) -> [f32; 2] {
        let r = self.artboard_rect(bounds);
        let s = self.scale(bounds);
        let raw_x = (p.x - r.x) / s;
        let doc_x = if self.state.mirror_view {
            self.state.doc.artboard.width - raw_x
        } else {
            raw_x
        };
        [doc_x, (p.y - r.y) / s]
    }

    pub(super) fn doc_to_screen(&self, d: [f32; 2], r: Rectangle, s: f32) -> Point {
        let dx = if self.state.mirror_view {
            self.state.doc.artboard.width - d[0]
        } else {
            d[0]
        };
        Point::new(r.x + dx * s, r.y + d[1] * s)
    }

    pub(super) fn doc_rect_to_screen(&self, rect: [f32; 4], r: Rectangle, s: f32) -> Rectangle {
        let [x, y, w, h] = rect;
        let sx = if self.state.mirror_view {
            r.x + (self.state.doc.artboard.width - (x + w)) * s
        } else {
            r.x + x * s
        };
        Rectangle {
            x: sx,
            y: r.y + y * s,
            width: w * s,
            height: h * s,
        }
    }

    pub(super) fn hit_rect_handle(
        &self,
        p: Point,
        rect: [f32; 4],
        r: Rectangle,
        s: f32,
    ) -> Option<ResizeHandle> {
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

    pub(super) fn hit_bezier_handle(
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
        if let Some((_, idx, kind)) = best_handle {
            return Some((idx, kind));
        }
        best_anchor.map(|(_, idx)| (idx, BezierHandleKind::Anchor))
    }

    pub(super) fn hit_path_segment(
        &self,
        p: Point,
        node: &DesignNode,
        r: Rectangle,
        s: f32,
    ) -> Option<(usize, f32, Point)> {
        let NodeKind::Path { points, closed, .. } = &node.kind else {
            return None;
        };
        let raw_x = (p.x - r.x) / s;
        let doc_x = if self.state.mirror_view {
            self.state.doc.artboard.width - raw_x
        } else {
            raw_x
        };
        let doc_q = [doc_x, (p.y - r.y) / s];
        let (seg, t, cp, dist_doc) = rust_design::closest_point_on_path(points, *closed, doc_q)?;
        if dist_doc * s <= 9.0 && (0.05..=0.95).contains(&t) {
            Some((seg, t, self.doc_to_screen(cp, r, s)))
        } else {
            None
        }
    }

    pub(super) fn compute_snap_bounds(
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

/// Apply lazy-rope + exponential cursor smoothing for jitter-free mouse painting.
pub(super) fn stabilize_brush_point(
    prev: [f32; 2],
    target: [f32; 2],
    stabilizer: f32,
) -> [f32; 2] {
    let s = stabilizer.clamp(0.0, 1.0);
    if s <= 0.01 {
        return target;
    }
    let dx = target[0] - prev[0];
    let dy = target[1] - prev[1];
    let dist = dx.hypot(dy);
    // Lazy-rope deadzone scales smoothly with stabilizer (up to 8px doc space)
    let rope = s * 8.0;
    if dist <= rope * 0.35 {
        return prev;
    }
    let pull = (1.0 - s * 0.82).clamp(0.14, 1.0);
    let step = if dist > rope {
        ((dist - rope) + rope * pull).min(dist)
    } else {
        dist * pull
    };
    let ratio = (step / dist.max(1e-5)).clamp(0.0, 1.0);
    [prev[0] + dx * ratio, prev[1] + dy * ratio]
}

pub(super) fn resize_cursor_for(h: ResizeHandle) -> iced::mouse::Interaction {
    use iced::mouse::Interaction;
    match h {
        ResizeHandle::TopLeft | ResizeHandle::BottomRight => Interaction::ResizingDiagonallyDown,
        ResizeHandle::TopRight | ResizeHandle::BottomLeft => Interaction::ResizingDiagonallyUp,
        ResizeHandle::Left | ResizeHandle::Right => Interaction::ResizingHorizontally,
        ResizeHandle::Top | ResizeHandle::Bottom => Interaction::ResizingVertically,
    }
}

impl<'a> DesignCanvas<'a> {
    pub(super) fn hover_cursor(
        &self,
        pos: Point,
        bounds: Rectangle,
        space_held: bool,
        pen_hover_active: bool,
    ) -> iced::mouse::Interaction {
        use crate::state::DesignTool;
        use iced::mouse::Interaction;
        if space_held || self.state.tool == DesignTool::Hand {
            return Interaction::Grab;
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
                    return resize_cursor_for(h);
                }
                if sel_ids.len() == 1
                    && let Some(sel) = self.state.doc.find_node(&sel_ids[0])
                    && !sel.locked
                    && let Some(h) = self.hit_rect_handle(pos, sel.bounds(), ab, scale)
                {
                    return resize_cursor_for(h);
                }
                if self.state.doc.hit_test_top(doc_pt[0], doc_pt[1]).is_some() {
                    Interaction::Grab
                } else {
                    Interaction::Pointer
                }
            }
            DesignTool::DirectSelect => {
                if let Some(sel) = self.state.selected_node()
                    && !sel.locked
                    && (self.hit_bezier_handle(pos, sel, ab, scale).is_some()
                        || self.hit_path_segment(pos, sel, ab, scale).is_some())
                {
                    return Interaction::Grab;
                }
                if self.state.doc.hit_test_top(doc_pt[0], doc_pt[1]).is_some() {
                    Interaction::Grab
                } else {
                    Interaction::Pointer
                }
            }
            DesignTool::Pen if pen_hover_active => Interaction::Pointer,
            DesignTool::Crop => {
                if let Some(cr) = self.state.crop_rect_draft {
                    if let Some(h) = self.hit_rect_handle(pos, cr, ab, scale) {
                        return resize_cursor_for(h);
                    }
                    if doc_pt[0] >= cr[0]
                        && doc_pt[0] <= cr[0] + cr[2]
                        && doc_pt[1] >= cr[1]
                        && doc_pt[1] <= cr[1] + cr[3]
                    {
                        return Interaction::Grab;
                    }
                }
                Interaction::Crosshair
            }
            _ => Interaction::Crosshair,
        }
    }
}
