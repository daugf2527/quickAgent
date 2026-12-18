//! Canvas GPU rendering helpers for Lanhu / Google Stitch UI Prototyping:
//! - Multi-screen artboard frames & device bezel in Preview mode
//! - Curved interaction flow arrows (`PrototypeLink`)
//! - Numbered Lanhu PRD callout pins (`PrdAnnotation`)
//! - Real-time Lanhu redline distance measurements (`compute_redlines`)
//! - Clickable hotspot highlights in Preview mode

use super::canvas_draw::to_color;
use crate::state::{DesignStudioState, DesignWorkspaceMode};
use crate::views::{bold_font, mono_font, ui_font};
use iced::widget::canvas;
use iced::{Color, Pixels, Point, Rectangle, Size};
use rust_design::{UiScreen, compute_redlines};

fn doc_pt_to_screen(pt: [f32; 2], ab: Rectangle, scale: f32) -> Point {
    Point::new(ab.x + pt[0] * scale, ab.y + pt[1] * scale)
}

fn doc_rect_to_screen(r: [f32; 4], ab: Rectangle, scale: f32) -> Rectangle {
    Rectangle::new(
        Point::new(ab.x + r[0] * scale, ab.y + r[1] * scale),
        Size::new(r[2] * scale, r[3] * scale),
    )
}

/// Draw backgrounds and drop shadows for all UI screens (or only the active screen with
/// a sleek device frame in Preview mode).
pub(super) fn draw_screens_background(
    frame: &mut canvas::Frame,
    state: &DesignStudioState,
    ab: Rectangle,
    scale: f32,
    dark: bool,
) {
    let screens = state.doc.effective_screens();
    let shadow_c = Color::from_rgba8(0, 0, 0, if dark { 0.42 } else { 0.12 });

    if state.workspace_mode == DesignWorkspaceMode::Preview {
        let active = active_preview_screen(state, &screens);
        let sr = doc_rect_to_screen(active.bounds(), ab, scale);
        // Subtle device bezel around active screen
        let pad = 10.0;
        let bezel = Rectangle::new(
            Point::new(sr.x - pad, sr.y - pad),
            Size::new(sr.width + pad * 2.0, sr.height + pad * 2.0),
        );
        frame.fill_rectangle(
            Point::new(bezel.x + 8.0, bezel.y + 12.0),
            bezel.size(),
            Color::from_rgba8(0, 0, 0, 0.32),
        );
        frame.fill_rectangle(
            bezel.position(),
            bezel.size(),
            Color::from_rgb8(0x1E, 0x29, 0x3B),
        );
        frame.fill_rectangle(sr.position(), sr.size(), to_color(active.background, 1.0));
        return;
    }

    let vp = Rectangle::new(Point::ORIGIN, frame.size());
    for s in &screens {
        let sr = doc_rect_to_screen(s.bounds(), ab, scale);
        if let Some(sh) = Rectangle::new(Point::new(sr.x + 6.0, sr.y + 8.0), sr.size()).intersection(&vp) {
            frame.fill_rectangle(sh.position(), sh.size(), shadow_c);
        }
        if let Some(clamped) = sr.intersection(&vp) {
            frame.fill_rectangle(clamped.position(), clamped.size(), to_color(s.background, 1.0));
        }
    }
}

/// Hit-test a multi-screen page title strip (`(sr.y - 22)..sr.y`) so dragging the header
/// smoothly moves the whole page along with its layers and PRD pins.
pub(super) fn hit_screen_header(
    state: &DesignStudioState,
    pos: Point,
    ab: Rectangle,
    scale: f32,
) -> Option<String> {
    if state.workspace_mode == DesignWorkspaceMode::Preview {
        return None;
    }
    let screens = state.doc.effective_screens();
    if screens.len() <= 1 {
        return None;
    }
    for s in &screens {
        let sr = doc_rect_to_screen(s.bounds(), ab, scale);
        let top = (sr.y - 22.0).max(0.0);
        if pos.x >= sr.x && pos.x <= sr.x + sr.width.max(120.0) && pos.y >= top && pos.y <= sr.y + 2.0 {
            return Some(s.id.clone());
        }
    }
    None
}

