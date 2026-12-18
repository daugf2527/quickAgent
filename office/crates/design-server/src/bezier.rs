//! Cubic Bezier geometry, freehand-to-Bezier smoothing (Pencil tool), and SVG path `d` I/O.

use crate::model::BezierPoint;

/// Compute tight-enough bounding box `[x, y, width, height]` including control handles.
pub fn path_bounds(points: &[BezierPoint]) -> [f32; 4] {
    if points.is_empty() {
        return [0.0, 0.0, 1.0, 1.0];
    }
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for pt in points {
        for p in std::iter::once(pt.anchor)
            .chain(pt.handle_in)
            .chain(pt.handle_out)
        {
            min_x = min_x.min(p[0]);
            min_y = min_y.min(p[1]);
            max_x = max_x.max(p[0]);
            max_y = max_y.max(p[1]);
        }
    }
    [
        min_x,
        min_y,
        (max_x - min_x).max(4.0),
        (max_y - min_y).max(4.0),
    ]
}

/// Ramer-Douglas-Peucker simplification + Catmull-Rom to cubic Bezier conversion.
/// Lets freehand pencil strokes become clean, editable Illustrator-style SVG paths.
pub fn smooth_freehand_to_bezier(raw: &[[f32; 2]], tolerance: f32) -> Vec<BezierPoint> {
    if raw.is_empty() {
        return Vec::new();
    }
    if raw.len() == 1 {
        return vec![BezierPoint::corner(raw[0][0], raw[0][1])];
    }
    let simplified = rdp_simplify(raw, tolerance.max(0.5));
    if simplified.len() <= 2 {
        return simplified
            .into_iter()
            .map(|p| BezierPoint::corner(p[0], p[1]))
            .collect();
    }
    let n = simplified.len();
    let tension = 0.25f32;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let cur = simplified[i];
        let prev = if i > 0 { simplified[i - 1] } else { cur };
        let next = if i + 1 < n { simplified[i + 1] } else { cur };
        let tx = (next[0] - prev[0]) * tension;
        let ty = (next[1] - prev[1]) * tension;
        let handle_in = (i > 0).then_some([cur[0] - tx, cur[1] - ty]);
        let handle_out = (i + 1 < n).then_some([cur[0] + tx, cur[1] + ty]);
        out.push(BezierPoint {
            anchor: cur,
            handle_in,
            handle_out,
        });
    }
    out
}

fn rdp_simplify(pts: &[[f32; 2]], eps: f32) -> Vec<[f32; 2]> {
    if pts.len() <= 2 {
        return pts.to_vec();
    }
    let start = pts[0];
    let end = pts[pts.len() - 1];
    let mut max_dist = 0.0f32;
    let mut index = 0usize;
    for (i, &p) in pts.iter().enumerate().skip(1).take(pts.len() - 2) {
        let d = point_segment_distance(p, start, end);
        if d > max_dist {
            max_dist = d;
            index = i;
        }
    }
    if max_dist > eps {
        let mut left = rdp_simplify(&pts[..=index], eps);
        let right = rdp_simplify(&pts[index..], eps);
        left.pop();
        left.extend(right);
        left
    } else {
        vec![start, end]
    }
}

fn point_segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 1e-6 {
        return ((p[0] - a[0]).powi(2) + (p[1] - a[1]).powi(2)).sqrt();
    }
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len_sq).clamp(0.0, 1.0);
    let proj = [a[0] + t * dx, a[1] + t * dy];
    ((p[0] - proj[0]).powi(2) + (p[1] - proj[1]).powi(2)).sqrt()
}

