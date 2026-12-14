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

/// Parse common SVG path `d` commands (`M/m`, `L/l`, `H/h`, `V/v`, `C/c`, `Q/q`, `Z/z`)
/// into editable cubic `BezierPoint`s + `closed` flag.
pub fn parse_svg_path_d(d: &str) -> (Vec<BezierPoint>, bool) {
    let tokens = tokenize_svg_path(d);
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

    while idx < tokens.len() {
        if let PathToken::Cmd(c) = tokens[idx] {
            cmd = c;
            idx += 1;
        }
        match cmd {
            'M' | 'm' => {
                let Some(x) = next_num(&tokens, &mut idx) else { break };
                let Some(y) = next_num(&tokens, &mut idx) else { break };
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
                // Exact degree elevation from quadratic to cubic Bezier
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
                // Merge duplicate closing point into first anchor if coincident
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
                cmd = '\0';
            }
            _ => {
                idx += 1;
            }
        }
    }
    (points, closed)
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
