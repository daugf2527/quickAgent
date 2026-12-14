//! Interactive infinite-viewport GPU canvas for Design Studio
//! (Vector Shapes + Cubic Bezier Pen/DirectSelect + Pencil Smoothing + Sparse Tiled Raster).

use crate::state::{
    BezierHandleKind, CachedRasterTexture, DesignMessage, DesignStudioState, DesignTool, Message,
};
use crate::theme::Palette;
use crate::views::{bold_font, mono_font, ui_font};
use iced::widget::canvas;
use iced::{Color, Event, Pixels, Point, Rectangle, Renderer, Size, Theme, alignment, mouse};
use rust_design::{BezierPoint, DesignNode, NodeKind, Paint, Rgba8, StrokeStyle, TextAlign};

fn to_color(c: Rgba8, opacity: f32) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, (c.alpha_f32() * opacity).clamp(0.0, 1.0))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResizeHandle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

#[derive(Debug, Default)]
pub(super) struct CanvasInteraction {
    cursor_screen: Option<Point>,
    drag: Option<DragMode>,
    snap_x: Option<f32>,
    snap_y: Option<f32>,
}

#[derive(Debug, Clone)]
enum DragMode {
    Pan {
        last_screen: Point,
    },
    Move {
        id: String,
        last_doc: [f32; 2],
        moved: bool,
    },
    Resize {
        id: String,
        handle: ResizeHandle,
        orig_bounds: [f32; 4],
        start_doc: [f32; 2],
        moved: bool,
    },
    BezierDrag {
        id: String,
        index: usize,
        handle: BezierHandleKind,
        moved: bool,
    },
    ShapeCreate {
        tool: DesignTool,
        start_doc: [f32; 2],
        cur_doc: [f32; 2],
    },
    PenHandleDrag {
        anchor: [f32; 2],
        cur_doc: [f32; 2],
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
        let x = (bounds.width - w) * 0.5 + self.state.pan[0];
        let y = (bounds.height - h) * 0.5 + self.state.pan[1];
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

    fn hit_resize_handle(&self, p: Point, node: &DesignNode, r: Rectangle, s: f32) -> Option<ResizeHandle> {
        let [x, y, w, h] = node.bounds();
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
            if (p.x - sp.x).abs() <= 7.0 && (p.y - sp.y).abs() <= 7.0 {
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
        let NodeKind::Path { points, .. } = &node.kind else {
            return None;
        };
        for (idx, pt) in points.iter().enumerate() {
            if let Some(hi) = pt.handle_in {
                let sp = self.doc_to_screen(hi, r, s);
                if (p.x - sp.x).hypot(p.y - sp.y) <= 7.5 {
                    return Some((idx, BezierHandleKind::In));
                }
            }
            if let Some(ho) = pt.handle_out {
                let sp = self.doc_to_screen(ho, r, s);
                if (p.x - sp.x).hypot(p.y - sp.y) <= 7.5 {
                    return Some((idx, BezierHandleKind::Out));
                }
            }
            let sa = self.doc_to_screen(pt.anchor, r, s);
            if (p.x - sa.x).hypot(p.y - sa.y) <= 8.0 {
                return Some((idx, BezierHandleKind::Anchor));
            }
        }
        None
    }

    fn compute_snap(&self, moving_id: &str, dx: f32, dy: f32) -> (f32, f32, Option<f32>, Option<f32>) {
        let Some(node) = self.state.doc.find_node(moving_id) else {
            return (dx, dy, None, None);
        };
        let [x, y, w, h] = node.bounds();
        let nx = x + dx;
        let ny = y + dy;
        let ncx = nx + w * 0.5;
        let ncy = ny + h * 0.5;
        let nr = nx + w;
        let nb = ny + h;
        let aw = self.state.doc.artboard.width;
        let ah = self.state.doc.artboard.height;
        let threshold = 5.0;

        let mut best_dx = dx;
        let mut best_dy = dy;
        let mut snap_x = None;
        let mut snap_y = None;

        for target_x in [0.0, aw * 0.5, aw] {
            for candidate in [nx, ncx, nr] {
                if (candidate - target_x).abs() <= threshold {
                    best_dx = dx + (target_x - candidate);
                    snap_x = Some(target_x);
                    break;
                }
            }
        }
        for target_y in [0.0, ah * 0.5, ah] {
            for candidate in [ny, ncy, nb] {
                if (candidate - target_y).abs() <= threshold {
                    best_dy = dy + (target_y - candidate);
                    snap_y = Some(target_y);
                    break;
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
                match self.state.tool {
                    DesignTool::Hand => {
                        interaction.drag = Some(DragMode::Pan { last_screen: pos });
                        Some(canvas::Action::capture())
                    }
                    DesignTool::Select => {
                        if let Some(sel) = self.state.selected_node()
                            && !sel.locked
                            && let Some(handle) = self.hit_resize_handle(pos, sel, ab, scale)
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
                        if let Some(hit_id) = self.state.doc.hit_test_top(doc_pt[0], doc_pt[1]) {
                            interaction.drag = Some(DragMode::Move {
                                id: hit_id.clone(),
                                last_doc: doc_pt,
                                moved: false,
                            });
                            return Some(
                                canvas::Action::publish(Message::Design(DesignMessage::SelectNode(
                                    Some(hit_id),
                                )))
                                .and_capture(),
                            );
                        }
                        Some(canvas::Action::publish(Message::Design(
                            DesignMessage::SelectNode(None),
                        )))
                    }
                    DesignTool::DirectSelect => {
                        if let Some(sel) = self.state.selected_node()
                            && !sel.locked
                            && let Some((index, handle)) = self.hit_bezier_handle(pos, sel, ab, scale)
                        {
                            interaction.drag = Some(DragMode::BezierDrag {
                                id: sel.id.clone(),
                                index,
                                handle,
                                moved: false,
                            });
                            return Some(canvas::Action::capture());
                        }
                        if let Some(hit_id) = self.state.doc.hit_test_top(doc_pt[0], doc_pt[1]) {
                            return Some(
                                canvas::Action::publish(Message::Design(DesignMessage::SelectNode(
                                    Some(hit_id),
                                )))
                                .and_capture(),
                            );
                        }
                        None
                    }
                    DesignTool::Pen => {
                        // Clicking near first anchor closes the path!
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
                        interaction.drag = Some(DragMode::PenHandleDrag {
                            anchor: doc_pt,
                            cur_doc: doc_pt,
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
                    return if matches!(
                        self.state.tool,
                        DesignTool::Pen | DesignTool::Brush | DesignTool::Eraser
                    ) {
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
                    DragMode::Move { id, last_doc, moved } => {
                        let raw_dx = doc_pt[0] - last_doc[0];
                        let raw_dy = doc_pt[1] - last_doc[1];
                        if raw_dx.abs() < 0.25 && raw_dy.abs() < 0.25 {
                            return Some(canvas::Action::capture());
                        }
                        let id_clone = id.clone();
                        let first_move = !*moved;
                        *moved = true;
                        *last_doc = doc_pt;
                        let (sdx, sdy, sx, sy) = self.compute_snap(&id_clone, raw_dx, raw_dy);
                        interaction.snap_x = sx;
                        interaction.snap_y = sy;
                        Some(
                            canvas::Action::publish(Message::Design(DesignMessage::MoveNode {
                                id: id_clone,
                                dx: sdx,
                                dy: sdy,
                                commit_undo: first_move,
                            }))
                            .and_capture(),
                        )
                    }
                    DragMode::Resize { id, handle, orig_bounds, start_doc, moved } => {
                        let dx = doc_pt[0] - start_doc[0];
                        let dy = doc_pt[1] - start_doc[1];
                        let [mut x, mut y, mut w, mut h] = *orig_bounds;
                        match handle {
                            ResizeHandle::TopLeft => {
                                x += dx;
                                y += dy;
                                w -= dx;
                                h -= dy;
                            }
                            ResizeHandle::Top => {
                                y += dy;
                                h -= dy;
                            }
                            ResizeHandle::TopRight => {
                                y += dy;
                                w += dx;
                                h -= dy;
                            }
                            ResizeHandle::Right => {
                                w += dx;
                            }
                            ResizeHandle::BottomRight => {
                                w += dx;
                                h += dy;
                            }
                            ResizeHandle::Bottom => {
                                h += dy;
                            }
                            ResizeHandle::BottomLeft => {
                                x += dx;
                                w -= dx;
                                h += dy;
                            }
                            ResizeHandle::Left => {
                                x += dx;
                                w -= dx;
                            }
                        }
                        if w < 8.0 {
                            w = 8.0;
                        }
                        if h < 8.0 {
                            h = 8.0;
                        }
                        let first_move = !*moved;
                        *moved = true;
                        Some(
                            canvas::Action::publish(Message::Design(DesignMessage::ResizeNode {
                                id: id.clone(),
                                bounds: [x, y, w, h],
                                commit_undo: first_move,
                            }))
                            .and_capture(),
                        )
                    }
                    DragMode::BezierDrag { id, index, handle, moved } => {
                        let first_move = !*moved;
                        *moved = true;
                        Some(
                            canvas::Action::publish(Message::Design(
                                DesignMessage::UpdateBezierPoint {
                                    id: id.clone(),
                                    index: *index,
                                    handle: *handle,
                                    pos: doc_pt,
                                    commit_undo: first_move,
                                },
                            ))
                            .and_capture(),
                        )
                    }
                    DragMode::ShapeCreate { cur_doc, .. } => {
                        *cur_doc = doc_pt;
                        Some(canvas::Action::request_redraw().and_capture())
                    }
                    DragMode::PenHandleDrag { cur_doc, .. } => {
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
                    DragMode::PenHandleDrag { anchor, cur_doc } => {
                        let dist = (cur_doc[0] - anchor[0]).hypot(cur_doc[1] - anchor[1]);
                        let handle_out = (dist >= 4.0).then_some(cur_doc);
                        Some(
                            canvas::Action::publish(Message::Design(DesignMessage::PenAddPoint {
                                anchor,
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

        // 3. Render all visible layers clipped cleanly to artboard in a dedicated middle Geometry
        let mut content_frame = canvas::Frame::new(renderer, bounds.size());
        content_frame.with_clip(ab, |clipped| {
            for node in &self.state.doc.layers {
                if !node.visible || node.opacity <= 0.001 {
                    continue;
                }
                draw_design_node(
                    clipped,
                    node,
                    ab,
                    scale,
                    self.state.raster_textures.get(&node.id),
                );
            }

            // Live raster stroke preview while painting
            if let Some(DragMode::RasterPaint { points, erase }) = &interaction.drag
                && !points.is_empty()
            {
                let preview_color = if *erase {
                    Color::from_rgba8(255, 255, 255, 0.65)
                } else {
                    to_color(self.state.brush_color, 0.85)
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

        // 5. Selection & DirectSelect Bezier overlays
        if let Some(sel) = self.state.selected_node() {
            let [x, y, w, h] = sel.bounds();
            let sr = Rectangle {
                x: ab.x + x * scale,
                y: ab.y + y * scale,
                width: w * scale,
                height: h * scale,
            };
            frame.stroke(
                &canvas::Path::rectangle(sr.position(), sr.size()),
                canvas::Stroke::default().with_color(accent).with_width(1.5),
            );
            if self.state.tool == DesignTool::Select && !sel.locked {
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
            } else if self.state.tool == DesignTool::DirectSelect
                && let NodeKind::Path { points, .. } = &sel.kind
            {
                draw_bezier_handles(&mut frame, points, ab, scale, accent);
            }
        }

        // 6. Live Pen draft overlay
        if !self.state.pen_draft.is_empty() {
            let preview_path = build_canvas_bezier(&self.state.pen_draft, false, ab, scale);
            frame.stroke(
                &preview_path,
                canvas::Stroke::default().with_color(accent).with_width(2.0),
            );
            draw_bezier_handles(&mut frame, &self.state.pen_draft, ab, scale, accent);
            if let Some(cur) = interaction.cursor_screen
                && let Some(last) = self.state.pen_draft.last()
            {
                let from = self.doc_to_screen(last.anchor, ab, scale);
                frame.stroke(
                    &canvas::Path::line(from, cur),
                    canvas::Stroke::default()
                        .with_color(accent.scale_alpha(0.6))
                        .with_width(1.2),
                );
            }
        }
        if let Some(DragMode::PenHandleDrag { anchor, cur_doc }) = &interaction.drag {
            let sa = self.doc_to_screen(*anchor, ab, scale);
            let so = self.doc_to_screen(*cur_doc, ab, scale);
            let si = Point::new(2.0 * sa.x - so.x, 2.0 * sa.y - so.y);
            frame.stroke(
                &canvas::Path::line(si, so),
                canvas::Stroke::default().with_color(accent).with_width(1.2),
            );
            frame.fill(&canvas::Path::circle(sa, 4.5), accent);
            frame.fill(&canvas::Path::circle(so, 3.5), Color::WHITE);
            frame.stroke(
                &canvas::Path::circle(so, 3.5),
                canvas::Stroke::default().with_color(accent).with_width(1.5),
            );
        }

        // 7. Live ShapeCreate / PencilDrag / Brush cursor overlays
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
            frame.stroke(
                &path,
                canvas::Stroke::default().with_color(accent).with_width(1.6),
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
                canvas::Stroke::default().with_color(accent).with_width(2.0),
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
                        accent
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
        if cursor.position_in(bounds).is_none() {
            return mouse::Interaction::default();
        }
        if matches!(interaction.drag, Some(DragMode::Pan { .. }))
            || self.state.tool == DesignTool::Hand
        {
            return mouse::Interaction::Grabbing;
        }
        match self.state.tool {
            DesignTool::Select | DesignTool::DirectSelect => mouse::Interaction::Pointer,
            _ => mouse::Interaction::Crosshair,
        }
    }
}

fn fill_canvas_path(
    frame: &mut canvas::Frame,
    path: &canvas::Path,
    paint: &Paint,
    screen_bounds: Rectangle,
    opacity: f32,
) {
    match paint {
        Paint::None => {}
        Paint::Solid { color } => {
            frame.fill(path, to_color(*color, opacity));
        }
        Paint::LinearGradient { start, end, from, to } => {
            let p0 = Point::new(
                screen_bounds.x + start[0] * screen_bounds.width,
                screen_bounds.y + start[1] * screen_bounds.height,
            );
            let p1 = Point::new(
                screen_bounds.x + end[0] * screen_bounds.width,
                screen_bounds.y + end[1] * screen_bounds.height,
            );
            let grad = canvas::gradient::Linear::new(p0, p1)
                .add_stop(0.0, to_color(*from, opacity))
                .add_stop(1.0, to_color(*to, opacity));
            frame.fill(path, grad);
        }
    }
}

fn stroke_canvas_path(
    frame: &mut canvas::Frame,
    path: &canvas::Path,
    style: Option<&StrokeStyle>,
    scale: f32,
    opacity: f32,
) {
    let Some(st) = style else { return };
    let mut stroke = canvas::Stroke::default()
        .with_color(to_color(st.color, opacity))
        .with_width((st.width * scale).max(0.75))
        .with_line_cap(canvas::LineCap::Round)
        .with_line_join(canvas::LineJoin::Round);
    if st.dashed {
        stroke.line_dash = canvas::LineDash {
            segments: &[8.0, 5.0],
            offset: 0,
        };
    }
    frame.stroke(path, stroke);
}

fn rounded_rect_canvas_path(r: Rectangle, radius: f32) -> canvas::Path {
    let rad = radius.min(r.width * 0.5).min(r.height * 0.5).max(0.0);
    canvas::Path::new(|p| {
        if rad <= 0.5 {
            p.rectangle(r.position(), r.size());
            return;
        }
        let x0 = r.x;
        let y0 = r.y;
        let x1 = r.x + r.width;
        let y1 = r.y + r.height;
        p.move_to(Point::new(x0 + rad, y0));
        p.line_to(Point::new(x1 - rad, y0));
        p.quadratic_curve_to(Point::new(x1, y0), Point::new(x1, y0 + rad));
        p.line_to(Point::new(x1, y1 - rad));
        p.quadratic_curve_to(Point::new(x1, y1), Point::new(x1 - rad, y1));
        p.line_to(Point::new(x0 + rad, y1));
        p.quadratic_curve_to(Point::new(x0, y1), Point::new(x0, y1 - rad));
        p.line_to(Point::new(x0, y0 + rad));
        p.quadratic_curve_to(Point::new(x0, y0), Point::new(x0 + rad, y0));
        p.close();
    })
}

fn ellipse_canvas_path(r: Rectangle) -> canvas::Path {
    canvas::Path::new(|p| {
        let cx = r.center_x();
        let cy = r.center_y();
        let rx = r.width * 0.5;
        let ry = r.height * 0.5;
        for i in 0..48 {
            let a = i as f32 * std::f32::consts::TAU / 48.0;
            let pt = Point::new(cx + a.cos() * rx, cy + a.sin() * ry);
            if i == 0 {
                p.move_to(pt);
            } else {
                p.line_to(pt);
            }
        }
        p.close();
    })
}

fn build_canvas_bezier(
    points: &[BezierPoint],
    closed: bool,
    ab: Rectangle,
    scale: f32,
) -> canvas::Path {
    canvas::Path::new(|p| {
        if points.is_empty() {
            return;
        }
        let map = |d: [f32; 2]| Point::new(ab.x + d[0] * scale, ab.y + d[1] * scale);
        p.move_to(map(points[0].anchor));
        let segs = if closed {
            points.len()
        } else {
            points.len().saturating_sub(1)
        };
        for i in 0..segs {
            let a = points[i];
            let b = points[(i + 1) % points.len()];
            if a.handle_out.is_some() || b.handle_in.is_some() {
                let c1 = map(a.handle_out.unwrap_or(a.anchor));
                let c2 = map(b.handle_in.unwrap_or(b.anchor));
                p.bezier_curve_to(c1, c2, map(b.anchor));
            } else {
                p.line_to(map(b.anchor));
            }
        }
        if closed {
            p.close();
        }
    })
}

fn draw_bezier_handles(
    frame: &mut canvas::Frame,
    points: &[BezierPoint],
    ab: Rectangle,
    scale: f32,
    accent: Color,
) {
    let map = |d: [f32; 2]| Point::new(ab.x + d[0] * scale, ab.y + d[1] * scale);
    for pt in points {
        let sa = map(pt.anchor);
        for h in [pt.handle_in, pt.handle_out].into_iter().flatten() {
            let sh = map(h);
            frame.stroke(
                &canvas::Path::line(sa, sh),
                canvas::Stroke::default()
                    .with_color(accent.scale_alpha(0.65))
                    .with_width(1.1),
            );
            frame.fill(&canvas::Path::circle(sh, 3.5), Color::WHITE);
            frame.stroke(
                &canvas::Path::circle(sh, 3.5),
                canvas::Stroke::default().with_color(accent).with_width(1.4),
            );
        }
        let box_r = Rectangle::new(Point::new(sa.x - 4.0, sa.y - 4.0), Size::new(8.0, 8.0));
        frame.fill_rectangle(box_r.position(), box_r.size(), accent);
        frame.stroke(
            &canvas::Path::rectangle(box_r.position(), box_r.size()),
            canvas::Stroke::default().with_color(Color::WHITE).with_width(1.2),
        );
    }
}

fn draw_design_node(
    frame: &mut canvas::Frame,
    node: &DesignNode,
    ab: Rectangle,
    scale: f32,
    raster_tex: Option<&CachedRasterTexture>,
) {
    let [bx, by, bw, bh] = node.bounds();
    let sr = Rectangle {
        x: ab.x + bx * scale,
        y: ab.y + by * scale,
        width: bw * scale,
        height: bh * scale,
    };
    match &node.kind {
        NodeKind::Rect { radius, fill, stroke, .. } => {
            let path = rounded_rect_canvas_path(sr, *radius * scale);
            fill_canvas_path(frame, &path, fill, sr, node.opacity);
            stroke_canvas_path(frame, &path, stroke.as_ref(), scale, node.opacity);
        }
        NodeKind::Ellipse { fill, stroke, .. } => {
            let path = ellipse_canvas_path(sr);
            fill_canvas_path(frame, &path, fill, sr, node.opacity);
            stroke_canvas_path(frame, &path, stroke.as_ref(), scale, node.opacity);
        }
        NodeKind::Line { x1, y1, x2, y2, stroke } => {
            let p0 = Point::new(ab.x + *x1 * scale, ab.y + *y1 * scale);
            let p1 = Point::new(ab.x + *x2 * scale, ab.y + *y2 * scale);
            let path = canvas::Path::line(p0, p1);
            stroke_canvas_path(frame, &path, Some(stroke), scale, node.opacity);
        }
        NodeKind::Path { points, closed, fill, stroke } => {
            let path = build_canvas_bezier(points, *closed, ab, scale);
            fill_canvas_path(frame, &path, fill, sr, node.opacity);
            stroke_canvas_path(frame, &path, stroke.as_ref(), scale, node.opacity);
        }
        NodeKind::Text { content, font_size, bold, color, align, .. } => {
            let (tx, align_x) = match align {
                TextAlign::Left => (sr.x, iced::widget::text::Alignment::Left),
                TextAlign::Center => (sr.center_x(), iced::widget::text::Alignment::Center),
                TextAlign::Right => (sr.x + sr.width, iced::widget::text::Alignment::Right),
            };
            frame.fill_text(canvas::Text {
                content: content.clone(),
                position: Point::new(tx, sr.y),
                color: to_color(*color, node.opacity),
                size: Pixels((*font_size * scale).clamp(4.0, 240.0)),
                font: if *bold { bold_font() } else { ui_font() },
                align_x,
                align_y: alignment::Vertical::Top,
                ..canvas::Text::default()
            });
        }
        NodeKind::Raster { .. } => {
            if let Some(tex) = raster_tex {
                let dst = Rectangle {
                    x: ab.x + tex.x * scale,
                    y: ab.y + tex.y * scale,
                    width: tex.width * scale,
                    height: tex.height * scale,
                };
                frame.draw_image(
                    dst,
                    iced::advanced::image::Image::new(tex.handle.clone()).opacity(node.opacity),
                );
            }
        }
        NodeKind::Image { x, y, width, height, .. } => {
            if let Some(tex) = raster_tex {
                let dst = Rectangle {
                    x: ab.x + *x * scale,
                    y: ab.y + *y * scale,
                    width: *width * scale,
                    height: *height * scale,
                };
                frame.draw_image(
                    dst,
                    iced::advanced::image::Image::new(tex.handle.clone()).opacity(node.opacity),
                );
            }
        }
    }
}

fn draw_pixel_rulers(
    frame: &mut canvas::Frame,
    size: Size,
    ab: Rectangle,
    scale: f32,
    dark: bool,
    accent: Color,
    cursor_screen: Option<Point>,
) {
    let r = 20.0f32;
    let bg = if dark {
        Color::from_rgb8(0x16, 0x1C, 0x1B)
    } else {
        Color::from_rgb8(0xF6, 0xF9, 0xF7)
    };
    let line_c = if dark {
        Color::from_rgba8(255, 255, 255, 0.14)
    } else {
        Color::from_rgba8(15, 23, 42, 0.14)
    };
    let tick_c = if dark {
        Color::from_rgba8(203, 213, 225, 0.42)
    } else {
        Color::from_rgba8(71, 85, 105, 0.45)
    };
    let label_c = if dark {
        Color::from_rgba8(203, 213, 225, 0.72)
    } else {
        Color::from_rgba8(71, 85, 105, 0.78)
    };

    // Ruler strips
    frame.fill_rectangle(Point::new(r, 0.0), Size::new((size.width - r).max(0.0), r), bg);
    frame.fill_rectangle(Point::new(0.0, r), Size::new(r, (size.height - r).max(0.0)), bg);
    frame.fill_rectangle(Point::ORIGIN, Size::new(r, r), bg);

    // Adaptive major tick step in document pixels so labels stay readable at any zoom
    let major_step: f32 = if scale >= 1.5 {
        50.0
    } else if scale >= 0.65 {
        100.0
    } else {
        200.0
    };
    let minor_step = major_step / 5.0;

    // Horizontal ruler ticks & numbers
    let start_doc_x = (((r - ab.x) / scale) / minor_step).floor() * minor_step;
    let end_doc_x = ((size.width - ab.x) / scale) + minor_step;
    let mut dx = start_doc_x;
    while dx <= end_doc_x {
        let sx = ab.x + dx * scale;
        if sx >= r && sx <= size.width {
            let is_major = (dx / major_step).round() * major_step == dx;
            let tick_h = if is_major { 8.0 } else { 4.0 };
            frame.stroke(
                &canvas::Path::line(Point::new(sx, r - tick_h), Point::new(sx, r)),
                canvas::Stroke::default().with_color(tick_c).with_width(1.0),
            );
            if is_major {
                frame.fill_text(canvas::Text {
                    content: format!("{}", dx.round() as i32),
                    position: Point::new(sx + 3.0, 2.5),
                    color: label_c,
                    size: Pixels(9.0),
                    font: mono_font(),
                    ..canvas::Text::default()
                });
            }
        }
        dx += minor_step;
    }

    // Vertical ruler ticks & numbers
    let start_doc_y = (((r - ab.y) / scale) / minor_step).floor() * minor_step;
    let end_doc_y = ((size.height - ab.y) / scale) + minor_step;
    let mut dy = start_doc_y;
    while dy <= end_doc_y {
        let sy = ab.y + dy * scale;
        if sy >= r && sy <= size.height {
            let is_major = (dy / major_step).round() * major_step == dy;
            let tick_w = if is_major { 8.0 } else { 4.0 };
            frame.stroke(
                &canvas::Path::line(Point::new(r - tick_w, sy), Point::new(r, sy)),
                canvas::Stroke::default().with_color(tick_c).with_width(1.0),
            );
            if is_major {
                frame.fill_text(canvas::Text {
                    content: format!("{}", dy.round() as i32),
                    position: Point::new(2.0, sy + 2.0),
                    color: label_c,
                    size: Pixels(8.5),
                    font: mono_font(),
                    ..canvas::Text::default()
                });
            }
        }
        dy += minor_step;
    }

    // Live cursor tracking indicator on both rulers
    if let Some(cur) = cursor_screen {
        if cur.x >= r {
            frame.stroke(
                &canvas::Path::line(Point::new(cur.x, 0.0), Point::new(cur.x, r)),
                canvas::Stroke::default().with_color(accent).with_width(1.5),
            );
        }
        if cur.y >= r {
            frame.stroke(
                &canvas::Path::line(Point::new(0.0, cur.y), Point::new(r, cur.y)),
                canvas::Stroke::default().with_color(accent).with_width(1.5),
            );
        }
    }

    // Ruler borders + corner `px` tag
    frame.stroke(
        &canvas::Path::line(Point::new(0.0, r), Point::new(size.width, r)),
        canvas::Stroke::default().with_color(line_c).with_width(1.0),
    );
    frame.stroke(
        &canvas::Path::line(Point::new(r, 0.0), Point::new(r, size.height)),
        canvas::Stroke::default().with_color(line_c).with_width(1.0),
    );
    frame.fill_text(canvas::Text {
        content: "px".into(),
        position: Point::new(4.0, 4.0),
        color: label_c,
        size: Pixels(9.0),
        font: mono_font(),
        ..canvas::Text::default()
    });
}