fn fmt_num(v: f32) -> String {
    let rounded = (v * 100.0).round() / 100.0;
    if (rounded - rounded.round()).abs() < 1e-4 {
        format!("{}", rounded.round() as i64)
    } else {
        let s = format!("{rounded:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

/// Format cubic Bezier points into a clean SVG `d="..."` attribute string.
pub fn format_svg_path_d(points: &[BezierPoint], closed: bool) -> String {
    if points.is_empty() {
        return String::new();
    }
    let mut out = format!("M {} {}", fmt_num(points[0].anchor[0]), fmt_num(points[0].anchor[1]));
    let seg_count = if closed { points.len() } else { points.len().saturating_sub(1) };
    for i in 0..seg_count {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        if a.handle_out.is_some() || b.handle_in.is_some() {
            let c1 = a.handle_out.unwrap_or(a.anchor);
            let c2 = b.handle_in.unwrap_or(b.anchor);
            out.push_str(&format!(
                " C {} {}, {} {}, {} {}",
                fmt_num(c1[0]),
                fmt_num(c1[1]),
                fmt_num(c2[0]),
                fmt_num(c2[1]),
                fmt_num(b.anchor[0]),
                fmt_num(b.anchor[1]),
            ));
        } else {
            out.push_str(&format!(
                " L {} {}",
                fmt_num(b.anchor[0]),
                fmt_num(b.anchor[1]),
            ));
        }
    }
    if closed {
        out.push_str(" Z");
    }
    out
}

/// Convert an axis-aligned ellipse into an exact 4-point closed cubic Bezier path
/// (so rotated/skewed SVG `<ellipse>` / `<circle>` transforms with 100% geometric fidelity).
pub fn ellipse_to_bezier(cx: f32, cy: f32, rx: f32, ry: f32) -> Vec<BezierPoint> {
    let kx = rx * 0.552_284_8;
    let ky = ry * 0.552_284_8;
    vec![
        BezierPoint {
            anchor: [cx, cy - ry],
            handle_in: Some([cx - kx, cy - ry]),
            handle_out: Some([cx + kx, cy - ry]),
        },
        BezierPoint {
            anchor: [cx + rx, cy],
            handle_in: Some([cx + rx, cy - ky]),
            handle_out: Some([cx + rx, cy + ky]),
        },
        BezierPoint {
            anchor: [cx, cy + ry],
            handle_in: Some([cx + kx, cy + ry]),
            handle_out: Some([cx - kx, cy + ry]),
        },
        BezierPoint {
            anchor: [cx - rx, cy],
            handle_in: Some([cx - rx, cy + ky]),
            handle_out: Some([cx - rx, cy - ky]),
        },
    ]
}

/// Convert a rectangle (optionally rounded) into a closed cubic Bezier path.
pub fn rounded_rect_to_bezier(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<BezierPoint> {
    let rad = r.min(w * 0.5).min(h * 0.5).max(0.0);
    if rad <= 0.5 {
        return vec![
            BezierPoint::corner(x, y),
            BezierPoint::corner(x + w, y),
            BezierPoint::corner(x + w, y + h),
            BezierPoint::corner(x, y + h),
        ];
    }
    let k = rad * 0.552_284_8;
    let x0 = x;
    let y0 = y;
    let x1 = x + w;
    let y1 = y + h;
    vec![
        BezierPoint { anchor: [x0 + rad, y0], handle_in: Some([x0 + rad - k, y0]), handle_out: None },
        BezierPoint { anchor: [x1 - rad, y0], handle_in: None, handle_out: Some([x1 - rad + k, y0]) },
        BezierPoint { anchor: [x1, y0 + rad], handle_in: Some([x1, y0 + rad - k]), handle_out: None },
        BezierPoint { anchor: [x1, y1 - rad], handle_in: None, handle_out: Some([x1, y1 - rad + k]) },
        BezierPoint { anchor: [x1 - rad, y1], handle_in: Some([x1 - rad + k, y1]), handle_out: None },
        BezierPoint { anchor: [x0 + rad, y1], handle_in: None, handle_out: Some([x0 + rad - k, y1]) },
        BezierPoint { anchor: [x0, y1 - rad], handle_in: Some([x0, y1 - rad + k]), handle_out: None },
        BezierPoint { anchor: [x0, y0 + rad], handle_in: None, handle_out: Some([x0, y0 + rad - k]) },
    ]
}

/// Parse an SVG path `d` string into one or more independent subpaths (splitting cleanly on
/// every `M`/`m` move command so disconnected strokes never bridge together).
pub fn parse_svg_subpaths(d: &str) -> Vec<(Vec<BezierPoint>, bool)> {
    let tokens = tokenize_svg_path(d);
    let mut subpaths: Vec<(Vec<BezierPoint>, bool)> = Vec::new();
    let mut points: Vec<BezierPoint> = Vec::new();
    let mut closed = false;
    let mut cur = [0.0f32, 0.0f32];
    let mut start = [0.0f32, 0.0f32];
    let mut idx = 0usize;
    let mut cmd = '\0';

    let next_num = |tokens: &[PathToken], idx: &mut usize| -> Option<f32> {
        match tokens.get(*idx) {
            Some(PathToken::Num(v)) => {
                *idx += 1;
                Some(*v)
            }
            _ => None,
        }
    };

    let flush = |subpaths: &mut Vec<(Vec<BezierPoint>, bool)>,
                 points: &mut Vec<BezierPoint>,
                 closed: &mut bool| {
        if !points.is_empty() {
            subpaths.push((std::mem::take(points), *closed));
        }
        *closed = false;
    };

    while idx < tokens.len() {
        if let PathToken::Cmd(c) = tokens[idx] {
            cmd = c;
            idx += 1;
        }
        match cmd {
            'M' | 'm' => {
                let Some(x) = next_num(&tokens, &mut idx) else { break };
                let Some(y) = next_num(&tokens, &mut idx) else { break };
                flush(&mut subpaths, &mut points, &mut closed);
                cur = if cmd == 'm' { [cur[0] + x, cur[1] + y] } else { [x, y] };
                start = cur;
                points.push(BezierPoint::corner(cur[0], cur[1]));
                cmd = if cmd == 'm' { 'l' } else { 'L' };
            }
            'L' | 'l' => {
                let Some(x) = next_num(&tokens, &mut idx) else { break };
                let Some(y) = next_num(&tokens, &mut idx) else { break };
                cur = if cmd == 'l' { [cur[0] + x, cur[1] + y] } else { [x, y] };
                points.push(BezierPoint::corner(cur[0], cur[1]));
            }
            'H' | 'h' => {
                let Some(x) = next_num(&tokens, &mut idx) else { break };
                cur[0] = if cmd == 'h' { cur[0] + x } else { x };
                points.push(BezierPoint::corner(cur[0], cur[1]));
            }
            'V' | 'v' => {
                let Some(y) = next_num(&tokens, &mut idx) else { break };
                cur[1] = if cmd == 'v' { cur[1] + y } else { y };
                points.push(BezierPoint::corner(cur[0], cur[1]));
            }
            'C' | 'c' => {
                let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    next_num(&tokens, &mut idx),
                    next_num(&tokens, &mut idx),
                    next_num(&tokens, &mut idx),
                    next_num(&tokens, &mut idx),
                    next_num(&tokens, &mut idx),
                    next_num(&tokens, &mut idx),
                ) else {
                    break;
                };
                let (c1, c2, end) = if cmd == 'c' {
                    ([cur[0] + x1, cur[1] + y1], [cur[0] + x2, cur[1] + y2], [cur[0] + x, cur[1] + y])
                } else {
                    ([x1, y1], [x2, y2], [x, y])
                };
                if let Some(prev) = points.last_mut() {
                    prev.handle_out = Some(c1);
                }
                points.push(BezierPoint {
                    anchor: end,
                    handle_in: Some(c2),
                    handle_out: None,
                });
                cur = end;
            }
            'Q' | 'q' => {
                let (Some(qx), Some(qy), Some(x), Some(y)) = (
                    next_num(&tokens, &mut idx),
                    next_num(&tokens, &mut idx),
                    next_num(&tokens, &mut idx),
                    next_num(&tokens, &mut idx),
                ) else {
                    break;
                };
                let (q, end) = if cmd == 'q' {
                    ([cur[0] + qx, cur[1] + qy], [cur[0] + x, cur[1] + y])
                } else {
                    ([qx, qy], [x, y])
                };
                let c1 = [
                    cur[0] + (2.0 / 3.0) * (q[0] - cur[0]),
                    cur[1] + (2.0 / 3.0) * (q[1] - cur[1]),
                ];
                let c2 = [
                    end[0] + (2.0 / 3.0) * (q[0] - end[0]),
                    end[1] + (2.0 / 3.0) * (q[1] - end[1]),
                ];
                if let Some(prev) = points.last_mut() {
                    prev.handle_out = Some(c1);
                }
                points.push(BezierPoint {
                    anchor: end,
                    handle_in: Some(c2),
                    handle_out: None,
                });
                cur = end;
            }
            'Z' | 'z' => {
                closed = true;
                cur = start;
                if points.len() > 2 {
                    let first = points[0].anchor;
                    let last = points[points.len() - 1];
                    if (last.anchor[0] - first[0]).abs() < 0.05
                        && (last.anchor[1] - first[1]).abs() < 0.05
                    {
                        points[0].handle_in = last.handle_in;
                        points.pop();
                    }
                }
                flush(&mut subpaths, &mut points, &mut closed);
                cmd = '\0';
            }
            _ => {
                idx += 1;
            }
        }
    }
    flush(&mut subpaths, &mut points, &mut closed);
    subpaths
}

/// Parse common SVG path `d` commands (`M/m`, `L/l`, `H/h`, `V/v`, `C/c`, `Q/q`, `Z/z`)
/// into editable cubic `BezierPoint`s + `closed` flag.
pub fn parse_svg_path_d(d: &str) -> (Vec<BezierPoint>, bool) {
    let mut subs = parse_svg_subpaths(d);
    if subs.is_empty() {
        return (Vec::new(), false);
    }
    subs.remove(0)
}

#[derive(Debug)]
enum PathToken {
    Cmd(char),
    Num(f32),
}

fn tokenize_svg_path(d: &str) -> Vec<PathToken> {
    let mut out = Vec::new();
    let bytes = d.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if ch.is_ascii_whitespace() || ch == ',' {
            i += 1;
            continue;
        }
        if ch.is_ascii_alphabetic() {
            out.push(PathToken::Cmd(ch));
            i += 1;
            continue;
        }
        let start = i;
        if matches!(ch, '+' | '-') {
            i += 1;
        }
        let mut seen_dot = false;
        let mut seen_exp = false;
        while i < bytes.len() {
            let c = bytes[i] as char;
            if c.is_ascii_digit() {
                i += 1;
            } else if c == '.' && !seen_dot && !seen_exp {
                seen_dot = true;
                i += 1;
            } else if matches!(c, 'e' | 'E') && !seen_exp {
                seen_exp = true;
                i += 1;
                if i < bytes.len() && matches!(bytes[i] as char, '+' | '-') {
                    i += 1;
                }
            } else {
                break;
            }
        }
        if i > start
            && let Ok(val) = d[start..i].parse::<f32>()
        {
            out.push(PathToken::Num(val));
        } else {
            i += 1;
        }
    }
    out
}

#[inline]
fn lerp2(a: [f32; 2], b: [f32; 2], t: f32) -> [f32; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// Evaluate a cubic Bézier curve `(p0, c1, c2, p3)` at `t ∈ [0, 1]`.
pub fn eval_cubic(p0: [f32; 2], c1: [f32; 2], c2: [f32; 2], p3: [f32; 2], t: f32) -> [f32; 2] {
    let u = 1.0 - t;
    let uu = u * u;
    let tt = t * t;
    let uuu = uu * u;
    let ttt = tt * t;
    let a = 3.0 * uu * t;
    let b = 3.0 * u * tt;
    [
        uuu * p0[0] + a * c1[0] + b * c2[0] + ttt * p3[0],
        uuu * p0[1] + a * c1[1] + b * c2[1] + ttt * p3[1],
    ]
}

fn segment_controls(points: &[BezierPoint], seg_idx: usize, next_idx: usize) -> ([f32; 2], [f32; 2], [f32; 2], [f32; 2]) {
    let a = &points[seg_idx];
    let b = &points[next_idx];
    let p0 = a.anchor;
    let p3 = b.anchor;
    let c1 = a.handle_out.unwrap_or_else(|| lerp2(p0, p3, 1.0 / 3.0));
    let c2 = b.handle_in.unwrap_or_else(|| lerp2(p0, p3, 2.0 / 3.0));
    (p0, c1, c2, p3)
}

/// Find the closest point on any segment of a cubic Bézier path to `query`.
/// Returns `(segment_index, t, closest_point, distance)`.
pub fn closest_point_on_path(
    points: &[BezierPoint],
    closed: bool,
    query: [f32; 2],
) -> Option<(usize, f32, [f32; 2], f32)> {
    let n = points.len();
    if n < 2 {
        return None;
    }
    let seg_count = if closed { n } else { n - 1 };
    let mut best: Option<(usize, f32, [f32; 2], f32)> = None;
    const SAMPLES: usize = 24;

    for seg in 0..seg_count {
        let next = (seg + 1) % n;
        let (p0, c1, c2, p3) = segment_controls(points, seg, next);
        let mut best_t = 0.0f32;
        let mut best_d2 = f32::INFINITY;
        for s in 0..=SAMPLES {
            let t = s as f32 / SAMPLES as f32;
            let pt = eval_cubic(p0, c1, c2, p3, t);
            let d2 = (pt[0] - query[0]).powi(2) + (pt[1] - query[1]).powi(2);
            if d2 < best_d2 {
                best_d2 = d2;
                best_t = t;
            }
        }
        // Refine locally with ternary search around `best_t`.
        let mut lo = (best_t - 1.0 / SAMPLES as f32).max(0.0);
        let mut hi = (best_t + 1.0 / SAMPLES as f32).min(1.0);
        for _ in 0..8 {
            let m1 = lo + (hi - lo) / 3.0;
            let m2 = hi - (hi - lo) / 3.0;
            let p1 = eval_cubic(p0, c1, c2, p3, m1);
            let p2 = eval_cubic(p0, c1, c2, p3, m2);
            let d1 = (p1[0] - query[0]).powi(2) + (p1[1] - query[1]).powi(2);
            let d2 = (p2[0] - query[0]).powi(2) + (p2[1] - query[1]).powi(2);
            if d1 < d2 {
                hi = m2;
            } else {
                lo = m1;
            }
        }
        let mut best_cand = (lo, eval_cubic(p0, c1, c2, p3, lo));
        let mut best_dist = (best_cand.1[0] - query[0]).hypot(best_cand.1[1] - query[1]);
        for cand_t in [(lo + hi) * 0.5, hi] {
            let cand_pt = eval_cubic(p0, c1, c2, p3, cand_t);
            let cand_d = (cand_pt[0] - query[0]).hypot(cand_pt[1] - query[1]);
            if cand_d < best_dist {
                best_dist = cand_d;
                best_cand = (cand_t, cand_pt);
            }
        }
        let (t, pt) = best_cand;
        let dist = best_dist;
        if best.is_none_or(|(_, _, _, bd)| dist < bd) {
            best = Some((seg, t, pt, dist));
        }
    }
    best
}

/// Insert a new anchor on segment `seg_idx` at `t ∈ (0, 1)` using exact De Casteljau
/// subdivision so the rendered curve shape changes by 0.0px. Returns the inserted index.
pub fn insert_point_on_path(
    points: &mut Vec<BezierPoint>,
    closed: bool,
    seg_idx: usize,
    t: f32,
) -> Option<usize> {
    let n = points.len();
    let seg_count = if closed { n } else { n.saturating_sub(1) };
    if n < 2 || seg_idx >= seg_count {
        return None;
    }
    let next_idx = (seg_idx + 1) % n;
    let t = t.clamp(0.02, 0.98);
    let was_straight = points[seg_idx].handle_out.is_none() && points[next_idx].handle_in.is_none();
    let (p0, c1, c2, p3) = segment_controls(points, seg_idx, next_idx);

    let new_pt = if was_straight {
        let mid = lerp2(p0, p3, t);
        BezierPoint::corner(mid[0], mid[1])
    } else {
        let q0 = lerp2(p0, c1, t);
        let q1 = lerp2(c1, c2, t);
        let q2 = lerp2(c2, p3, t);
        let r0 = lerp2(q0, q1, t);
        let r1 = lerp2(q1, q2, t);
        let mid = lerp2(r0, r1, t);
        points[seg_idx].handle_out = Some(q0);
        points[next_idx].handle_in = Some(q2);
        BezierPoint {
            anchor: mid,
            handle_in: Some(r0),
            handle_out: Some(r1),
        }
    };

    let insert_at = seg_idx + 1;
    points.insert(insert_at, new_pt);
    Some(insert_at)
}

/// Delete an anchor from a path (preserving at least 2 points so the path stays valid).
pub fn remove_point_from_path(points: &mut Vec<BezierPoint>, index: usize) -> bool {
    if points.len() <= 2 || index >= points.len() {
        return false;
    }
    points.remove(index);
    true
}

/// Directly bend segment `seg_idx` by dragging the curve point at parameter `t` by `delta`
/// (Illustrator Direct Selection curve-reshape behavior).
pub fn bend_path_segment(
    points: &mut [BezierPoint],
    closed: bool,
    seg_idx: usize,
    t: f32,
    delta: [f32; 2],
) {
    let n = points.len();
    let seg_count = if closed { n } else { n.saturating_sub(1) };
    if n < 2 || seg_idx >= seg_count {
        return;
    }
    let next_idx = (seg_idx + 1) % n;
    let t = t.clamp(0.08, 0.92);
    let (p0, c1, c2, p3) = segment_controls(points, seg_idx, next_idx);

    // Cubic Bernstein weights at `t`: moving C1 by w1*delta and C2 by w2*delta shifts
    // B(t) by exactly `delta` while minimizing control-point movement (least squares).
    let u = 1.0 - t;
    let b1 = 3.0 * u * u * t;
    let b2 = 3.0 * u * t * t;
    let denom = (b1 * b1 + b2 * b2).max(1e-4);
    let w1 = b1 / denom;
    let w2 = b2 / denom;

    let new_c1 = [c1[0] + delta[0] * w1, c1[1] + delta[1] * w1];
    let new_c2 = [c2[0] + delta[0] * w2, c2[1] + delta[1] * w2];
    points[seg_idx].handle_out = Some(new_c1);
    points[next_idx].handle_in = Some(new_c2);
    // Keep unused references untouched; p0/p3 remain fixed anchors.
    let _ = (p0, p3);
}