/// Resolve which screen is currently displayed in Preview mode.
pub(super) fn active_preview_screen(state: &DesignStudioState, screens: &[UiScreen]) -> UiScreen {
    if let Some(id) = state.active_screen_id.as_deref()
        && let Some(found) = screens.iter().find(|s| s.id == id)
    {
        return found.clone();
    }
    screens.first().cloned().unwrap_or(UiScreen {
        id: "screen_main".into(),
        name: state.doc.artboard.name.clone(),
        x: 0.0,
        y: 0.0,
        width: state.doc.artboard.width,
        height: state.doc.artboard.height,
        background: state.doc.artboard.background,
        description: String::new(),
    })
}

/// Compute screen-space clip union covering all visible screens in Design/Inspect, or just
/// the active screen in Preview mode — strictly clamped to the canvas viewport `viewport`
/// so off-screen pages never bleed over adjacent side panels.
pub(super) fn visible_screens_clip(
    state: &DesignStudioState,
    ab: Rectangle,
    scale: f32,
    viewport: Size,
) -> Rectangle {
    let vp = Rectangle::new(Point::ORIGIN, viewport);
    let screens = state.doc.effective_screens();
    let raw = if state.workspace_mode == DesignWorkspaceMode::Preview {
        let active = active_preview_screen(state, &screens);
        doc_rect_to_screen(active.bounds(), ab, scale)
    } else if screens.len() <= 1 {
        ab
    } else {
        doc_rect_to_screen(state.doc.world_bounds(), ab, scale)
    };
    raw.intersection(&vp)
        .unwrap_or_else(|| Rectangle::new(Point::ORIGIN, Size::new(1.0, 1.0)))
}

/// Draw multi-screen frame borders and title captions above each screen.
pub(super) fn draw_screens_chrome(
    frame: &mut canvas::Frame,
    state: &DesignStudioState,
    ab: Rectangle,
    scale: f32,
    dark: bool,
) {
    let screens = state.doc.effective_screens();
    let active_id = state.active_screen_id.as_deref();
    let min_y = if state.show_rulers { 24.0 } else { 4.0 };

    if state.workspace_mode == DesignWorkspaceMode::Preview {
        let active = active_preview_screen(state, &screens);
        let sr = doc_rect_to_screen(active.bounds(), ab, scale);
        frame.fill_text(canvas::Text {
            content: format!(
                "▶ 原型演示 · {} ({}×{})",
                active.name,
                active.width.round() as i32,
                active.height.round() as i32
            ),
            position: Point::new(sr.x, (sr.y - 30.0).max(min_y)),
            color: Color::from_rgb8(0x10, 0xB9, 0x81),
            size: Pixels(12.0),
            font: bold_font(),
            ..canvas::Text::default()
        });
        return;
    }

    for (idx, s) in screens.iter().enumerate() {
        let sr = doc_rect_to_screen(s.bounds(), ab, scale);
        let is_active = active_id == Some(s.id.as_str()) || (active_id.is_none() && idx == 0);
        let border_c = if is_active && screens.len() > 1 {
            Color::from_rgb8(0x0E, 0xA5, 0xE9)
        } else {
            Color::from_rgba8(15, 23, 42, if dark { 0.38 } else { 0.16 })
        };
        frame.stroke(
            &canvas::Path::rectangle(sr.position(), sr.size()),
            canvas::Stroke::default()
                .with_color(border_c)
                .with_width(if is_active && screens.len() > 1 { 1.6 } else { 1.0 }),
        );
        let mirror_tag = if idx == 0 && state.mirror_view {
            " · 镜像预览中 (M)"
        } else {
            ""
        };
        frame.fill_text(canvas::Text {
            content: format!(
                "{} · {}×{}{mirror_tag}",
                s.name,
                s.width.round() as i32,
                s.height.round() as i32
            ),
            position: Point::new(sr.x, (sr.y - 18.0).max(min_y)),
            color: if idx == 0 && state.mirror_view {
                Color::from_rgb8(0xD9, 0x77, 0x06)
            } else if is_active && screens.len() > 1 {
                Color::from_rgb8(0x02, 0x84, 0xC7)
            } else if dark {
                Color::from_rgba8(203, 213, 225, 0.78)
            } else {
                Color::from_rgba8(71, 85, 105, 0.82)
            },
            size: Pixels(11.0),
            font: if is_active && screens.len() > 1 {
                bold_font()
            } else {
                ui_font()
            },
            ..canvas::Text::default()
        });
    }
}

