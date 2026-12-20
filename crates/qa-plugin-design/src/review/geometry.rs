//! Ordered landmark geometry in artboard pixels (positive y points down).
use super::{Result, Value, ensure, json};
use std::fmt::Write as _;

pub(super) type Point = [f64; 2];
pub(super) fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
pub(super) fn len(v: Point) -> f64 {
    v[0].hypot(v[1])
}
fn unit(v: Point) -> Point {
    let n = len(v);
    if n < 1e-9 { [0., 0.] } else { [v[0] / n, v[1] / n] }
}
fn along(p: Point, v: Point, t: f64) -> Point {
    [p[0] + t * v[0], p[1] + t * v[1]]
}
pub(super) fn mix(a: Point, b: Point, t: f64) -> Point {
    along(a, sub(b, a), t)
}
fn angle(v: Point) -> f64 {
    v[1].atan2(v[0]).to_degrees()
}
pub(super) fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn turn(a: Point, b: Point) -> f64 {
    cross(a, b).atan2(a[0] * b[0] + a[1] * b[1]).to_degrees()
}

pub(super) fn count(args: &Value, key: &str, default: u64, min: u64, max: u64) -> Result<usize> {
    let n = args.get(key).map_or(default, |v| v.as_u64().unwrap_or(0));
    ensure!(
        (min..=max).contains(&n),
        "{key} must be an integer in {min}..={max}"
    );
    Ok(n as usize)
}
pub(super) fn number(args: &Value, key: &str, default: f64, min: f64, max: f64) -> Result<f64> {
    let n = args.get(key).map_or(default, |v| v.as_f64().unwrap_or(f64::NAN));
    ensure!((min..=max).contains(&n), "{key} must be in {min}..={max}");
    Ok(n)
}
fn points(args: &Value, key: &str) -> Result<Vec<Point>> {
    let raw = &args[key];
    ensure!(
        raw.as_array().is_some_and(|v| (2..=256).contains(&v.len())),
        "{key}: expected 2..256 ordered points"
    );
    let p: Vec<Point> = serde_json::from_value(raw.clone())?;
    ensure!(
        p.iter().flatten().all(|x| x.abs() <= 1_000_000.),
        "coordinates out of range"
    );
    ensure!(
        p.windows(2).all(|s| len(sub(s[1], s[0])) > 1e-6),
        "remove consecutive duplicate points"
    );
    Ok(p)
}

fn landmarks(p: &[Point]) -> Value {
    let base = len(sub(p[1], p[0]));
    let segments: Vec<_> = p
        .windows(2)
        .map(|s| {
            let v = sub(s[1], s[0]);
            json!({"delta":v,"length_px":len(v),"angle_deg":angle(v),"ratio_to_first":len(v)/base})
        })
        .collect();
    let angles: Vec<_> = p
        .windows(3)
        .map(|s| turn(sub(s[0], s[1]), sub(s[2], s[1])).abs())
        .collect();
    json!({"segments":segments,"interior_angles_deg":angles,"span_px":len(sub(p[p.len()-1],p[0]))})
}

fn contour(p: &[Point]) -> Value {
    let mut distance = 0.;
    let mut nodes = vec![];
    for (i, &q) in p.iter().enumerate() {
        let prev = sub(q, p[i.saturating_sub(1)]);
        let next = sub(p[(i + 1).min(p.len() - 1)], q);
        distance += len(prev);
        let tangent = along(unit(prev), unit(next), 1.);
        let direction = (len(tangent) > 1e-9).then(|| angle(tangent));
        let mut node = json!({"point":q,"arc_px":distance,"tangent_deg":direction});
        if i > 0 && i + 1 < p.len() {
            let chord = len(sub(p[i + 1], p[i - 1]));
            node["turn_deg"] = json!(turn(prev, next));
            // Signed inverse circumradius; a cusp with coincident neighbours has no radius.
            node["curvature_per_px"] =
                json!((chord > 1e-9).then(|| 2. * cross(unit(prev), unit(next)) / chord));
        }
        nodes.push(node);
    }
    json!({"length_px":distance,"nodes":nodes})
}

