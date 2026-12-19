//! Mouse-first sketching, sculpting & reference-assist handlers for Design Studio:
//! - Freehand Lasso one-click tonal/hatching region fill
//! - Alt-click composited canvas eyedropper
//! - Non-destructive horizontal mirror viewport toggle
//! - Floating reference photo panel (with grayscale + portrait proportion grid)
//! - Rect/Ellipse -> editable Bezier path conversion
//! - 2D vector shape subtraction ("carve top shape out of bottom shape")
//! - Bezier anchor double-click toggle (`Sharp Corner <-> Smooth Curve`)

use crate::QuickAgentApp;
use crate::app::update_design_region::{build_shading, build_style};
use crate::kernel::{pick_local_files_dialog, strip_verbatim_prefix, workspace_basename};
use crate::state::{
    DesignTool, Message, RegionFillShadingKind, RegionFillStyleKind, rgb_to_hsv,
};
use iced::Task;
use iced::widget::image;
use rust_design::{
    BezierPoint, DesignNode, NodeKind, Paint, RegionPaintParams, RegionShading, RegionShape,
    RegionStyle, Rgba8, RgbaImageBuf, StrokeStyle, eval_cubic, paint_region,
    render_document_pixmap,
};

fn polygon_bounds(pts: &[[f32; 2]]) -> [f32; 4] {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for &[x, y] in pts {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    if !min_x.is_finite() {
        return [0.0, 0.0, 4.0, 4.0];
    }
    [min_x, min_y, (max_x - min_x).max(4.0), (max_y - min_y).max(4.0)]
}

fn simplify_closed_polyline(raw: &[[f32; 2]], min_step: f32) -> Vec<[f32; 2]> {
    let mut out: Vec<[f32; 2]> = Vec::new();
    for &p in raw {
        if out
            .last()
            .is_none_or(|prev| (prev[0] - p[0]).hypot(prev[1] - p[1]) >= min_step)
        {
            out.push(p);
        }
    }
    while out.len() > 3 {
        let first = out[0];
        let last = *out.last().unwrap();
        if (first[0] - last[0]).hypot(first[1] - last[1]) < min_step {
            out.pop();
        } else {
            break;
        }
    }
    out
}

fn signed_area(poly: &[[f32; 2]]) -> f32 {
    if poly.len() < 3 {
        return 0.0;
    }
    let mut a = 0.0f32;
    for i in 0..poly.len() {
        let p = poly[i];
        let q = poly[(i + 1) % poly.len()];
        a += p[0] * q[1] - q[0] * p[1];
    }
    a * 0.5
}

fn ensure_ccw(mut poly: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    if signed_area(&poly) < 0.0 {
        poly.reverse();
    }
    poly
}

fn point_in_poly(pt: [f32; 2], poly: &[[f32; 2]]) -> bool {
    let mut inside = false;
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut j = n - 1;
    for i in 0..n {
        let [xi, yi] = poly[i];
        let [xj, yj] = poly[j];
        let intersects = ((yi > pt[1]) != (yj > pt[1]))
            && (pt[0] < (xj - xi) * (pt[1] - yi) / ((yj - yi) + 1e-12) + xi);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn sample_node_polygon(node: &DesignNode) -> Option<(Vec<[f32; 2]>, Paint, Option<StrokeStyle>)> {
    match &node.kind {
        NodeKind::Rect {
            x,
            y,
            width,
            height,
            radius,
            fill,
            stroke,
        } => {
            let r = radius.min(width * 0.5).min(height * 0.5).max(0.0);
            let pts = if r <= 0.5 {
                vec![
                    [*x, *y],
                    [*x + *width, *y],
                    [*x + *width, *y + *height],
                    [*x, *y + *height],
                ]
            } else {
                let mut v = Vec::with_capacity(24);
                let corners = [
                    (*x + *width - r, *y + r, -std::f32::consts::FRAC_PI_2, 0.0),
                    (*x + *width - r, *y + *height - r, 0.0, std::f32::consts::FRAC_PI_2),
                    (*x + r, *y + *height - r, std::f32::consts::FRAC_PI_2, std::f32::consts::PI),
                    (*x + r, *y + r, std::f32::consts::PI, 1.5 * std::f32::consts::PI),
                ];
                for (cx, cy, a0, a1) in corners {
                    for s in 0..=4 {
                        let a = a0 + (a1 - a0) * (s as f32 / 4.0);
                        v.push([cx + a.cos() * r, cy + a.sin() * r]);
                    }
                }
                v
            };
            Some((ensure_ccw(pts), fill.clone(), stroke.clone()))
        }
        NodeKind::Ellipse {
            x,
            y,
            width,
            height,
            fill,
            stroke,
        } => {
            let cx = *x + *width * 0.5;
            let cy = *y + *height * 0.5;
            let rx = (*width * 0.5).max(1.0);
            let ry = (*height * 0.5).max(1.0);
            let steps = 48usize;
            let pts = (0..steps)
                .map(|i| {
                    let a = i as f32 * std::f32::consts::TAU / steps as f32;
                    [cx + a.cos() * rx, cy + a.sin() * ry]
                })
                .collect();
            Some((ensure_ccw(pts), fill.clone(), stroke.clone()))
        }
        NodeKind::Path {
            points,
            closed,
            fill,
            stroke,
        } if *closed && points.len() >= 3 => {
            let mut pts = Vec::new();
            let n = points.len();
            for i in 0..n {
                let a = points[i];
                let b = points[(i + 1) % n];
                if a.handle_out.is_some() || b.handle_in.is_some() {
                    let c1 = a.handle_out.unwrap_or(a.anchor);
                    let c2 = b.handle_in.unwrap_or(b.anchor);
                    let steps = 12usize;
                    for s in 0..steps {
                        let t = s as f32 / steps as f32;
                        pts.push(eval_cubic(a.anchor, c1, c2, b.anchor, t));
                    }
                } else {
                    pts.push(a.anchor);
                }
            }
            Some((ensure_ccw(pts), fill.clone(), stroke.clone()))
        }
        _ => None,
    }
}

fn seg_intersect(
    a0: [f32; 2],
    a1: [f32; 2],
    b0: [f32; 2],
    b1: [f32; 2],
) -> Option<(f32, f32, [f32; 2])> {
    let ax = a1[0] - a0[0];
    let ay = a1[1] - a0[1];
    let bx = b1[0] - b0[0];
    let by = b1[1] - b0[1];
    let denom = ax * by - ay * bx;
    if denom.abs() < 1e-8 {
        return None;
    }
    let dx = b0[0] - a0[0];
    let dy = b0[1] - a0[1];
    let ta = (dx * by - dy * bx) / denom;
    let tb = (dx * ay - dy * ax) / denom;
    if ta > 1e-5 && ta < 1.0 - 1e-5 && tb > 1e-5 && tb < 1.0 - 1e-5 {
        Some((ta, tb, [a0[0] + ax * ta, a0[1] + ay * ta]))
    } else {
        None
    }
}

/// Exact 2D simple-polygon boolean subtraction (`subject - cutter`), returning one or more
/// outer polygons (handles corner trims, edge bites, and full splits).
pub(crate) fn subtract_polygons(subject: &[[f32; 2]], cutter: &[[f32; 2]]) -> Vec<Vec<[f32; 2]>> {
    if subject.len() < 3 || cutter.len() < 3 {
        return Vec::new();
    }
    let a = ensure_ccw(subject.to_vec());
    // Tiny deterministic perturbation on cutter prevents exact vertex-on-edge degeneracies.
    let b: Vec<[f32; 2]> = ensure_ccw(cutter.to_vec())
        .into_iter()
        .enumerate()
        .map(|(i, [x, y])| {
            let jx = ((i as f32 * 1.7).sin()) * 1e-3 + 2.3e-3;
            let jy = ((i as f32 * 2.3).cos()) * 1e-3 - 1.9e-3;
            [x + jx, y + jy]
        })
        .collect();

    #[derive(Clone)]
    struct RingNode {
        pt: [f32; 2],
        is_ix: bool,
        partner: usize,
        visited: bool,
        exiting_b: bool, // on ring A: true when crossing from inside B to outside B
    }

    let na = a.len();
    let nb = b.len();
    let mut ix_a: Vec<Vec<(f32, usize, [f32; 2])>> = vec![Vec::new(); na];
    let mut ix_b: Vec<Vec<(f32, usize, [f32; 2])>> = vec![Vec::new(); nb];
    let mut ix_count = 0usize;

    for i in 0..na {
        let a0 = a[i];
        let a1 = a[(i + 1) % na];
        for j in 0..nb {
            let b0 = b[j];
            let b1 = b[(j + 1) % nb];
            if let Some((ta, tb, pt)) = seg_intersect(a0, a1, b0, b1) {
                let id = ix_count;
                ix_count += 1;
                ix_a[i].push((ta, id, pt));
                ix_b[j].push((tb, id, pt));
            }
        }
    }

    if ix_count == 0 {
        // Disjoint or fully contained
        if point_in_poly(a[0], &b) {
            return Vec::new();
        }
        return vec![a];
    }

    let mut ring_a: Vec<RingNode> = Vec::new();
    let mut a_ix_pos = vec![0usize; ix_count];
    for i in 0..na {
        ring_a.push(RingNode {
            pt: a[i],
            is_ix: false,
            partner: 0,
            visited: false,
            exiting_b: false,
        });
        ix_a[i].sort_by(|x, y| x.0.total_cmp(&y.0));
        for &(_, id, pt) in &ix_a[i] {
            a_ix_pos[id] = ring_a.len();
            ring_a.push(RingNode {
                pt,
                is_ix: true,
                partner: 0,
                visited: false,
                exiting_b: false,
            });
        }
    }

    let mut ring_b: Vec<RingNode> = Vec::new();
    let mut b_ix_pos = vec![0usize; ix_count];
    for j in 0..nb {
        ring_b.push(RingNode {
            pt: b[j],
            is_ix: false,
            partner: 0,
            visited: false,
            exiting_b: false,
        });
        ix_b[j].sort_by(|x, y| x.0.total_cmp(&y.0));
        for &(_, id, pt) in &ix_b[j] {
            b_ix_pos[id] = ring_b.len();
            ring_b.push(RingNode {
                pt,
                is_ix: true,
                partner: 0,
                visited: false,
                exiting_b: false,
            });
        }
    }

    for id in 0..ix_count {
        let pa = a_ix_pos[id];
        let pb = b_ix_pos[id];
        ring_a[pa].partner = pb;
        ring_b[pb].partner = pa;
    }

    // Mark entry/exit along ring A: we want portions of A OUTSIDE B, so we start tracing
    // forward along A at intersections where A EXITS B (was inside B, now outside B).
    let mut inside_b = point_in_poly(ring_a[0].pt, &b);
    for node in &mut ring_a {
        if node.is_ix {
            node.exiting_b = inside_b;
            inside_b = !inside_b;
        }
    }

    let mut results: Vec<Vec<[f32; 2]>> = Vec::new();
    let len_a = ring_a.len();
    let len_b = ring_b.len();
    let max_steps = (len_a + len_b) * 2 + 8;

    for start in 0..len_a {
        if !ring_a[start].is_ix || !ring_a[start].exiting_b || ring_a[start].visited {
            continue;
        }
        let mut poly: Vec<[f32; 2]> = Vec::new();
        let mut on_a = true;
        let mut idx = start;
        let mut steps = 0usize;
        loop {
            if steps > max_steps {
                break;
            }
            steps += 1;
            if on_a {
                if ring_a[idx].is_ix {
                    ring_a[idx].visited = true;
                }
                poly.push(ring_a[idx].pt);
                idx = (idx + 1) % len_a;
                if idx == start {
                    break;
                }
                if ring_a[idx].is_ix {
                    ring_a[idx].visited = true;
                    poly.push(ring_a[idx].pt);
                    // Switch to B and walk BACKWARDS (clockwise) along the interior cut boundary!
                    idx = ring_a[idx].partner;
                    on_a = false;
                }
            } else {
                // Walk backwards on CCW ring B so the carved cut follows CCW orientation of A - B
                idx = (idx + len_b - 1) % len_b;
                if ring_b[idx].is_ix {
                    let next_a = ring_b[idx].partner;
                    if next_a == start {
                        break;
                    }
                    idx = next_a;
                    on_a = true;
                } else {
                    poly.push(ring_b[idx].pt);
                }
            }
        }
        let cleaned = simplify_closed_polyline(&poly, 0.5);
        if cleaned.len() >= 3 && signed_area(&cleaned).abs() > 4.0 {
            results.push(cleaned);
        }
    }

    results
}

fn convert_node_to_bezier_path(node: &DesignNode) -> Option<DesignNode> {
    let (points, fill, stroke) = match &node.kind {
        NodeKind::Rect {
            x,
            y,
            width,
            height,
            radius,
            fill,
            stroke,
        } => {
            let r = radius.min(width * 0.5).min(height * 0.5).max(0.0);
            let pts = if r <= 0.5 {
                vec![
                    BezierPoint::corner(*x, *y),
                    BezierPoint::corner(*x + *width, *y),
                    BezierPoint::corner(*x + *width, *y + *height),
                    BezierPoint::corner(*x, *y + *height),
                ]
            } else {
                let k = r * 0.552_284_8;
                let (x0, y0, x1, y1) = (*x, *y, *x + *width, *y + *height);
                vec![
                    BezierPoint {
                        anchor: [x0 + r, y0],
                        handle_in: Some([x0 + r - k, y0]),
                        handle_out: None,
                    },
                    BezierPoint {
                        anchor: [x1 - r, y0],
                        handle_in: None,
                        handle_out: Some([x1 - r + k, y0]),
                    },
                    BezierPoint {
                        anchor: [x1, y0 + r],
                        handle_in: Some([x1, y0 + r - k]),
                        handle_out: None,
                    },
                    BezierPoint {
                        anchor: [x1, y1 - r],
                        handle_in: None,
                        handle_out: Some([x1, y1 - r + k]),
                    },
                    BezierPoint {
                        anchor: [x1 - r, y1],
                        handle_in: Some([x1 - r + k, y1]),
                        handle_out: None,
                    },
                    BezierPoint {
                        anchor: [x0 + r, y1],
                        handle_in: None,
                        handle_out: Some([x0 + r - k, y1]),
                    },
                    BezierPoint {
                        anchor: [x0, y1 - r],
                        handle_in: Some([x0, y1 - r + k]),
                        handle_out: None,
                    },
                    BezierPoint {
                        anchor: [x0, y0 + r],
                        handle_in: None,
                        handle_out: Some([x0, y0 + r - k]),
                    },
                ]
            };
            (pts, fill.clone(), stroke.clone())
        }
        NodeKind::Ellipse {
            x,
            y,
            width,
            height,
            fill,
            stroke,
        } => {
            let cx = *x + *width * 0.5;
            let cy = *y + *height * 0.5;
            let rx = (*width * 0.5).max(1.0);
            let ry = (*height * 0.5).max(1.0);
            let kx = rx * 0.552_284_8;
            let ky = ry * 0.552_284_8;
            let pts = vec![
                BezierPoint {
                    anchor: [cx, *y],
                    handle_in: Some([cx - kx, *y]),
                    handle_out: Some([cx + kx, *y]),
                },
                BezierPoint {
                    anchor: [*x + *width, cy],
                    handle_in: Some([*x + *width, cy - ky]),
                    handle_out: Some([*x + *width, cy + ky]),
                },
                BezierPoint {
                    anchor: [cx, *y + *height],
                    handle_in: Some([cx + kx, *y + *height]),
                    handle_out: Some([cx - kx, *y + *height]),
                },
                BezierPoint {
                    anchor: [*x, cy],
                    handle_in: Some([*x, cy + ky]),
                    handle_out: Some([*x, cy - ky]),
                },
            ];
            (pts, fill.clone(), stroke.clone())
        }
        _ => return None,
    };

    let mut out = DesignNode::new(
        format!("{} (路径)", node.name),
        NodeKind::Path {
            points,
            closed: true,
            fill,
            stroke,
        },
    );
    out.visible = node.visible;
    out.opacity = node.opacity;
    out.blend_mode = node.blend_mode;
    out.clip_to_below = node.clip_to_below;
    out.clip_rect = node.clip_rect;
    Some(out)
}

impl QuickAgentApp {
    pub(super) fn handle_commit_lasso_fill(&mut self, raw_points: Vec<[f32; 2]>) -> Task<Message> {
        let poly = simplify_closed_polyline(&raw_points, 3.0);
        if poly.len() < 3 {
            return Task::none();
        }
        let bounds = polygon_bounds(&poly);
        if bounds[2] < 4.0 && bounds[3] < 4.0 {
            return Task::none();
        }
        let ab_w = self.state.design_studio.doc.artboard.width.max(64.0);
        let ab_h = self.state.design_studio.doc.artboard.height.max(64.0);
        let cfg = self.state.design_studio.region_fill;

        if self.state.design_studio.lasso_selection_mode {
            let mut sel = rust_design::SelectionMask::from_polygon(
                ab_w.round() as u32,
                ab_h.round() as u32,
                &poly,
            );
            if cfg.feather_px > 0.5 {
                sel.feather(cfg.feather_px);
            }
            let count = sel.selected_pixel_count();
            self.state.design_studio.active_selection = if count > 0 { Some(sel) } else { None };
            self.state.design_studio.rebuild_selection_overlay();
            self.state.design_studio.canvas_revision =
                self.state.design_studio.canvas_revision.wrapping_add(1);
            self.state.design_studio.notice = Some(format!(
                "套索选区已锁定（{count} px）：切画笔(B)可在选区内自由上色不越界 · Esc 取消"
            ));
            return Task::none();
        }

        self.state.design_studio.push_undo();
        let target_id = self.state.design_studio.ensure_active_raster_layer();
        let shape = RegionShape::Polygon {
            points: poly,
            holes: Vec::new(),
            smooth: 0.25,
        };
        let seed = (self.state.design_studio.canvas_revision as u32)
            .wrapping_mul(31)
            .wrapping_add(17);
        let params = RegionPaintParams {
            shape,
            shading: build_shading(&cfg, bounds),
            style: build_style(&cfg),
            feather_px: cfg.feather_px,
            fade: None,
            alpha_lock: cfg.alpha_lock,
            seed,
        };
        if let Some(node) = self.state.design_studio.doc.find_node_mut(&target_id)
            && let NodeKind::Raster { bitmap } = &mut node.kind
        {
            if cfg.shading == RegionFillShadingKind::SphereForm
                && cfg.style != RegionFillStyleKind::SoftErase
                && !cfg.alpha_lock
            {
                let mut base = params.clone();
                base.shading = RegionShading::Flat {
                    color: Rgba8::rgb(0xF8, 0xF5, 0xEE),
                    opacity: 0.92,
                };
                base.style = RegionStyle::CharcoalTone { grain: 0.16 };
                paint_region(bitmap, ab_w, ab_h, &base, None);
            }
            paint_region(bitmap, ab_w, ab_h, &params, None);
        }
        self.state
            .design_studio
            .rebuild_single_raster_texture(&target_id);
        self.state.design_studio.mark_changed(false);
        self.state.design_studio.notice = Some(format!(
            "自由套索已铺调（{} · {}）",
            cfg.style.label(),
            cfg.shading.label()
        ));
        Task::none()
    }

    pub(super) fn handle_pick_color_at(&mut self, doc_pt: [f32; 2]) -> Task<Message> {
        let aw = self.state.design_studio.doc.artboard.width.max(1.0);
        let ah = self.state.design_studio.doc.artboard.height.max(1.0);
        let x = doc_pt[0].floor().clamp(0.0, aw - 1.0) as u32;
        let y = doc_pt[1].floor().clamp(0.0, ah - 1.0) as u32;
        let sampled = if let Ok(pixmap) = render_document_pixmap(&self.state.design_studio.doc, 1.0)
        {
            let px = x.min(pixmap.width().saturating_sub(1));
            let py = y.min(pixmap.height().saturating_sub(1));
            if let Some(p) = pixmap.pixel(px, py) {
                let c = p.demultiply();
                Rgba8::rgb(c.red(), c.green(), c.blue())
            } else {
                self.state.design_studio.doc.artboard.background
            }
        } else {
            self.state.design_studio.doc.artboard.background
        };

        let ds = &mut self.state.design_studio;
        ds.brush_color = sampled;
        ds.active_fill = sampled;
        ds.region_fill.color = sampled;
        ds.hsv = rgb_to_hsv(sampled);
        ds.fill_hex_input = sampled.to_hex();
        ds.notice = Some(format!("已吸取画布色 {}", sampled.to_hex()));
        Task::none()
    }

    pub(super) fn handle_toggle_mirror_view(&mut self) -> Task<Message> {
        let ds = &mut self.state.design_studio;
        ds.mirror_view = !ds.mirror_view;
        ds.rebuild_raster_textures();
        ds.canvas_revision = ds.canvas_revision.wrapping_add(1);
        ds.notice = Some(if ds.mirror_view {
            "已开启水平镜像预览 (M) · 仅翻转视口，不改动任何图层".to_owned()
        } else {
            "已恢复正常视角".to_owned()
        });
        Task::none()
    }

    pub(super) fn handle_pick_reference_image(&mut self) -> Task<Message> {
        Task::perform(
            async move {
                let paths = tokio::task::spawn_blocking(pick_local_files_dialog)
                    .await
                    .unwrap_or_default();
                let Some(first) = paths.into_iter().next() else {
                    return Err(String::new());
                };
                tokio::task::spawn_blocking(move || {
                    let clean = strip_verbatim_prefix(&first);
                    let bytes =
                        std::fs::read(&clean).map_err(|e| format!("读取参考图失败：{e}"))?;
                    let raw = RgbaImageBuf::from_encoded_bytes(&bytes)
                        .map_err(|e| format!("解码参考图失败：{e:#}"))?;
                    let resized = raw.resize_max_edge(720);
                    let mut gray = resized.data.clone();
                    for chunk in gray.chunks_exact_mut(4) {
                        let lum = (0.299 * chunk[0] as f32
                            + 0.587 * chunk[1] as f32
                            + 0.114 * chunk[2] as f32)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        chunk[0] = lum;
                        chunk[1] = lum;
                        chunk[2] = lum;
                    }
                    Ok((
                        workspace_basename(&clean),
                        resized.width,
                        resized.height,
                        resized.data,
                        gray,
                    ))
                })
                .await
                .unwrap_or_else(|e| Err(format!("加载参考图异常：{e}")))
            },
            |res| Message::Design(crate::state::DesignMessage::ReferenceImageLoaded(res)),
        )
    }

    pub(super) fn handle_reference_image_loaded(
        &mut self,
        res: Result<(String, u32, u32, Vec<u8>, Vec<u8>), String>,
    ) -> Task<Message> {
        match res {
            Ok((label, w, h, color_rgba, gray_rgba)) => {
                let r = &mut self.state.design_studio.ref_image;
                r.label = label.clone();
                r.width = w;
                r.height = h;
                r.color_handle = Some(image::Handle::from_rgba(w, h, color_rgba));
                r.gray_handle = Some(image::Handle::from_rgba(w, h, gray_rgba));
                r.open = true;
                self.state.design_studio.notice =
                    Some(format!("已载入悬浮参考图「{label}」（可一键切灰度/比例网格）"));
            }
            Err(err) if !err.is_empty() => {
                self.state.design_studio.error = Some(err);
            }
            Err(_) => {}
        }
        Task::none()
    }

    pub(super) fn handle_convert_selected_to_path(&mut self) -> Task<Message> {
        let Some(sel) = self.state.design_studio.selected_node().cloned() else {
            return Task::none();
        };
        let Some(converted) = convert_node_to_bezier_path(&sel) else {
            self.state.design_studio.notice =
                Some("请先选中矩形或椭圆，再点击「转为路径」".to_owned());
            return Task::none();
        };
        let new_id = converted.id.clone();
        self.state.design_studio.push_undo();
        if let Some(pos) = self
            .state
            .design_studio
            .doc
            .layers
            .iter()
            .position(|n| n.id == sel.id)
        {
            self.state.design_studio.doc.layers[pos] = converted;
        }
        self.state.design_studio.set_single_selection(Some(new_id));
        self.state.design_studio.tool = DesignTool::DirectSelect;
        self.state.design_studio.mark_changed(false);
        self.state.design_studio.notice = Some(
            "已转为可编辑路径并切到锚点工具 (A)：可拖线段拽弯、双击尖角变圆滑、按 P 增删点"
                .to_owned(),
        );
        Task::none()
    }

    pub(super) fn handle_subtract_top_shape(&mut self) -> Task<Message> {
        let sel_ids = self.state.design_studio.effective_selected_ids();
        if sel_ids.len() < 2 {
            self.state.design_studio.notice = Some(
                "请按住 Shift 多选 2 个矢量形状（底层被裁 + 顶层当刻刀），再点「削切减法」"
                    .to_owned(),
            );
            return Task::none();
        }
        // Order selected indices by z-order: lower layer is subject, top layer is cutter!
        let mut ordered: Vec<(usize, DesignNode)> = self
            .state
            .design_studio
            .doc
            .layers
            .iter()
            .enumerate()
            .filter(|(_, n)| sel_ids.contains(&n.id))
            .map(|(idx, n)| (idx, n.clone()))
            .collect();
        if ordered.len() < 2 {
            return Task::none();
        }
        let (cutter_idx, cutter_node) = ordered.pop().unwrap();
        let (subj_idx, subj_node) = ordered.pop().unwrap();

        let Some((subj_poly, fill, stroke)) = sample_node_polygon(&subj_node) else {
            self.state.design_studio.notice =
                Some("底层图层需为矩形、椭圆或闭合路径才能削切".to_owned());
            return Task::none();
        };
        let Some((cutter_poly, _, _)) = sample_node_polygon(&cutter_node) else {
            self.state.design_studio.notice =
                Some("顶层刻刀需为矩形、椭圆或闭合路径".to_owned());
            return Task::none();
        };

        let pieces = subtract_polygons(&subj_poly, &cutter_poly);
        if pieces.is_empty() {
            self.state.design_studio.notice =
                Some("顶层已完全覆盖底层，未产生剩余形状（已取消削切）".to_owned());
            return Task::none();
        }

        self.state.design_studio.push_undo();
        // Remove cutter and subject (higher index first to preserve indices)
        let (hi, lo) = if cutter_idx > subj_idx {
            (cutter_idx, subj_idx)
        } else {
            (subj_idx, cutter_idx)
        };
        self.state.design_studio.doc.layers.remove(hi);
        self.state.design_studio.doc.layers.remove(lo);

        let mut created_ids = Vec::new();
        for (pi, piece) in pieces.into_iter().enumerate() {
            let pts: Vec<BezierPoint> = piece
                .into_iter()
                .map(|[x, y]| BezierPoint::corner(x, y))
                .collect();
            let name = if pi == 0 {
                format!("{} (削切)", subj_node.name)
            } else {
                format!("{} (削切 {})", subj_node.name, pi + 1)
            };
            let mut node = DesignNode::new(
                name,
                NodeKind::Path {
                    points: pts,
                    closed: true,
                    fill: fill.clone(),
                    stroke: stroke.clone(),
                },
            );
            node.opacity = subj_node.opacity;
            node.blend_mode = subj_node.blend_mode;
            created_ids.push(node.id.clone());
            self.state.design_studio.doc.layers.insert(lo + pi, node);
        }
        self.state.design_studio.set_multi_selection(created_ids);
        self.state.design_studio.tool = DesignTool::DirectSelect;
        self.state.design_studio.mark_changed(false);
        self.state.design_studio.notice =
            Some("已完成形状削切！可直接用锚点工具 (A) 双击折角转圆滑曲线".to_owned());
        Task::none()
    }

    pub(super) fn handle_toggle_bezier_anchor_smooth(
        &mut self,
        id: String,
        index: usize,
    ) -> Task<Message> {
        let Some(node) = self.state.design_studio.doc.find_node(&id) else {
            return Task::none();
        };
        if node.locked {
            return Task::none();
        }
        let NodeKind::Path { points, closed, .. } = &node.kind else {
            return Task::none();
        };
        if index >= points.len() || points.len() < 2 {
            return Task::none();
        }
        let is_curved = points[index].handle_in.is_some() || points[index].handle_out.is_some();
        let n = points.len();
        let prev = if index > 0 {
            Some(points[index - 1].anchor)
        } else if *closed {
            Some(points[n - 1].anchor)
        } else {
            None
        };
        let next = if index + 1 < n {
            Some(points[index + 1].anchor)
        } else if *closed {
            Some(points[0].anchor)
        } else {
            None
        };
        let cur = points[index].anchor;

        self.state.design_studio.push_undo();
        if let Some(node) = self.state.design_studio.doc.find_node_mut(&id)
            && let NodeKind::Path { points, .. } = &mut node.kind
            && let Some(pt) = points.get_mut(index)
        {
            if is_curved {
                pt.handle_in = None;
                pt.handle_out = None;
                self.state.design_studio.notice = Some("已转为硬折角".to_owned());
            } else {
                // Catmull-Rom smooth tangent proportional to neighbor spans
                let (tx, ty) = match (prev, next) {
                    (Some(p), Some(q)) => (q[0] - p[0], q[1] - p[1]),
                    (None, Some(q)) => (q[0] - cur[0], q[1] - cur[1]),
                    (Some(p), None) => (cur[0] - p[0], cur[1] - p[1]),
                    (None, None) => (0.0, 0.0),
                };
                let tlen = tx.hypot(ty).max(1e-4);
                let ux = tx / tlen;
                let uy = ty / tlen;
                pt.handle_in = prev.map(|p| {
                    let d = (cur[0] - p[0]).hypot(cur[1] - p[1]) * 0.28;
                    [cur[0] - ux * d, cur[1] - uy * d]
                });
                pt.handle_out = next.map(|q| {
                    let d = (q[0] - cur[0]).hypot(q[1] - cur[1]) * 0.28;
                    [cur[0] + ux * d, cur[1] + uy * d]
                });
                self.state.design_studio.notice = Some("已平滑为圆润矢量曲线".to_owned());
            }
        }
        self.state.design_studio.mark_changed(false);
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtract_polygons_carves_corner_cleanly() {
        let rect = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
        let corner_cut = vec![[60.0, -10.0], [110.0, -10.0], [110.0, 40.0], [60.0, 40.0]];
        let res = subtract_polygons(&rect, &corner_cut);
        assert_eq!(res.len(), 1, "corner cut should yield a single L-shaped 6-gon");
        let area = signed_area(&res[0]).abs();
        // Original area 10000 minus 40x40 = 1600 -> 8400
        assert!(
            (area - 8400.0).abs() < 25.0,
            "expected carved area ~8400, got {area}"
        );
    }

    #[test]
    fn subtract_polygons_splits_rectangle_into_two() {
        let rect = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
        let strip = vec![[40.0, -10.0], [60.0, -10.0], [60.0, 110.0], [40.0, 110.0]];
        let res = subtract_polygons(&rect, &strip);
        assert_eq!(res.len(), 2, "vertical center cut should split into 2 shapes");
        let total_area: f32 = res.iter().map(|p| signed_area(p).abs()).sum();
        assert!(
            (total_area - 8000.0).abs() < 40.0,
            "expected combined area ~8000, got {total_area}"
        );
    }
}