/// Draw Lanhu / Figma-style curved Bezier navigation arrows connecting interactive layers
/// to their target UI screens.
pub(super) fn draw_prototype_links(
    frame: &mut canvas::Frame,
    state: &DesignStudioState,
    ab: Rectangle,
    scale: f32,
) {
    if !state.show_proto_links
        || state.workspace_mode == DesignWorkspaceMode::Preview
        || state.doc.links.is_empty()
    {
        return;
    }
    let screens = state.doc.effective_screens();
    let sel_id = state.selected_id.as_deref();

    for link in &state.doc.links {
        let Some(src_node) = state.doc.find_node(&link.source_layer_id) else {
            continue;
        };
        let Some(dst_screen) = screens.iter().find(|s| s.id == link.target_screen_id) else {
            continue;
        };
        let [lx, ly, lw, lh] = src_node.bounds();
        let src_cx = lx + lw * 0.5;
        let dst_cx = dst_screen.x + dst_screen.width * 0.5;
        let going_right = dst_cx >= src_cx;

        let start_doc = if going_right {
            [lx + lw, ly + lh * 0.5]
        } else {
            [lx, ly + lh * 0.5]
        };
        let end_doc = if going_right {
            [dst_screen.x, (ly + lh * 0.5).clamp(dst_screen.y + 40.0, dst_screen.y + dst_screen.height - 40.0)]
        } else {
            [dst_screen.x + dst_screen.width, (ly + lh * 0.5).clamp(dst_screen.y + 40.0, dst_screen.y + dst_screen.height - 40.0)]
        };

        let p0 = doc_pt_to_screen(start_doc, ab, scale);
        let p3 = doc_pt_to_screen(end_doc, ab, scale);
        let dx = (p3.x - p0.x).abs().max(48.0) * 0.45;
        let dir = if going_right { 1.0 } else { -1.0 };
        // Arch backward links gracefully above screen headers so they never slice across titles
        let arch_y = if !going_right && (p0.x - p3.x).abs() > 140.0 {
            -46.0
        } else {
            0.0
        };
        let c1 = Point::new(p0.x + dir * dx, p0.y + arch_y);
        let c2 = Point::new(p3.x - dir * dx, p3.y + arch_y);

        let is_selected = sel_id == Some(link.source_layer_id.as_str());
        let color = if is_selected {
            Color::from_rgb8(0x02, 0x84, 0xC7)
        } else {
            Color::from_rgba8(14, 165, 233, 0.72)
        };
        let width = if is_selected { 2.4 } else { 1.7 };

        let curve = canvas::Path::new(|b| {
            b.move_to(p0);
            b.bezier_curve_to(c1, c2, p3);
        });
        frame.stroke(
            &curve,
            canvas::Stroke::default()
                .with_color(color)
                .with_width(width)
                .with_line_cap(canvas::LineCap::Round),
        );

        // Source anchor circle
        frame.fill(&canvas::Path::circle(p0, 4.0), Color::WHITE);
        frame.stroke(
            &canvas::Path::circle(p0, 4.0),
            canvas::Stroke::default().with_color(color).with_width(1.8),
        );

        // Arrowhead at destination edge
        let arrow = canvas::Path::new(|b| {
            let ax = p3.x - dir * 8.0;
            b.move_to(Point::new(ax, p3.y - 4.5));
            b.line_to(p3);
            b.line_to(Point::new(ax, p3.y + 4.5));
        });
        frame.stroke(
            &arrow,
            canvas::Stroke::default()
                .with_color(color)
                .with_width(2.0)
                .with_line_cap(canvas::LineCap::Round)
                .with_line_join(canvas::LineJoin::Round),
        );

        // Floating midpoint label badge
        if !link.label.is_empty() {
            let mid = Point::new(
                0.125 * p0.x + 0.375 * c1.x + 0.375 * c2.x + 0.125 * p3.x,
                0.125 * p0.y + 0.375 * c1.y + 0.375 * c2.y + 0.125 * p3.y,
            );
            let pill_w = (link.label.chars().count() as f32 * 9.5 + 14.0).clamp(44.0, 140.0);
            let pill_h = 18.0;
            let pill_pos = Point::new(mid.x - pill_w * 0.5, mid.y - pill_h * 0.5);
            frame.fill_rectangle(pill_pos, Size::new(pill_w, pill_h), color);
            frame.fill_text(canvas::Text {
                content: link.label.clone(),
                position: Point::new(pill_pos.x + 6.0, pill_pos.y + 3.0),
                color: Color::WHITE,
                size: Pixels(10.0),
                font: ui_font(),
                ..canvas::Text::default()
            });
        }
    }
}

