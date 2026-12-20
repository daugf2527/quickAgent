//! Dimensionless comparisons over confirmed landmarks. No document or image access.
use super::geometry::{Point, cross, len, sub};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

type Named<T> = BTreeMap<String, T>;
const EPS: f64 = 1e-9;

fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.trim() == s && s.chars().count() <= 64 && !s.chars().any(char::is_control)
}
fn check_points(points: &Named<Point>) -> Result<()> {
    ensure!(
        (1..=256).contains(&points.len()),
        "expected 1..256 named landmarks"
    );
    for (k, p) in points {
        ensure!(
            valid_name(k) && p.iter().all(|v| v.abs() <= 1e6),
            "invalid landmark {k}"
        );
    }
    Ok(())
}
fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

// A negative space is identified by its ordered boundary, not by guessing which pixels are blank.
fn intersects(a: Point, b: Point, c: Point, d: Point) -> bool {
    if (0..2).any(|i| a[i].min(b[i]) > c[i].max(d[i]) || c[i].min(d[i]) > a[i].max(b[i])) {
        return false;
    }
    let straddles = |a, b, c, d| {
        let axis = sub(b, a);
        cross(axis, sub(c, a)) * cross(axis, sub(d, a)) <= 0.
    };
    straddles(a, b, c, d) && straddles(c, d, a, b)
}
fn area(p: &[Point]) -> Result<f64> {
    let n = p.len();
    let mut sum = 0.;
    for i in 0..n {
        let (a, b, c) = (p[i], p[(i + 1) % n], p[(i + 2) % n]);
        let (u, v) = (sub(b, a), sub(c, b));
        ensure!(
            len(u) > EPS && (cross(u, v) != 0. || dot(u, v) > 0.),
            "repeated vertex or backtracking edge"
        );
        for j in i + 2..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            ensure!(
                !intersects(a, b, p[j], p[(j + 1) % n]),
                "polygon crosses or touches itself"
            );
        }
        sum += cross(sub(a, p[0]), sub(b, p[0]));
    }
    ensure!(sum.abs() > EPS, "degenerate polygon");
    Ok(sum.abs() / 2.)
}

#[derive(Deserialize)]
struct Plan {
    #[serde(default)]
    measurements: Named<[String; 2]>,
    #[serde(default)]
    areas: Named<Vec<String>>,
    ratios: Named<[String; 2]>,
    #[serde(default)]
    levels: Named<u8>,
}
struct Reading {
    values: Named<f64>,
    ratios: Named<f64>,
}
impl Plan {
    fn evaluate(&self, marks: &Named<Point>) -> Result<Reading> {
        check_points(marks)?;
        ensure!(
            self.measurements.len() <= 128
                && self.areas.len() <= 32
                && (1..=128).contains(&self.ratios.len()),
            "invalid number of measurements, areas or ratios"
        );
        ensure!(
            self.levels
                .iter()
                .all(|(k, l)| self.ratios.contains_key(k) && (1..=5).contains(l)),
            "unknown ratio or invalid level"
        );
        let get = |k: &String| {
            marks
                .get(k)
                .copied()
                .with_context(|| format!("missing landmark {k}"))
        };
        let mut values = Named::new();
        for (key, [a, b]) in &self.measurements {
            ensure!(valid_name(key), "invalid measurement name");
            values.insert(key.clone(), len(sub(get(a)?, get(b)?)));
        }
        for (key, ring) in &self.areas {
            ensure!(
                valid_name(key) && !values.contains_key(key),
                "ambiguous area name {key}"
            );
            ensure!(
                (3..=128).contains(&ring.len()),
                "{key}: expected 3..128 polygon vertices"
            );
            let pts = ring.iter().map(get).collect::<Result<Vec<_>>>()?;
            values.insert(
                key.clone(),
                area(&pts).with_context(|| format!("invalid area {key}"))?,
            );
        }
        let mut ratios = Named::new();
        for (key, [a, b]) in &self.ratios {
            ensure!(valid_name(key), "invalid ratio name");
            let x = values
                .get(a)
                .with_context(|| format!("unknown measurement {a}"))?;
            let y = values
                .get(b)
                .with_context(|| format!("unknown measurement {b}"))?;
            ensure!(
                self.areas.contains_key(a) == self.areas.contains_key(b),
                "{key}: cannot mix area with length"
            );
            ensure!(*y > EPS, "{key}: zero denominator {b}");
            ratios.insert(key.clone(), x / y);
        }
        Ok(Reading { values, ratios })
    }
    fn compare(&self, reference: Reading, canvas: Reading) -> Value {
        let mut order: Vec<_> = self.ratios.keys().collect();
        let mut differences = json!({});
        for (k, [a, b]) in &self.ratios {
            let (r, c) = (reference.ratios[k], canvas.ratios[k]);
            // The correction is conditional: keep the canvas denominator fixed.
            let target = r * canvas.values[b];
            differences[k] = json!({"reference":r,"canvas":c,"delta":c-r,
                "relative_percent":(r>EPS).then(||100.*(c-r)/r),
                "numerator":a,"fixed":b,"unit":if self.areas.contains_key(a){"px2"}else{"px"},
                "target_numerator":target,"adjust_by":target-canvas.values[a]});
        }
        let level = |k: &String| self.levels.get(k).copied().unwrap_or(5);
        let score = |k: &String| {
            let (a, b) = (reference.ratios[k], canvas.ratios[k]);
            (a - b).abs() / a.max(b).max(EPS)
        };
        order.sort_by(|a, b| {
            level(a)
                .cmp(&level(b))
                .then_with(|| score(b).total_cmp(&score(a)))
        });
        json!({"differences":differences,"review_order":order,"reference_ratios":reference.ratios,"canvas_ratios":canvas.ratios})
    }
}

