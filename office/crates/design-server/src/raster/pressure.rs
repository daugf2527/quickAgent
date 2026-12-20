//! Stroke sampling shared by procedural brushes, imported tips and coverage brushes.
use anyhow::{Result, ensure};

/// Piecewise-linear pressure over normalized path length, independent of point density.
#[derive(Debug, Clone)]
pub struct PressureProfile(Vec<[f64; 2]>);

/// Absolute, unwrapped nib angles in degrees, keyed by normalized arc length.
/// Linear interpolation preserves the requested direction (e.g. 80 -> 100 crosses 90).
#[derive(Debug, Clone)]
pub struct AngleProfile(Vec<[f64; 2]>);

impl AngleProfile {
    pub fn new(keys: Vec<[f64; 2]>) -> Result<Self> {
        ensure!(!keys.is_empty(), "angle_profile cannot be empty");
        for (i, &[t, deg]) in keys.iter().enumerate() {
            ensure!((0.0..=1.0).contains(&t) && (-360.0..=360.0).contains(&deg),
                "angle_profile[{i}]: position must be in 0..=1 and angle in -360..=360 degrees");
            ensure!(i == 0 || keys[i - 1][0] < t, "angle_profile positions must strictly increase");
        }
        Ok(Self(keys))
    }

    pub(super) fn at(&self, t: f64) -> f32 {
        interpolate(&self.0, t)
    }
}

fn interpolate(keys: &[[f64; 2]], t: f64) -> f32 {
    let i = keys.partition_point(|k| k[0] < t);
    if i == 0 {
        return keys[0][1] as f32;
    }
    let [x, a] = keys[i - 1];
    let Some(&[y, b]) = keys.get(i) else { return a as f32 };
    (a + (b - a) * ((t - x) / (y - x))) as f32
}

fn distance(a: [f32; 2], b: [f32; 2]) -> f64 {
    (b[0] as f64 - a[0] as f64).hypot(b[1] as f64 - a[1] as f64)
}

impl PressureProfile {
    /// Outside the specified interval hold the nearest endpoint pressure.
    pub fn new(keys: Vec<[f64; 2]>) -> Result<Self> {
        ensure!(!keys.is_empty(), "pressure_profile cannot be empty");
        for (i, &[t, p]) in keys.iter().enumerate() {
            ensure!((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&p),
                "pressure_profile[{i}]: position and pressure must be in 0..=1");
            ensure!(i == 0 || keys[i - 1][0] < t, "pressure_profile positions must strictly increase");
        }
        Ok(Self(keys))
    }

    pub fn from_points(points: &[[f32; 2]], pressures: &[f64]) -> Result<Self> {
        ensure!(points.len() == pressures.len(), "expected one pressure per point");
        let mut keys: Vec<[f64; 2]> = Vec::with_capacity(points.len());
        let mut length = 0.0;
        for (i, &p) in pressures.iter().enumerate() {
            ensure!((0.0..=1.0).contains(&p), "points[{i}] pressure must be in 0..=1");
            if i > 0 {
                length += distance(points[i - 1], points[i]);
            }
            // Repeated samples at rest update pressure without depositing extra ink.
            if let Some(last) = keys.last_mut() && last[0] == length {
                last[1] = p;
            } else {
                keys.push([length, p]);
            }
        }
        if length > 0.0 {
            for key in &mut keys {
                key[0] /= length;
            }
        }
        Self::new(keys)
    }

    fn at(&self, t: f64) -> f32 {
        interpolate(&self.0, t)
    }
}

#[derive(Clone, Copy)]
pub(super) struct StrokePath<'a> {
    pub points: &'a [[f32; 2]],
    pub pressure: Option<&'a PressureProfile>,
}

pub(super) struct Dab {
    pub center: [f32; 2],
    pub progress: f32,
    pub pressure: f32,
    pub angle: f32,
    pub segment_length: f32,
}

