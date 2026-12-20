//! Width and ink are independent functions of normalized distance, not input event count.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowShape {
    #[default]
    Leaf,
    LongLeaf,
    Drop,
    OneWay,
    Wave,
}

impl FlowShape {
    pub const ALL: [Self; 5] = [Self::Leaf, Self::LongLeaf, Self::Drop, Self::OneWay, Self::Wave];

    pub fn label(self) -> &'static str {
        match self {
            Self::Leaf => "柳叶",
            Self::LongLeaf => "长柳叶",
            Self::Drop => "水滴",
            Self::OneWay => "单向",
            Self::Wave => "波动",
        }
    }

    pub fn profile(self) -> FlowProfile {
        let (peak, plateau, curve) = match self {
            Self::Leaf => (0.50, 0.08, 1.0),
            Self::LongLeaf => (0.50, 0.30, 1.0),
            Self::Drop => (0.76, 0.04, 1.45),
            Self::OneWay => (0.90, 0.20, 1.0),
            Self::Wave => (0.74, 0.04, 1.0),
        };
        FlowProfile { shape: self, peak, plateau, curve, ink: 0.0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FlowProfile {
    pub shape: FlowShape,
    /// Center and length of the maximum-width span, both as fractions of the path.
    pub peak: f32,
    pub plateau: f32,
    /// Values above one delay growth; the tangent at the plateau stays horizontal.
    pub curve: f32,
    /// Signed ink response: 0 uniform, positive darker at the peak, negative lighter.
    pub ink: f32,
}

impl Default for FlowProfile {
    fn default() -> Self { FlowShape::Leaf.profile() }
}

impl FlowProfile {
    pub fn ramps(self) -> (f32, f32) {
        let half = self.plateau.clamp(0.0, 1.0) * 0.5;
        let peak = self.peak.clamp(half, 1.0 - half);
        ((peak - half).max(0.0), (1.0 - (peak + half)).max(0.0))
    }

    pub fn with_ramps(mut self, rise: f32, fall: f32) -> Self {
        let rise = rise.clamp(0.0, 1.0);
        let fall = fall.clamp(0.0, 1.0 - rise);
        self.plateau = 1.0 - rise - fall;
        self.peak = rise + self.plateau * 0.5;
        self
    }

    pub fn width_at(self, t: f32) -> f32 {
        let (rise, fall) = self.ramps();
        let t = t.clamp(0.0, 1.0);
        let u = if t < rise {
            t / rise
        } else if 1.0 - t < fall {
            (1.0 - t) / fall
        } else {
            return 1.0;
        };
        // Hermite ramp with a pointed tip and a smooth shoulder. For the wave,
        // interpolate a secondary crest and a hollow before the principal peak.
        let ramp = |x: f32| x * (1.0 + x * x * (1.0 - x));
        let smooth = |x: f32| x * x * (3.0 - 2.0 * x);
        let w = if self.shape == FlowShape::Wave && t < rise {
            if u < 0.36 {
                0.72 * ramp(u / 0.36)
            } else if u < 0.62 {
                0.72 - 0.35 * smooth((u - 0.36) / 0.26)
            } else {
                0.37 + 0.63 * smooth((u - 0.62) / 0.38)
            }
        } else {
            ramp(u)
        };
        w.clamp(0.0, 1.0).powf(self.curve.clamp(0.5, 3.0))
    }

    pub fn ink_at_width(self, width: f32) -> f32 {
        let bias = self.ink.clamp(-1.0, 1.0);
        1.0 - bias.abs() * if bias < 0.0 { width } else { 1.0 - width }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BrushPresetId, BrushSettings, Rgba8, TiledBitmap, raster::PressureProfile};

    #[test]
    fn flow_geometry_and_legacy_settings() {
        let f = FlowProfile::default();
        for i in 0..=100 {
            let t = i as f32 / 100.0;
            assert!((f.width_at(t) - f.width_at(1.0 - t)).abs() < 1e-5);
        }
        assert_eq!([f.width_at(0.), f.width_at(0.5), f.width_at(1.)], [0., 1., 0.]);
        assert!((f.width_at(0.3) - 0.75).abs() < 0.01);
        assert_eq!(FlowShape::OneWay.profile().width_at(1.), 1.0);
        assert!(FlowShape::Wave.profile().width_at(0.25) > FlowShape::Wave.profile().width_at(0.45));
        let mut legacy = serde_json::to_value(BrushSettings::default()).unwrap();
        legacy.as_object_mut().unwrap().remove("flow");
        let old: BrushSettings = serde_json::from_value(legacy).unwrap();
        assert_eq!(old, BrushSettings::default());
        assert!(old.taper);
    }

    fn line(brush: &BrushSettings, points: &[[f32; 2]]) -> TiledBitmap {
        let mut bm = TiledBitmap::new();
        bm.stroke_path_with_brush(points, brush, Rgba8::BLACK, false);
        bm
    }

    #[test]
    fn flow_mouse_width_is_distance_based_and_ink_is_independent() {
        let mut b = BrushPresetId::FlowLine.default_settings();
        b.radius = 20.;
        b.opacity = 0.5;
        let pts = [[0., 32.], [400., 32.]];
        let bm = line(&b, &pts);
        assert_eq!(bm, line(&b, &[pts[0], [12., 32.], [13., 32.], [14., 32.], pts[1]]));
        let width = |x| (0..64).filter(|y| bm.alpha_at(x, *y as f32) > 60).count();
        let widths = [4., 40., 80., 120., 160., 200.].map(width);
        assert!(widths.windows(2).all(|v| v[0] < v[1]), "{widths:?}");
        assert!((36..=41).contains(&widths[5]));
        for x in 30..370 {
            assert!((126..=129).contains(&bm.alpha_at(x as f32, 32.)));
        }
        b.flow.ink = -0.8;
        let pale = line(&b, &pts);
        assert!(pale.alpha_at(200., 32.) < pale.alpha_at(40., 32.));
        b.flow.ink = 0.8;
        let dark = line(&b, &pts);
        assert!(dark.alpha_at(200., 32.) > dark.alpha_at(40., 32.));
    }

    #[test]
    fn flow_combines_pressure_turn_and_short_strokes() {
        let mut b = BrushPresetId::FlowLine.default_settings();
        assert!(line(&b, &[[32., 32.], [32.1, 32.]]).alpha_at(32., 32.) > 0);
        assert!(line(&b, &[[32., 32.]]).alpha_at(32., 32.) > 0);
        let pts = [[0., 32.], [400., 32.]];
        b.roundness = 0.2;
        assert_eq!(line(&b, &pts).alpha_at(200., 38.), 0);
        b.turn_deg = 90.;
        assert!(line(&b, &pts).alpha_at(200., 38.) > 0);
        let pressure = PressureProfile::new(vec![[0., 0.5]]).unwrap();
        let mut bm = TiledBitmap::new();
        bm.stroke_path_with_dynamics(&pts, &b, None, Rgba8::BLACK, false, false, Some(&pressure));
        assert_eq!(bm.alpha_at(200., 38.), 0);
        assert!((126..=129).contains(&bm.alpha_at(200., 32.)));
    }
}