fn fit(p: &[Point], args: &Value) -> Result<Value> {
    let steps = count(args, "steps", (255 / (p.len() - 1)).min(8) as u64, 1, 32)?;
    ensure!(
        (p.len() - 1) * steps <= 255,
        "reduce points or steps (maximum 255 intervals)"
    );
    let strength = number(args, "smoothness", 1., 0., 1.)? / 3.;
    let mut directions = Vec::with_capacity(p.len());
    for (i, &q) in p.iter().enumerate() {
        let prev = unit(sub(q, p[i.saturating_sub(1)]));
        let next = unit(sub(p[(i + 1).min(p.len() - 1)], q));
        let key = if i == 0 {
            Some("start_deg")
        } else if i + 1 == p.len() {
            Some("end_deg")
        } else {
            None
        };
        let v = if let Some(k) = key.filter(|k| args.get(*k).is_some()) {
            let theta = number(args, k, 0., -360., 360.)?.to_radians();
            [theta.cos(), theta.sin()]
        } else {
            unit(along(prev, next, 1.))
        };
        directions.push(v);
    }
    let mut d = format!("M {} {}", p[0][0], p[0][1]);
    let mut samples = vec![p[0]];
    for (i, s) in p.windows(2).enumerate() {
        let (a, b) = (s[0], s[1]);
        let arm = len(sub(b, a)) * strength;
        let c = along(a, directions[i], arm);
        let e = along(b, directions[i + 1], -arm);
        write!(
            &mut d,
            " C {:.6} {:.6} {:.6} {:.6} {} {}",
            c[0], c[1], e[0], e[1], b[0], b[1]
        )?;
        for j in 1..steps {
            let t = j as f64 / steps as f64;
            let mid = mix(c, e, t);
            samples.push(mix(mix(mix(a, c, t), mid, t), mix(mid, mix(e, b, t), t), t));
        }
        samples.push(b);
    }
    Ok(json!({"d":d,"points":samples,"segments":p.len()-1}))
}

// Traverse both curves at equal relative arc length, independent of point density.
fn resample(p: &[Point], n: usize) -> Vec<Point> {
    let mut arc = vec![0.];
    for s in p.windows(2) {
        arc.push(arc.last().unwrap() + len(sub(s[1], s[0])));
    }
    let mut end = 1;
    (0..n)
        .map(|i| {
            let t = arc[p.len() - 1] * (i as f64 / (n - 1) as f64);
            while end + 1 < p.len() && arc[end] < t {
                end += 1;
            }
            mix(p[end - 1], p[end], (t - arc[end - 1]) / (arc[end] - arc[end - 1]))
        })
        .collect()
}
fn compare(args: &Value) -> Result<Value> {
    let n = count(args, "samples", 32, 2, 256)?;
    let a = resample(&points(args, "reference_points")?, n);
    let mut b = resample(&points(args, "canvas_points")?, n);
    let cost = |i: usize, j: usize| len(sub(a[0], b[i])) + len(sub(a[n - 1], b[j]));
    let reversed = cost(n - 1, 0) < cost(0, n - 1);
    if reversed {
        b.reverse();
    }
    let mut sum = 0.;
    let mut squared = 0.;
    let mut max = 0.;
    let mut worst = 0;
    let mut offsets = Vec::with_capacity(n);
    for i in 0..n {
        let v = sub(a[i], b[i]);
        let dist = len(v);
        if dist > max {
            max = dist;
            worst = i;
        }
        sum += dist;
        squared += dist * dist;
        let tangent = |p: &[Point]| sub(p[(i + 1).min(n - 1)], p[i.saturating_sub(1)]);
        let (ta, tb) = (tangent(&a), tangent(&b));
        let correction = (len(ta) > 1e-9 && len(tb) > 1e-9).then(|| turn(tb, ta));
        offsets.push(
            json!({"fraction":i as f64/(n-1) as f64,"canvas":b[i],"reference":a[i],
            "move_px":v,"distance_px":dist,"rotate_deg":correction}),
        );
    }
    Ok(
        json!({"mean_px":sum/n as f64,"rms_px":(squared/n as f64).sqrt(),"max_px":max,
        "worst":offsets[worst],"canvas_reversed":reversed,"offsets":offsets}),
    )
}

pub(super) fn run(name: &str, args: &Value) -> Result<Value> {
    if name == "design__compare_contour" {
        return compare(args);
    }
    let p = points(args, "points")?;
    match name {
        "design__measure_landmarks" => Ok(landmarks(&p)),
        "design__measure_contour" => Ok(contour(&p)),
        "design__fit_curve" => fit(&p, args),
        _ => anyhow::bail!("unknown geometry tool"),
    }
}