impl StrokePath<'_> {
    pub fn sample(self, offset: [f32; 2], spacing: f32, wash: bool, emit: impl FnMut(Dab)) {
        self.sample_inner(offset, spacing, wash, false, None, None, emit);
    }

    pub fn sample_nib(self, offset: [f32; 2], spacing: f32, turning: bool,
                      angles: Option<&AngleProfile>, flow: Option<crate::flow::FlowProfile>, emit: impl FnMut(Dab)) {
        self.sample_inner(offset, spacing, false, turning, angles, flow, emit);
    }

    fn sample_inner(self, offset: [f32; 2], spacing: f32, wash: bool, turning: bool,
                    angles: Option<&AngleProfile>, flow: Option<crate::flow::FlowProfile>, mut emit: impl FnMut(Dab)) {
        let local = |[x, y]: [f32; 2]| [x - offset[0], y - offset[1]];
        let Some(&first) = self.points.first() else { return };
        if self.points.len() == 1 {
            emit(Dab { center: local(first), progress: 0.0, pressure: self.pressure.map_or(1.0, |p| p.at(0.0)),
                angle: 0.0, segment_length: 0.0 });
            return;
        }
        if self.pressure.is_some() || turning || flow.is_some() {
            let pressure_at = |t| self.pressure.map_or(1.0, |p| p.at(t));
            let keys = self.pressure.map_or(&[][..], |p| p.0.as_slice());
            // Carry spacing across vertices. A dense cluster of input samples must not
            // darken the line. Narrow tips need closer stamps to stay continuous.
            let total: f64 = self.points.windows(2).map(|w| distance(w[0], w[1])).sum();
            if total == 0.0 {
                emit(Dab { center: local(first), progress: 0.0, pressure: pressure_at(0.0),
                    angle: 0.0, segment_length: 0.0 });
                return;
            }
            let mut walked = 0.0;
            let mut next = 0.0;
            let mut knot = 1;
            for w in self.points.windows(2) {
                let len = distance(w[0], w[1]);
                if len == 0.0 { continue; }
                let end = walked + len;
                let [x, y] = local(w[0]);
                let dx = w[1][0] - w[0][0];
                let dy = w[1][1] - w[0][1];
                let angle = dy.atan2(dx);
                while next <= end {
                    let t = next / total;
                    let pressure = pressure_at(t);
                    let f = ((next - walked) / len) as f32;
                    emit(Dab { center: [x + dx * f, y + dy * f], progress: t as f32,
                        pressure, angle, segment_length: len as f32 });
                    if next == total { return; }
                    let width = flow.map_or(1.0, |f| f.width_at(t as f32));
                    let step = (spacing * pressure * width).max(0.75) as f64;
                    let mut target = (next + step).min(total);
                    // Keep a brief peak or lift even when it lies between two stamps.
                    // Do not stamp every input vertex: that would darken dense samples.
                    while let Some(&[pos, p]) = keys.get(knot) {
                        let at = pos * total;
                        if at >= target {
                            break;
                        }
                        let i = knot;
                        knot += 1;
                        if at <= next || i == 0 || i + 1 == keys.len() {
                            continue;
                        }
                        let before = keys[i - 1][1];
                        let after = keys[i + 1][1];
                        if (before < p && p >= after) || (before > p && p <= after) {
                            target = at;
                            break;
                        }
                    }
                    // Don't jump over a brief nib turn between two regular samples.
                    if let Some(angles) = angles {
                        let i = angles.0.partition_point(|k| k[0] * total <= next);
                        if let Some(&[pos, _]) = angles.0.get(i) {
                            target = target.min(pos * total);
                        }
                    }
                    // Never miss a narrow peak, even on a subpixel mouse flick.
                    if let Some(profile) = flow {
                        let peak = f64::from(profile.peak) * total;
                        if peak > next {
                            target = target.min(peak);
                        }
                    }
                    if target <= next {
                        return;
                    }
                    next = target;
                }
                walked = end;
            }
            return;
        }
        // Preserve the original per-segment grid, including repeated wash vertices.
        let length = |a: [f32; 2], b: [f32; 2]| ((b[0]-a[0]).powi(2) + (b[1]-a[1]).powi(2)).sqrt();
        let total: f32 = self.points.windows(2).map(|w| length(w[0], w[1])).sum();
        let mut walked = 0.0;
        for (idx, w) in self.points.windows(2).enumerate() {
            let a = local(w[0]);
            let b = local(w[1]);
            let len = length(a, b);
            let steps = ((len / spacing).ceil() as usize).max(1);
            let dx = b[0] - a[0];
            let dy = b[1] - a[1];
            let angle = dy.atan2(dx);
            for i in usize::from(idx != 0 && !wash)..=steps {
                let f = i as f32 / steps as f32;
                let progress = if total > 1e-3 { ((walked + len * f) / total).clamp(0.0, 1.0) } else { 0.5 };
                emit(Dab { center: [a[0]+dx*f, a[1]+dy*f], progress, pressure: 1.0, angle, segment_length: len });
            }
            walked += len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nib_turn_arc_length_width_and_compatibility() {
        use crate::{BrushPresetId, Rgba8, TiledBitmap};
        let mut brush = BrushPresetId::CharcoalPencil.default_settings();
        brush.angle_deg = 0.0;
        brush.roundness = 0.2;
        brush.radius = 16.0;
        brush.taper = false;
        brush.scatter = 0.0;
        brush.spacing = 0.1;
        let mut saved = serde_json::to_value(brush).unwrap();
        saved.as_object_mut().unwrap().remove("turn_deg");
        let legacy: crate::BrushSettings = serde_json::from_value(saved).unwrap();
        assert_eq!(legacy.turn_deg, 0.0);
        let line = [[24., 40.], [424., 40.]];
        let draw = |points: &[[f32; 2]], b: &crate::BrushSettings, profile: Option<&AngleProfile>| {
            let mut out = TiledBitmap::default();
            out.stroke_path_with_profiles(points, b, None, Rgba8::BLACK, false, false, None, profile);
            out
        };
        let fixed = draw(&line, &legacy, None);
        assert_eq!(fixed.alpha_at(224., 50.), 0);
        brush.turn_deg = 90.0;
        let turned = draw(&line, &brush, None);
        assert_eq!(turned.alpha_at(40., 50.), 0);
        assert!(turned.alpha_at(224., 50.) > 0);
        assert_eq!(turned.alpha_at(408., 50.), 0);
        assert!((24..424).all(|x| turned.alpha_at(x as f32, 40.) > 0));
        let profile = AngleProfile::new(vec![[0., 0.], [0.25, 90.], [0.5, 0.]]).unwrap();
        let dense = [[24., 40.], [26., 40.], [33., 40.], [33., 40.], [424., 40.]];
        let keyed = draw(&dense, &brush, Some(&profile));
        assert!(keyed.alpha_at(124., 51.) > 0);
        assert_eq!(keyed.alpha_at(224., 51.), 0);
        assert_eq!(keyed.alpha_at(394., 51.), 0);
        let mut dot = TiledBitmap::default();
        let upright = AngleProfile::new(vec![[0.5, 90.]]).unwrap();
        dot.stroke_path_with_profiles(&line[..1], &brush, None, Rgba8::BLACK, false, false, None, Some(&upright));
        assert!(dot.alpha_at(24., 50.) > 0);
    }

    #[test]
    fn nib_turn_validation_and_interpolation() {
        for keys in [vec![], vec![[0.5, 0.], [0.5, 20.]], vec![[1.1, 0.]],
                     vec![[0., f64::NAN]], vec![[0., 361.]]] {
            assert!(AngleProfile::new(keys).is_err());
        }
        let curve = AngleProfile::new(vec![[0.25, 80.], [0.75, 100.]]).unwrap();
        assert_eq!([curve.at(0.), curve.at(0.5), curve.at(1.)], [80., 90., 100.]);
    }

    use crate::{BrushPresetId, Rgba8, TiledBitmap};

    #[test]
    fn pressure_uses_distance_and_validates_knots() {
        let p = PressureProfile::from_points(
            &[[0., 0.], [3., 0.], [3., 0.], [3., 9.]], &[0., 0.2, 1., 0.],
        ).unwrap();
        assert_eq!(p.at(0.25), 1.0);
        assert_eq!(p.at(0.625), 0.5);
        assert!(PressureProfile::new(vec![[0.5, 0.], [0.5, 1.]]).is_err());
        assert!(PressureProfile::new(vec![[0.0, f64::NAN]]).is_err());
        assert!(PressureProfile::from_points(&[[0., 0.]], &[1.1]).is_err());
    }

    fn paint(points: &[[f32; 2]], pressure: &PressureProfile, preset: BrushPresetId) -> TiledBitmap {
        let mut bm = TiledBitmap::new();
        let mut brush = preset.default_settings();
        brush.radius = 12.;
        brush.taper = false;
        bm.stroke_path_with_dynamics(points, &brush, None, Rgba8::rgb(0, 0, 0), false, false, Some(pressure));
        bm
    }

    #[test]
    fn pressure_changes_width_and_flow_and_lifts_cleanly() {
        let pts = [[0., 32.], [200., 32.]];
        let profile = PressureProfile::new(vec![[0., 0.2], [0.25, 0.2], [0.5, 1.], [0.75, 0.], [1., 0.]]).unwrap();
        let bm = paint(&pts, &profile, BrushPresetId::InkPen);
        assert_eq!(bm.alpha_at(20., 38.), 0);
        assert!(bm.alpha_at(100., 38.) > 200);
        assert!(bm.alpha_at(20., 32.) > 0 && bm.alpha_at(20., 32.) < bm.alpha_at(100., 32.));
        assert_eq!(bm.alpha_at(180., 32.), 0);
        let more = [[0., 32.], [10., 32.], [10., 32.], [110., 32.], [200., 32.]];
        assert_eq!(bm, paint(&more, &profile, BrushPresetId::InkPen));
    }

    #[test]
    fn dots_and_coverage_brushes_respect_zero_and_full_pressure() {
        let none = PressureProfile::new(vec![[0., 0.]]).unwrap();
        let full = PressureProfile::new(vec![[0., 1.]]).unwrap();
        for preset in [BrushPresetId::Watercolor, BrushPresetId::CrossHatch, BrushPresetId::InkPen] {
            let pts = [[16., 16.]];
            assert!(paint(&pts, &none, preset).tiles.is_empty());
            assert!(!paint(&pts, &full, preset).tiles.is_empty());
        }
    }

    #[test]
    fn pressure_peak_survives_a_subpixel_stroke() {
        let profile = PressureProfile::new(vec![[0., 0.], [0.5, 1.], [1., 0.]]).unwrap();
        let bm = paint(&[[32., 32.], [32.5, 32.]], &profile, BrushPresetId::InkPen);
        assert!(bm.alpha_at(32., 32.) > 200);
    }

    #[test]
    fn pressure_applies_to_imported_tips_and_erasers() {
        use crate::brush_pack::{BrushTipMask, ImportedBrush};
        let mut brush = BrushPresetId::InkPen.default_settings();
        brush.radius = 10.;
        let pack = ImportedBrush {
            id: "test".into(), name: String::new(), pack_name: String::new(), source_kind: String::new(),
            settings: brush, is_smudge: false, is_eraser: false, is_watercolor: false,
            tips: vec![BrushTipMask { width: 2, height: 2, alpha: vec![255; 4] }], paper_texture: None,
        };
        let mut bm = TiledBitmap::new();
        let low = PressureProfile::new(vec![[0., 0.25]]).unwrap();
        let pts = [[16., 16.]];
        let ink = Rgba8::rgb(0, 0, 0);
        bm.stroke_path_with_dynamics(&pts, &brush, Some(&pack), ink, false, false, Some(&low));
        let alpha = bm.alpha_at(16., 16.);
        assert!((60..=65).contains(&alpha));
        assert_eq!(bm.alpha_at(21., 16.), 0);
        bm.stroke_path_with_dynamics(&pts, &brush, None, ink, true, false, Some(&low));
        assert!(bm.alpha_at(16., 16.) < alpha && bm.alpha_at(16., 16.) > 0);
    }
}
