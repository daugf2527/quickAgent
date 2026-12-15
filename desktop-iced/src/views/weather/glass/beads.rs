//! Each instance bounds a pair of merging droplets or one corner rivulet.
//! The timeline is independent of layout: wrapping text never respawns beads.
use crate::weather::WetGlass;

pub(super) const LIMIT: usize = 40;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Bead {
    // Main center, horizontal radius and vertical stretch.
    pub shape: [f32; 4],
    // Small bead relative to center, its radius, and the wet trail length.
    pub companion: [f32; 4],
}

fn ease(x: f32) -> f32 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn pair(x: f32, radius: f32, age: f32, side: f32, moisture: f32) -> Bead {
    let join = ease((age - 0.39) / 0.25);
    let transfer = ease((join - 0.58) / 0.42);
    let grow = 0.55 + 0.45 * ease(age / 0.52);
    let shrink = 1.0 - ease((age - 0.85) / 0.15);
    let r = radius * (moisture * ease(age / 0.14) * shrink).sqrt();
    let small = r * 0.54 * ease(age / 0.36);
    // Transfer the satellite's projected area to the main cap as their neck closes.
    let main = ((r * grow).powi(2) + small * small * transfer).sqrt();
    let distance = side * radius * (2.58 - 2.22 * join);
    Bead {
        shape: [
            x + side * join * 0.55,
            2.2 + radius * 0.61,
            main,
            0.84 + 0.12 * join,
        ],
        companion: [
            distance,
            -0.34 * radius,
            small * (1.0 - transfer).sqrt(),
            0.0,
        ],
    }
}

fn corner(w: f32, h: f32, right: bool, age: f32, moisture: f32) -> Bead {
    // Follow the 16px rounded rim until surface tension gives way to gravity.
    let angle = std::f32::consts::FRAC_PI_2 * ease((age - 0.24) / 0.22);
    let fall = ease((age - 0.45) / 0.47);
    let inset = 16.0 - 10.8 * angle.sin();
    let y = 16.0 - 10.8 * angle.cos() + (h - 32.0) * fall;
    let size = 4.3 * (moisture * ease(age / 0.27) * (1.0 - ease((age - 0.82) / 0.18))).sqrt();
    let trail = (y - 16.0).clamp(0.0, 36.0) * (1.0 - ease((age - 0.90) / 0.10));
    Bead {
        shape: [
            if right { w - inset } else { inset },
            y,
            size,
            1.0 + 0.85 * (fall * std::f32::consts::PI).sin(),
        ],
        companion: [0.0, 0.0, 0.0, trail],
    }
}

pub(super) fn layout(w: f32, h: f32, glass: &WetGlass) -> Vec<Bead> {
    if w < 96.0 || h < 40.0 || glass.moisture <= 0.0 {
        return vec![];
    }
    let count = (((w - 48.0) / 36.0) as usize).clamp(1, LIMIT - 2);
    let pitch = (w - 48.0) / count as f32;
    let mut drops = Vec::with_capacity(count + 2);
    for i in 0..count {
        let seed = (i + 1) as f32;
        let jitter = (seed * 0.754_878).fract() - 0.5;
        let x = 24.0 + (i as f32 + 0.5 + jitter * 0.78) * pitch;
        let radius = 1.70 + 3.35 * (seed * 0.414_214).fract().powi(2);
        let period = 10.0 + (i * 7 % 11) as f32;
        let age = (glass.seconds / period + seed * 0.569_84).fract();
        let side = if jitter < 0.0 { 1.0 } else { -1.0 };
        let mut drop = pair(x, radius, age, side, glass.moisture);
        // Vary contact height within the rim, leaving a clear text inset.
        let lift = (seed * 0.319_77).fract() * 3.4 - 1.35;
        drop.shape[1] = (drop.shape[1] + lift).clamp(radius + 0.2, 10.9 - radius);
        drops.push(drop);
    }
    for (right, period, offset) in [(false, 19.0, 0.18), (true, 15.0, 0.64)] {
        let age = (glass.seconds / period + offset).fract();
        drops.push(corner(w, h, right, age, glass.moisture));
    }
    drops
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beads_coalesce_and_conserve_area() {
        let a = pair(32.0, 4.0, 0.52, 1.0, 1.0);
        let b = pair(32.0, 4.0, 0.69, 1.0, 1.0);
        assert!(a.companion[2] > 0.0 && b.companion[2] == 0.0);
        assert!((a.shape[2].powi(2) + a.companion[2].powi(2) - b.shape[2].powi(2)).abs() < 0.001);
    }

    #[test]
    fn corners_slide_and_leave_a_finite_trail() {
        let start = corner(720., 120., true, 0.24, 1.);
        let later = corner(720., 120., true, 0.7, 1.);
        assert!(later.shape[0] > start.shape[0] && later.shape[1] > start.shape[1]);
        assert!(later.companion[3] > 0. && later.companion[3] <= 36.);
        let glass = WetGlass {
            seconds: 3.0,
            moisture: 1.0,
        };
        for w in [96., 340., 720., 2048.] {
            let beads = layout(w, 120., &glass);
            assert!(beads.len() <= LIMIT);
            for bead in beads {
                let [x, y, r, stretch] = bead.shape;
                assert!(y + r * stretch < 12. || x.min(w - x) + r < 12.);
            }
        }
    }
}