// The y-axis in normalized space points to the left of the directed baseline
// as seen on screen: for a left-to-right baseline positive y points up.
struct Frame {
    origin: Point,
    axis: Point,
    width: f64,
}
impl Frame {
    fn new([origin, end]: [Point; 2]) -> Result<Self> {
        let axis = sub(end, origin);
        let width = len(axis);
        ensure!(
            width > 1e-6 && [origin, end].iter().flatten().all(|v| v.abs() <= 1e6),
            "invalid or coincident anchors"
        );
        Ok(Self { origin, axis, width })
    }
    fn local(&self, p: Point) -> Point {
        let v = sub(p, self.origin);
        let scale = self.width * self.width;
        [dot(self.axis, v) / scale, -cross(self.axis, v) / scale]
    }
    fn canvas(&self, [u, v]: Point) -> Point {
        let [x, y] = self.axis;
        [self.origin[0] + u * x + v * y, self.origin[1] + u * y - v * x]
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Transform {
    mode: String,
    anchors: [Point; 2],
    target_anchors: Option<[Point; 2]>,
    points: Vec<Point>,
    #[serde(default)]
    lengths: Named<f64>,
}
fn transform(mut t: Transform) -> Result<Value> {
    ensure!(
        (1..=256).contains(&t.points.len()) && t.points.iter().flatten().all(|x| x.abs() <= 1e6),
        "invalid points"
    );
    let from = Frame::new(t.anchors)?;
    let to = t.target_anchors.map(Frame::new).transpose()?;
    let scale = match (t.mode.as_str(), to.as_ref()) {
        ("to_local", None) => 1. / from.width,
        ("to_canvas", None) => from.width,
        ("retarget", Some(dst)) => dst.width / from.width,
        _ => anyhow::bail!("target_anchors required only for retarget"),
    };
    for point in &mut t.points {
        *point = match &to {
            Some(dst) => dst.canvas(from.local(*point)),
            None if t.mode == "to_local" => from.local(*point),
            None => from.canvas(*point),
        };
        ensure!(
            point.iter().all(|v| v.abs() <= 1e6),
            "transformed point out of range"
        );
    }
    ensure!(t.lengths.len() <= 64, "too many lengths");
    for (name, v) in &mut t.lengths {
        ensure!(
            valid_name(name) && (0.0..=1e6).contains(v) && *v * scale <= 1e6,
            "invalid length {name}"
        );
        *v *= scale;
    }
    Ok(json!({"points":t.points,"lengths":t.lengths,"scale":scale,"baseline_px":from.width}))
}

pub(super) fn run(name: &str, args: &Value) -> Result<Value> {
    if name == "design__transform_proportions" {
        return transform(serde_json::from_value(args.clone())?);
    }
    let plan: Plan = serde_json::from_value(args.clone())?;
    let read = |key: &str| -> Result<Reading> {
        let marks = serde_json::from_value(args[key].clone()).with_context(|| format!("invalid {key}"))?;
        plan.evaluate(&marks)
            .with_context(|| format!("invalid {key} proportions"))
    };
    if name == "design__compare_proportions" {
        return Ok(plan.compare(read("reference_landmarks")?, read("canvas_landmarks")?));
    }
    let result = read("landmarks")?;
    let mut lengths = json!({});
    let mut areas = json!({});
    for (name, value) in result.values {
        let dest = if plan.areas.contains_key(&name) {
            &mut areas
        } else {
            &mut lengths
        };
        dest[name] = json!(value);
    }
    Ok(json!({"lengths_px":lengths,"areas_px2":areas,"ratios":result.ratios,"levels":plan.levels}))
}

// Optional caller-supplied reference descriptors are search tags, never trial evidence.
pub(super) fn features(args: &Value) -> Result<Option<Named<f64>>> {
    let Some(v) = args.get("proportions") else {
        return Ok(None);
    };
    let features: Named<f64> = serde_json::from_value(v.clone())?;
    ensure!(
        (1..=128).contains(&features.len()) && features.iter().all(|(name, x)| valid_name(name) && *x >= 0.),
        "invalid proportion labels"
    );
    Ok(Some(features))
}

pub(super) fn distance(query: &Named<f64>, case: &Value) -> Option<f64> {
    let mut total = 0.;
    for (name, &wanted) in query {
        let saved = case["proportions"][name].as_f64().filter(|x| *x >= 0.)?;
        let largest = saved.max(wanted);
        if largest > 0. {
            total += (wanted - saved).abs() / largest;
        }
    }
    Some(total / query.len() as f64)
}