/// Draw numbered Lanhu-style red PRD requirement pins on the canvas.
pub(super) fn draw_prd_annotations(
    frame: &mut canvas::Frame,
    state: &DesignStudioState,
    ab: Rectangle,
    scale: f32,
) {
    if !state.show_prd_pins || state.doc.annotations.is_empty() {
        return;
    }
    let screens = state.doc.effective_screens();
    let preview_screen = if state.workspace_mode == DesignWorkspaceMode::Preview {
        Some(active_preview_screen(state, &screens))
    } else {
        None
    };

    let pin_bg = Color::from_rgb8(0xEF, 0x44, 0x44);
    for ann in &state.doc.annotations {
        if let Some(ps) = &preview_screen {
            let belongs = ann.screen_id.as_deref() == Some(ps.id.as_str())
                || (ann.screen_id.is_none() && ps.contains_point(ann.x, ann.y));
            if !belongs {
                continue;
            }
        }
        let sp = doc_pt_to_screen([ann.x, ann.y], ab, scale);
        frame.fill(&canvas::Path::circle(Point::new(sp.x + 1.0, sp.y + 2.0), 10.5), Color::from_rgba8(0, 0, 0, 0.24));
        frame.fill(&canvas::Path::circle(sp, 10.5), pin_bg);
        frame.stroke(
            &canvas::Path::circle(sp, 10.5),
            canvas::Stroke::default().with_color(Color::WHITE).with_width(1.6),
        );
        let num_str = ann.number.to_string();
        let x_off = if num_str.len() > 1 { 6.0 } else { 3.5 };
        frame.fill_text(canvas::Text {
            content: num_str,
            position: Point::new(sp.x - x_off, sp.y - 6.0),
            color: Color::WHITE,
            size: Pixels(10.5),
            font: bold_font(),
            ..canvas::Text::default()
        });
    }
}

/// Draw real-time Lanhu redline spacing measurements in `DesignWorkspaceMode::Inspect`.
pub(super) fn draw_inspect_redlines(
    frame: &mut canvas::Frame,
    state: &DesignStudioState,
    ab: Rectangle,
    scale: f32,
) {
    if state.workspace_mode != DesignWorkspaceMode::Inspect {
        return;
    }
    let red = Color::from_rgb8(0xF4, 0x3F, 0x5E);
    let cyan = Color::from_rgb8(0x0E, 0xA5, 0xE9);

    let Some(sel) = state.selected_node() else {
        // Even with nothing selected, outline hovered layer so user sees what they'll inspect
        if let Some(hid) = state.hovered_inspect_id.as_deref()
            && let Some(hov) = state.doc.find_node(hid)
        {
            let hr = doc_rect_to_screen(hov.bounds(), ab, scale);
            frame.stroke(
                &canvas::Path::rectangle(hr.position(), hr.size()),
                canvas::Stroke::default().with_color(cyan).with_width(1.5),
            );
        }
        return;
    };

    let sel_b = sel.bounds();
    let sel_sr = doc_rect_to_screen(sel_b, ab, scale);
    // Highlight selected element in Lanhu rose-red
    frame.stroke(
        &canvas::Path::rectangle(sel_sr.position(), sel_sr.size()),
        canvas::Stroke::default().with_color(red).with_width(1.8),
    );
    let screen = state.doc.screen_for_node(sel);
    let container = screen.bounds();
    let unit = state.handoff_unit;
    // Size pill right below selected element (formatted in active px/rem/rpx/dp unit!)
    let dim_txt = format!(
        "{} × {}",
        unit.format_len(sel_b[2], screen.width),
        unit.format_len(sel_b[3], screen.width)
    );
    let dw = (dim_txt.len() as f32 * 6.4 + 12.0).max(54.0);
    let dp = Point::new(sel_sr.center_x() - dw * 0.5, sel_sr.y + sel_sr.height + 5.0);
    frame.fill_rectangle(dp, Size::new(dw, 17.0), red);
    frame.fill_text(canvas::Text {
        content: dim_txt,
        position: Point::new(dp.x + 6.0, dp.y + 3.0),
        color: Color::WHITE,
        size: Pixels(10.0),
        font: mono_font(),
        ..canvas::Text::default()
    });

    // Optional hovered sibling layer
    let hovered_bounds = state
        .hovered_inspect_id
        .as_deref()
        .filter(|id| *id != sel.id.as_str())
        .and_then(|id| state.doc.find_node(id))
        .map(|hov| {
            let hb = hov.bounds();
            let hr = doc_rect_to_screen(hb, ab, scale);
            frame.fill_rectangle(hr.position(), hr.size(), cyan.scale_alpha(0.08));
            frame.stroke(
                &canvas::Path::rectangle(hr.position(), hr.size()),
                canvas::Stroke::default().with_color(cyan).with_width(1.4),
            );
            hb
        });

    let lines = compute_redlines(sel_b, hovered_bounds, container);

    for seg in &lines {
        if let Some((e0, e1)) = seg.guide_extension {
            let se0 = doc_pt_to_screen(e0, ab, scale);
            let se1 = doc_pt_to_screen(e1, ab, scale);
            frame.stroke(
                &canvas::Path::line(se0, se1),
                canvas::Stroke::default()
                    .with_color(red.scale_alpha(0.42))
                    .with_width(1.0),
            );
        }
        let s0 = doc_pt_to_screen(seg.start, ab, scale);
        let s1 = doc_pt_to_screen(seg.end, ab, scale);
        frame.stroke(
            &canvas::Path::line(s0, s1),
            canvas::Stroke::default().with_color(red).with_width(1.3),
        );
        // Perpendicular end-caps
        let cap = 4.0;
        if seg.horizontal {
            frame.stroke(
                &canvas::Path::line(Point::new(s0.x, s0.y - cap), Point::new(s0.x, s0.y + cap)),
                canvas::Stroke::default().with_color(red).with_width(1.2),
            );
            frame.stroke(
                &canvas::Path::line(Point::new(s1.x, s1.y - cap), Point::new(s1.x, s1.y + cap)),
                canvas::Stroke::default().with_color(red).with_width(1.2),
            );
        } else {
            frame.stroke(
                &canvas::Path::line(Point::new(s0.x - cap, s0.y), Point::new(s0.x + cap, s0.y)),
                canvas::Stroke::default().with_color(red).with_width(1.2),
            );
            frame.stroke(
                &canvas::Path::line(Point::new(s1.x - cap, s1.y), Point::new(s1.x + cap, s1.y)),
                canvas::Stroke::default().with_color(red).with_width(1.2),
            );
        }
        // Distance pill badge (formatted in active px/rem/rpx/dp unit!)
        let label = unit.format_len(seg.distance_px, screen.width);
        let bw = (label.len() as f32 * 6.4 + 10.0).max(32.0);
        let bh = 16.0;
        let mid = Point::new((s0.x + s1.x) * 0.5, (s0.y + s1.y) * 0.5);
        let bp = Point::new(mid.x - bw * 0.5, mid.y - bh * 0.5);
        frame.fill_rectangle(bp, Size::new(bw, bh), red);
        frame.fill_text(canvas::Text {
            content: label,
            position: Point::new(bp.x + 5.0, bp.y + 2.5),
            color: Color::WHITE,
            size: Pixels(9.8),
            font: mono_font(),
            ..canvas::Text::default()
        });
    }
}

/// Draw clickable hotspot overlays in `DesignWorkspaceMode::Preview`.
pub(super) fn draw_preview_hotspots(
    frame: &mut canvas::Frame,
    state: &DesignStudioState,
    ab: Rectangle,
    scale: f32,
) {
    if state.workspace_mode != DesignWorkspaceMode::Preview {
        return;
    }
    let screens = state.doc.effective_screens();
    let active = active_preview_screen(state, &screens);
    let hov_id = state.hovered_inspect_id.as_deref();

    for link in &state.doc.links {
        let Some(node) = state.doc.find_node(&link.source_layer_id) else {
            continue;
        };
        let b = node.bounds();
        if !active.contains_point(b[0] + b[2] * 0.5, b[1] + b[3] * 0.5) {
            continue;
        }
        let is_hovered = hov_id == Some(node.id.as_str());
        if !state.show_preview_hotspots && !is_hovered {
            continue;
        }
        let sr = doc_rect_to_screen(b, ab, scale);
        let c = if is_hovered {
            Color::from_rgb8(0x10, 0xB9, 0x81)
        } else {
            Color::from_rgb8(0x38, 0xBD, 0xF8)
        };
        frame.fill_rectangle(sr.position(), sr.size(), c.scale_alpha(if is_hovered { 0.22 } else { 0.13 }));
        frame.stroke(
            &canvas::Path::rectangle(sr.position(), sr.size()),
            canvas::Stroke::default()
                .with_color(c)
                .with_width(if is_hovered { 2.2 } else { 1.4 }),
        );
    }
}
