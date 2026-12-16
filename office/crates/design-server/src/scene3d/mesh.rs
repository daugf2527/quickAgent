//! 3D mesh structures, universal primitives, Wavefront `.obj` loader,
//! sculpted 3D Asaro Planar Head bust, and 3D procedural branching trees.

use super::math::{Mat4, Vec3};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::f32::consts::{PI, TAU};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Face3D {
    /// CCW outward-facing vertex indices (triangles or quads/polygons).
    pub indices: Vec<u32>,
    pub material: usize,
    pub flat_shade: bool,
    pub part: String,
}

/// Oriented 3D foliage cluster dab used by procedural trees & bushes.
/// Projected through the real 3D camera and lit by the real 3D sun so watercolor /
/// painterly leaf clusters inherit exact depth ordering and volumetric illumination.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct LeafDab3D {
    pub pos: Vec3,
    /// Outward volumetric normal on its canopy lobe (for 3D key/fill/rim illumination).
    pub normal: Vec3,
    /// World-space dab radius.
    pub radius: f32,
    /// Vertical canopy elevation `0..1` (0 = lower underside, 1 = sunlit crown tip).
    pub crown_t: f32,
    pub material: usize,
    pub seed: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Mesh3D {
    pub vertices: Vec<Vec3>,
    pub faces: Vec<Face3D>,
    pub foliage: Vec<LeafDab3D>,
}

impl Mesh3D {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn append(&mut self, mut other: Mesh3D) {
        let base = self.vertices.len() as u32;
        self.vertices.append(&mut other.vertices);
        for mut f in other.faces {
            for idx in &mut f.indices {
                *idx += base;
            }
            self.faces.push(f);
        }
        self.foliage.append(&mut other.foliage);
    }

    pub fn transform(&mut self, m: &Mat4) {
        for v in &mut self.vertices {
            *v = m.transform_point(*v);
        }
        for dab in &mut self.foliage {
            dab.pos = m.transform_point(dab.pos);
            dab.normal = m.transform_dir(dab.normal).normalize();
            // Scale radius by approximate uniform linear scale of matrix X axis.
            let sx = Vec3::new(m.m[0], m.m[1], m.m[2]).len();
            let sy = Vec3::new(m.m[4], m.m[5], m.m[6]).len();
            let sz = Vec3::new(m.m[8], m.m[9], m.m[10]).len();
            let avg_s = ((sx + sy + sz) / 3.0).max(0.05);
            dab.radius *= avg_s;
        }
    }

    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        if self.vertices.is_empty() && self.foliage.is_empty() {
            return None;
        }
        let mut mn = Vec3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
        let mut mx = Vec3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
        for &v in &self.vertices {
            mn = mn.min(v);
            mx = mx.max(v);
        }
        for d in &self.foliage {
            let r = Vec3::new(d.radius, d.radius, d.radius);
            mn = mn.min(d.pos - r);
            mx = mx.max(d.pos + r);
        }
        Some((mn, mx))
    }

    fn push_quad(&mut self, a: u32, b: u32, c: u32, d: u32, material: usize, flat: bool, part: &str) {
        self.faces.push(Face3D {
            indices: vec![a, b, c, d],
            material,
            flat_shade: flat,
            part: part.to_owned(),
        });
    }

    fn push_tri(&mut self, a: u32, b: u32, c: u32, material: usize, flat: bool, part: &str) {
        self.faces.push(Face3D {
            indices: vec![a, b, c],
            material,
            flat_shade: flat,
            part: part.to_owned(),
        });
    }
}

/// Centered axis-aligned 3D box (`width × height × depth`).
pub fn box_mesh(sx: f32, sy: f32, sz: f32, material: usize) -> Mesh3D {
    let hx = sx.abs() * 0.5;
    let hy = sy.abs() * 0.5;
    let hz = sz.abs() * 0.5;
    let mut m = Mesh3D::new();
    m.vertices = vec![
        Vec3::new(-hx, -hy, hz),  // 0 front-bl
        Vec3::new(hx, -hy, hz),   // 1 front-br
        Vec3::new(hx, hy, hz),    // 2 front-tr
        Vec3::new(-hx, hy, hz),   // 3 front-tl
        Vec3::new(-hx, -hy, -hz), // 4 back-bl
        Vec3::new(hx, -hy, -hz),  // 5 back-br
        Vec3::new(hx, hy, -hz),   // 6 back-tr
        Vec3::new(-hx, hy, -hz),  // 7 back-tl
    ];
    m.push_quad(0, 1, 2, 3, material, true, "box_front");
    m.push_quad(5, 4, 7, 6, material, true, "box_back");
    m.push_quad(4, 0, 3, 7, material, true, "box_left");
    m.push_quad(1, 5, 6, 2, material, true, "box_right");
    m.push_quad(3, 2, 6, 7, material, true, "box_top");
    m.push_quad(4, 5, 1, 0, material, true, "box_bottom");
    m
}

/// UV sphere centered at origin.
pub fn sphere_mesh(radius: f32, segs: usize, rings: usize, flat: bool, material: usize) -> Mesh3D {
    let r = radius.abs().max(0.01);
    let segs = segs.clamp(6, 64);
    let rings = rings.clamp(4, 48);
    let mut m = Mesh3D::new();
    let top_idx = 0u32;
    m.vertices.push(Vec3::new(0.0, r, 0.0));
    for iy in 1..rings {
        let phi = PI * (iy as f32 / rings as f32);
        let y = r * phi.cos();
        let rr = r * phi.sin();
        for ix in 0..segs {
            let theta = TAU * (ix as f32 / segs as f32);
            m.vertices.push(Vec3::new(rr * theta.sin(), y, rr * theta.cos()));
        }
    }
    let bot_idx = m.vertices.len() as u32;
    m.vertices.push(Vec3::new(0.0, -r, 0.0));

    let ring_v = |iy: usize, ix: usize| -> u32 { 1 + ((iy - 1) * segs + (ix % segs)) as u32 };
    for ix in 0..segs {
        m.push_tri(top_idx, ring_v(1, ix), ring_v(1, ix + 1), material, flat, "sphere");
    }
    for iy in 1..(rings - 1) {
        for ix in 0..segs {
            m.push_quad(
                ring_v(iy, ix),
                ring_v(iy + 1, ix),
                ring_v(iy + 1, ix + 1),
                ring_v(iy, ix + 1),
                material,
                flat,
                "sphere",
            );
        }
    }
    for ix in 0..segs {
        m.push_tri(
            ring_v(rings - 1, ix),
            bot_idx,
            ring_v(rings - 1, ix + 1),
            material,
            flat,
            "sphere",
        );
    }
    m
}

/// Vertical cylinder (or frustum) centered vertically (`y ∈ [-height/2, +height/2]`).
pub fn cylinder_mesh(
    r_bot: f32,
    r_top: f32,
    height: f32,
    segs: usize,
    flat: bool,
    material: usize,
) -> Mesh3D {
    let segs = segs.clamp(5, 64);
    let hy = height.abs().max(0.01) * 0.5;
    let rb = r_bot.max(0.0);
    let rt = r_top.max(0.0);
    let mut m = Mesh3D::new();
    let top_center = 0u32;
    m.vertices.push(Vec3::new(0.0, hy, 0.0));
    let bot_center = 1u32;
    m.vertices.push(Vec3::new(0.0, -hy, 0.0));
    let top_start = 2u32;
    for i in 0..segs {
        let a = TAU * (i as f32 / segs as f32);
        m.vertices.push(Vec3::new(rt * a.sin(), hy, rt * a.cos()));
    }
    let bot_start = top_start + segs as u32;
    for i in 0..segs {
        let a = TAU * (i as f32 / segs as f32);
        m.vertices.push(Vec3::new(rb * a.sin(), -hy, rb * a.cos()));
    }
    for i in 0..segs {
        let n = (i + 1) % segs;
        let t0 = top_start + i as u32;
        let t1 = top_start + n as u32;
        let b0 = bot_start + i as u32;
        let b1 = bot_start + n as u32;
        m.push_quad(t0, b0, b1, t1, material, flat, "cylinder_side");
        if rt > 1e-4 {
            m.push_tri(top_center, t0, t1, material, true, "cylinder_top");
        }
        if rb > 1e-4 {
            m.push_tri(bot_center, b1, b0, material, true, "cylinder_bottom");
        }
    }
    m
}

pub fn cone_mesh(radius: f32, height: f32, segs: usize, flat: bool, material: usize) -> Mesh3D {
    cylinder_mesh(radius.max(0.01), 0.002, height, segs, flat, material)
}

pub fn torus_mesh(
    major_r: f32,
    minor_r: f32,
    segs: usize,
    tube_segs: usize,
    flat: bool,
    material: usize,
) -> Mesh3D {
    let segs = segs.clamp(8, 64);
    let tube = tube_segs.clamp(6, 36);
    let mr = major_r.abs().max(0.05);
    let nr = minor_r.abs().max(0.01);
    let mut m = Mesh3D::new();
    for i in 0..segs {
        let u = TAU * (i as f32 / segs as f32);
        let (su, cu) = u.sin_cos();
        for j in 0..tube {
            let v = TAU * (j as f32 / tube as f32);
            let (sv, cv) = v.sin_cos();
            let rr = mr + nr * cv;
            m.vertices.push(Vec3::new(rr * su, nr * sv, rr * cu));
        }
    }
    let idx = |i: usize, j: usize| -> u32 { ((i % segs) * tube + (j % tube)) as u32 };
    for i in 0..segs {
        for j in 0..tube {
            m.push_quad(
                idx(i, j),
                idx(i, j + 1),
                idx(i + 1, j + 1),
                idx(i + 1, j),
                material,
                flat,
                "torus",
            );
        }
    }
    m
}

/// Surface of revolution around the Y axis (`profile` = pairs `[radius, y]` ordered top-to-bottom).
/// Ideal for apples, pears, vases, bottles, classical pedestals, and columns!
pub fn lathe_mesh(profile: &[[f32; 2]], segs: usize, flat: bool, material: usize) -> Mesh3D {
    let mut m = Mesh3D::new();
    if profile.len() < 2 {
        return m;
    }
    let segs = segs.clamp(6, 64);
    // Ensure top-to-bottom ordering for consistent outward CCW winding.
    let mut prof = profile.to_vec();
    if prof.first().unwrap()[1] < prof.last().unwrap()[1] {
        prof.reverse();
    }
    let rows = prof.len();
    for &[r, y] in &prof {
        let rr = r.max(0.001);
        for ix in 0..segs {
            let a = TAU * (ix as f32 / segs as f32);
            m.vertices.push(Vec3::new(rr * a.sin(), y, rr * a.cos()));
        }
    }
    let v = |r: usize, c: usize| -> u32 { (r * segs + (c % segs)) as u32 };
    for r in 0..(rows - 1) {
        for c in 0..segs {
            m.push_quad(
                v(r, c),
                v(r + 1, c),
                v(r + 1, c + 1),
                v(r, c + 1),
                material,
                flat,
                "lathe",
            );
        }
    }
    // Cap top and bottom if open.
    let top_y = prof[0][1];
    if prof[0][0] > 0.005 {
        let tc = m.vertices.len() as u32;
        m.vertices.push(Vec3::new(0.0, top_y, 0.0));
        for c in 0..segs {
            m.push_tri(tc, v(0, c), v(0, c + 1), material, true, "lathe_top");
        }
    }
    let bot_y = prof[rows - 1][1];
    if prof[rows - 1][0] > 0.005 {
        let bc = m.vertices.len() as u32;
        m.vertices.push(Vec3::new(0.0, bot_y, 0.0));
        for c in 0..segs {
            m.push_tri(bc, v(rows - 1, c + 1), v(rows - 1, c), material, true, "lathe_bottom");
        }
    }
    m
}

/// Extrude a 2D polygon in the XY plane along Z (`z ∈ [-depth/2, +depth/2]`).
pub fn extrude_polygon_mesh(points: &[[f32; 2]], depth: f32, material: usize) -> Mesh3D {
    let mut m = Mesh3D::new();
    if points.len() < 3 {
        return m;
    }
    // Ensure CCW in XY plane so front face (+Z) points outward.
    let mut area = 0.0f32;
    for i in 0..points.len() {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        area += a[0] * b[1] - b[0] * a[1];
    }
    let mut pts = points.to_vec();
    if area < 0.0 {
        pts.reverse();
    }
    let n = pts.len();
    let hz = depth.abs().max(0.01) * 0.5;
    for &[x, y] in &pts {
        m.vertices.push(Vec3::new(x, y, hz));
    }
    for &[x, y] in &pts {
        m.vertices.push(Vec3::new(x, y, -hz));
    }
    // Front (+Z) & Back (-Z) fan caps around centroid.
    let mut cx = 0.0f32;
    let mut cy = 0.0f32;
    for &[x, y] in &pts {
        cx += x;
        cy += y;
    }
    cx /= n as f32;
    cy /= n as f32;
    let fc = m.vertices.len() as u32;
    m.vertices.push(Vec3::new(cx, cy, hz));
    let bc = m.vertices.len() as u32;
    m.vertices.push(Vec3::new(cx, cy, -hz));
    for i in 0..n {
        let j = (i + 1) % n;
        let f0 = i as u32;
        let f1 = j as u32;
        let b0 = (n + i) as u32;
        let b1 = (n + j) as u32;
        m.push_tri(fc, f0, f1, material, true, "extrude_front");
        m.push_tri(bc, b1, b0, material, true, "extrude_back");
        m.push_quad(f0, b0, b1, f1, material, true, "extrude_side");
    }
    m
}

/// Parse a standard Wavefront `.obj` mesh (`v` + `f`, supporting quads, ngons, negative indices).
pub fn load_obj_str(obj_text: &str, flat: bool, material: usize) -> Result<Mesh3D> {
    let mut m = Mesh3D::new();
    let mut cur_part = "obj".to_owned();
    for raw in obj_text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(tag) = parts.next() else {
            continue;
        };
        match tag {
            "o" | "g" => {
                if let Some(name) = parts.next() {
                    cur_part = name.to_owned();
                }
            }
            "v" => {
                let x: f32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let y: f32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let z: f32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                m.vertices.push(Vec3::new(x, y, z));
            }
            "f" => {
                let n_verts = m.vertices.len() as isize;
                let mut indices = Vec::new();
                for tok in parts {
                    let v_str = tok.split('/').next().unwrap_or("");
                    if let Ok(raw_i) = v_str.parse::<isize>() {
                        let resolved = if raw_i < 0 {
                            n_verts + raw_i
                        } else {
                            raw_i - 1
                        };
                        if resolved >= 0 && resolved < n_verts {
                            indices.push(resolved as u32);
                        }
                    }
                }
                if indices.len() >= 3 {
                    m.faces.push(Face3D {
                        indices,
                        material,
                        flat_shade: flat,
                        part: cur_part.clone(),
                    });
                }
            }
            _ => {}
        }
    }
    ensure!(
        !m.vertices.is_empty() && !m.faces.is_empty(),
        "OBJ mesh contains no valid vertices or faces"
    );
    Ok(m)
}

#[inline]
fn gauss(x: f32, mu: f32, sigma: f32) -> f32 {
    let d = (x - mu) / sigma;
    (-0.5 * d * d).exp()
}

/// Classic academy **3D Asaro Planar Plaster Head Bust** (`+Y` up, `+Z` facing forward).
///
/// Water-tight faceted anatomical quad mesh featuring:
/// - Cranial dome & crisp flat temporal side-plane cuts (`太阳穴分面`)
/// - Forehead frontal plane, glabella keystone & protruding superciliary brow ridge (`眉弓`)
/// - Deep recessed orbital eye sockets (`眼窝凹面`) + subtle eyeball mounds
/// - Sculpted 3D nasal bridge, side walls, nasal tip & sharp septum underside (`鼻梁三面`)
/// - Cheekbone / zygomatic lateral plane break (`颧骨转折棱`) & buccal hollow
/// - Mouth barrel, downward-facing upper lip, upward-facing lower lip & square chin box (`下巴方体`)
/// - Sculpted ears, slightly forward-tilted neck cylinder, and classical plaster bust plinth
pub fn asaro_planar_head_mesh(material: usize) -> Mesh3D {
    let mut m = Mesh3D::new();

    // 1. Sculpted Head Shell: 28 azimuth columns × 24 vertical rings (watertight quad mesh).
    let segs = 28usize;
    let rings = 24usize;
    let top_idx = 0u32;
    m.vertices.push(Vec3::new(0.0, 0.74, -0.05));

    for iy in 1..rings {
        let t = iy as f32 / rings as f32; // 0 = crown top, 1 = chin/neck junction
        let phi = t * PI;
        let sin_p = phi.sin();
        let cos_p = phi.cos();
        // Base vertical height `y ∈ [-0.62, 0.74]`.
        let y_base = 0.06 + 0.68 * cos_p;

        for ix in 0..segs {
            // Azimuth `u ∈ [0, 2π)`: 0 = front center (+Z), π/2 = subject's left (+X), π = back (-Z).
            let u = TAU * (ix as f32 / segs as f32);
            let su = u.sin();
            let cu = u.cos();
            let abs_su = su.abs();
            // Signed azimuth from front center in radians `[-π, π]`.
            let u_front = if u <= PI { u } else { u - TAU };
            let au = u_front.abs();

            // Base cranium ellipsoid (wider at upper parietal, deeper at back occiput).
            let mut rx = 0.56;
            let mut rz = if cu >= 0.0 { 0.57 } else { 0.67 };

            // Slight posterior shift of upper skull so face sits forward over neck.
            let z_center = if y_base > 0.05 { -0.04 } else { -0.01 };

            // Lower half narrows along jawline from zygomatic arch to square chin box.
            if y_base < 0.05 {
                let jaw_t = ((0.05 - y_base) / 0.67).clamp(0.0, 1.0);
                // Narrow aggressively in front, preserve jaw corner (`gonion`) near |u| ~ 1.15 rad.
                let front_narrow = 1.0 - 0.56 * jaw_t.powf(1.35) * cu.max(0.0).powf(0.45);
                let side_narrow = 1.0 - 0.34 * jaw_t.powf(1.55);
                rx *= front_narrow.min(side_narrow);
                // Back of lower skull curves inward sharply to meet occipital base/neck.
                if cu < -0.15 {
                    let back_t = ((-cu - 0.15) / 0.85).clamp(0.0, 1.0);
                    rz *= 1.0 - 0.42 * jaw_t.powf(0.85) * back_t;
                }
            }

            let mut x = rx * sin_p * su;
            let mut y = y_base;
            let mut z = z_center + rz * sin_p * cu;

            // Flatten the classic Asaro temporal side planes (creates iconic brow-to-temple corner).
            if y > -0.18 && y < 0.52 && abs_su > 0.68 {
                let flat_lim = 0.51 - ((0.20 - y).max(0.0) * 0.14);
                let blend = ((abs_su - 0.68) / 0.25).clamp(0.0, 1.0)
                    * gauss(y, 0.22, 0.32);
                let target_x = x.signum() * x.abs().min(flat_lim);
                x = x + (target_x - x) * blend * 0.85;
            }

            // Sculpted facial planes on front hemisphere (`cu > 0`).
            if cu > 0.05 {
                let front_mask = ((cu - 0.05) / 0.35).clamp(0.0, 1.0);

                // Forehead front plane: gently planarized & slight frontal bossing.
                let forehead = gauss(y, 0.42, 0.14) * gauss(au, 0.0, 0.62);
                z += 0.025 * forehead * front_mask;

                // Superciliary brow ridge & glabella keystone (protruding ridge over sockets!).
                let brow_y = 0.235 - 0.03 * (au / 0.7).min(1.0);
                let brow = gauss(y, brow_y, 0.055) * gauss(au, 0.24, 0.36);
                let glabella = gauss(y, 0.22, 0.05) * gauss(au, 0.0, 0.14);
                z += (0.068 * brow + 0.045 * glabella) * front_mask;

                // Deep recessed orbital eye sockets (Asaro Head's #1 dark planar cue!).
                let eye_socket = gauss(y, 0.125, 0.068) * gauss(au, 0.36, 0.18);
                z -= 0.105 * eye_socket * front_mask;
                // Subtle eyeball / eyelid plane inside the orbital cavity.
                let eyeball = gauss(y, 0.115, 0.036) * gauss(au, 0.35, 0.10);
                z += 0.042 * eyeball * front_mask;

                // Zygomatic cheekbone prominence (crisp lateral plane break!).
                let zygoma = gauss(y, -0.02, 0.085) * gauss(au, 0.62, 0.24);
                z += 0.055 * zygoma * front_mask;
                x += x.signum() * 0.035 * zygoma;

                // Hollowed buccal cheek plane beneath cheekbone.
                let cheek_hollow = gauss(y, -0.22, 0.10) * gauss(au, 0.62, 0.22);
                z -= 0.038 * cheek_hollow * front_mask;

                // Mouth barrel (orbicularis oris cylinder).
                let mouth_barrel = gauss(y, -0.27, 0.11) * gauss(au, 0.0, 0.36);
                z += 0.062 * mouth_barrel * front_mask;

                // Upper lip plane (protrudes at philtrum ridge then cuts inward into mouth slit).
                let upper_lip = gauss(y, -0.23, 0.032) * gauss(au, 0.0, 0.24);
                let mouth_slit = gauss(y, -0.285, 0.020) * gauss(au, 0.0, 0.26);
                let lower_lip = gauss(y, -0.33, 0.030) * gauss(au, 0.0, 0.22);
                let mentolabial = gauss(y, -0.405, 0.032) * gauss(au, 0.0, 0.24);
                z += (0.034 * upper_lip - 0.042 * mouth_slit + 0.042 * lower_lip - 0.052 * mentolabial)
                    * front_mask;

                // Square sculptural chin box (`下巴方体`).
                let chin = gauss(y, -0.50, 0.068) * gauss(au, 0.0, 0.26);
                z += 0.072 * chin * front_mask;
                y -= 0.025 * chin * front_mask;
            }

            // Jaw corner (`gonion`) crisp architectural angle at back-bottom of mandible.
            let jaw_angle = gauss(y, -0.32, 0.09) * gauss(au, 1.32, 0.20);
            x += x.signum() * 0.042 * jaw_angle;

            m.vertices.push(Vec3::new(x, y, z));
        }
    }

    let bot_idx = m.vertices.len() as u32;
    m.vertices.push(Vec3::new(0.0, -0.60, 0.08));

    let hv = |iy: usize, ix: usize| -> u32 { 1 + ((iy - 1) * segs + (ix % segs)) as u32 };
    for ix in 0..segs {
        m.push_tri(top_idx, hv(1, ix), hv(1, ix + 1), material, true, "cranium");
    }
    for iy in 1..(rings - 1) {
        let part = if iy < 6 {
            "forehead"
        } else if iy < 11 {
            "brow_and_orbit"
        } else if iy < 16 {
            "cheek_and_mouth"
        } else {
            "jaw_and_chin"
        };
        for ix in 0..segs {
            m.push_quad(
                hv(iy, ix),
                hv(iy + 1, ix),
                hv(iy + 1, ix + 1),
                hv(iy, ix + 1),
                material,
                true,
                part,
            );
        }
    }
    for ix in 0..segs {
        m.push_tri(
            hv(rings - 1, ix),
            bot_idx,
            hv(rings - 1, ix + 1),
            material,
            true,
            "jaw_underside",
        );
    }

    // 2. Sculpted 3D Nose Prism (distinct flat top bridge, left/right side walls, tip & septum underside!).
    let nb = m.vertices.len() as u32;
    let nose_verts = [
        // Root / Nasion (top, embedded slightly into glabella for clean watertight intersection)
        Vec3::new(-0.042, 0.185, 0.45), // 0 root-L
        Vec3::new(0.042, 0.185, 0.45),  // 1 root-R
        Vec3::new(-0.085, 0.165, 0.41), // 2 side-top-L
        Vec3::new(0.085, 0.165, 0.41),  // 3 side-top-R
        // Mid bridge
        Vec3::new(-0.048, 0.035, 0.605), // 4 mid-L
        Vec3::new(0.048, 0.035, 0.605),  // 5 mid-R
        Vec3::new(-0.115, 0.015, 0.475), // 6 mid-base-L
        Vec3::new(0.115, 0.015, 0.475),  // 7 mid-base-R
        // Nasal tip & nostril wings
        Vec3::new(-0.046, -0.095, 0.695), // 8 tip-L
        Vec3::new(0.046, -0.095, 0.695),  // 9 tip-R
        Vec3::new(-0.145, -0.115, 0.535), // 10 wing-L
        Vec3::new(0.145, -0.115, 0.535),  // 11 wing-R
        // Subnasale (septum base meeting upper lip)
        Vec3::new(-0.045, -0.155, 0.545), // 12 sub-L
        Vec3::new(0.045, -0.155, 0.545),  // 13 sub-R
    ];
    m.vertices.extend_from_slice(&nose_verts);
    // Bridge top planes
    m.push_quad(nb + 0, nb + 4, nb + 5, nb + 1, material, true, "nose_bridge");
    m.push_quad(nb + 4, nb + 8, nb + 9, nb + 5, material, true, "nose_bridge");
    // Left side walls (-X)
    m.push_quad(nb + 2, nb + 6, nb + 4, nb + 0, material, true, "nose_side_l");
    m.push_quad(nb + 6, nb + 10, nb + 8, nb + 4, material, true, "nose_side_l");
    // Right side walls (+X)
    m.push_quad(nb + 1, nb + 5, nb + 7, nb + 3, material, true, "nose_side_r");
    m.push_quad(nb + 5, nb + 9, nb + 11, nb + 7, material, true, "nose_side_r");
    // Underside septum & nostril planes (downward-facing -> catches crisp shadow!)
    m.push_quad(nb + 8, nb + 12, nb + 13, nb + 9, material, true, "nose_underside");
    m.push_tri(nb + 8, nb + 10, nb + 12, material, true, "nose_underside");
    m.push_tri(nb + 9, nb + 13, nb + 11, material, true, "nose_underside");

    // 3. Sculpted Planar Ears tucked naturally onto temporal sides (`y ∈ [-0.14, 0.14]`, `z ≈ -0.09`).
    for &side in &[-1.0f32, 1.0f32] {
        let mut ear = cylinder_mesh(0.055, 0.072, 0.24, 6, true, material);
        ear.transform(&Mat4::from_trs(
            Vec3::new(side * 0.50, -0.01, -0.09),
            [12.0, side * -22.0, side * -12.0],
            Vec3::new(0.65, 1.0, 1.15),
        ));
        m.append(ear);
    }

    // 4. Forward-leaning Neck Cylinder (`y ∈ [-1.04, -0.44]`).
    let mut neck = cylinder_mesh(0.285, 0.245, 0.62, 14, true, material);
    neck.transform(&Mat4::from_trs(
        Vec3::new(0.0, -0.74, -0.08),
        [8.0, 0.0, 0.0],
        Vec3::ONE,
    ));
    m.append(neck);

    // 5. Classical Faceted Plaster Bust Shoulders & Pedestal Plinth (`y ∈ [-1.36, -0.96]`).
    let mut shoulders = cylinder_mesh(0.56, 0.44, 0.28, 10, true, material);
    shoulders.transform(&Mat4::from_trs(
        Vec3::new(0.0, -1.10, -0.06),
        [0.0, 18.0, 0.0],
        Vec3::new(1.18, 1.0, 0.68),
    ));
    m.append(shoulders);

    let mut plinth = cylinder_mesh(0.36, 0.30, 0.18, 8, true, material);
    plinth.transform(&Mat4::from_trs(
        Vec3::new(0.0, -1.30, -0.06),
        [0.0, 22.5, 0.0],
        Vec3::new(1.05, 1.0, 0.78),
    ));
    m.append(plinth);

    m
}

#[derive(Debug, Clone)]
pub struct Tree3DParams {
    pub height: f32,
    pub crown_spread: f32,
    pub trunk_radius: f32,
    pub lean_x: f32,
    pub foliage_density: usize,
    pub seed: u32,
    pub trunk_material: usize,
    pub foliage_material: usize,
}

impl Default for Tree3DParams {
    fn default() -> Self {
        Self {
            height: 3.4,
            crown_spread: 1.05,
            trunk_radius: 0.058,
            lean_x: 0.0,
            foliage_density: 420,
            seed: 42,
            trunk_material: 0,
            foliage_material: 1,
        }
    }
}

struct Rng32(u32);
impl Rng32 {
    fn next_u32(&mut self) -> u32 {
        let mut x = self.0.wrapping_add(0x9E37_79B9);
        self.0 = x;
        x = (x ^ (x >> 16)).wrapping_mul(0x85EB_CA6B);
        x = (x ^ (x >> 13)).wrapping_mul(0xC2B2_AE35);
        x ^ (x >> 16)
    }
    fn f01(&mut self) -> f32 {
        (self.next_u32() & 0x00FF_FFFF) as f32 / 16_777_215.0
    }
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f01()
    }
}

fn append_tube_segment(
    m: &mut Mesh3D,
    a: Vec3,
    b: Vec3,
    ra: f32,
    rb: f32,
    segs: usize,
    material: usize,
    part: &str,
) {
    let dir = b - a;
    if dir.len_sq() < 1e-6 {
        return;
    }
    let up = dir.normalize();
    let ref_v = if up.y.abs() < 0.9 {
        Vec3::new(0.0, 1.0, 0.0)
    } else {
        Vec3::new(1.0, 0.0, 0.0)
    };
    let right = up.cross(ref_v).normalize();
    let fwd = right.cross(up).normalize();

    let base = m.vertices.len() as u32;
    for i in 0..segs {
        let ang = TAU * (i as f32 / segs as f32);
        let (sa, ca) = ang.sin_cos();
        let radial = right * ca + fwd * sa;
        m.vertices.push(a + radial * ra);
    }
    for i in 0..segs {
        let ang = TAU * (i as f32 / segs as f32);
        let (sa, ca) = ang.sin_cos();
        let radial = right * ca + fwd * sa;
        m.vertices.push(b + radial * rb);
    }
    for i in 0..segs {
        let n = (i + 1) % segs;
        let a0 = base + i as u32;
        let a1 = base + n as u32;
        let b0 = base + (segs + i) as u32;
        let b1 = base + (segs + n) as u32;
        m.push_quad(b0, a0, a1, b1, material, true, part);
    }
}

/// Procedural 3D ornamental autumn / birch-style tree:
/// - Graceful bare lower trunk (with subtle organic curvature & natural root taper)
/// - Delicate ascending limbs and hairline twigs inside the upper canopy + 2–3 fine dry lower twigs
/// - Overlapping 3D volumetric foliage lobes populated with hundreds of oriented `LeafDab3D` clusters
///   for authentic 3D-lit watercolor / painterly foliage rendering!
pub fn procedural_tree_3d(params: &Tree3DParams) -> Mesh3D {
    let mut m = Mesh3D::new();
    let mut rng = Rng32(params.seed ^ 0x51A7_1234);
    let h = params.height.max(0.8);
    let spread = params.crown_spread.max(0.35);
    let r0 = params.trunk_radius.max(0.018);

    // 1. Slender organic curving trunk from y = 0 up to y = 0.84 * h.
    let trunk_steps = 12usize;
    let trunk_top_y = h * 0.84;
    let mut spine = Vec::with_capacity(trunk_steps + 1);
    let mut cur = Vec3::ZERO;
    spine.push(cur);
    let wobble_phase = rng.range(0.0, TAU);
    for i in 1..=trunk_steps {
        let t = i as f32 / trunk_steps as f32;
        let y = trunk_top_y * t;
        let x = params.lean_x * t * t + (t * 4.2 + wobble_phase).sin() * 0.032 * h * t;
        let z = (t * 3.1 + wobble_phase * 0.7).cos() * 0.020 * h * t;
        cur = Vec3::new(x, y, z);
        spine.push(cur);
    }
    for i in 0..trunk_steps {
        let t0 = i as f32 / trunk_steps as f32;
        let t1 = (i + 1) as f32 / trunk_steps as f32;
        // Gentle brush-tip fade at the very bottom root (`t < 0.12`) so the trunk dissolves gracefully into paper!
        let root0 = (t0 / 0.12).clamp(0.35, 1.0);
        let root1 = (t1 / 0.12).clamp(0.35, 1.0);
        let ra = (r0 * root0 * (1.0 - 0.80 * t0.powf(0.85))).max(0.008);
        let rb = (r0 * root1 * (1.0 - 0.80 * t1.powf(0.85))).max(0.006);
        append_tube_segment(
            &mut m,
            spine[i],
            spine[i + 1],
            ra,
            rb,
            7,
            params.trunk_material,
            "tree_trunk",
        );
    }

    // 2. Two delicate hairline dry twigs sprouting gently just below the canopy (natural grace).
    for k in 0..2 {
        let idx = 4 + k * 2;
        let start = spine[idx];
        let side = if (k + (params.seed as usize)) % 2 == 0 {
            -1.0
        } else {
            1.0
        };
        let mid = start + Vec3::new(side * spread * rng.range(0.18, 0.30), h * 0.055, rng.range(-0.08, 0.08));
        let tip = mid + Vec3::new(side * spread * rng.range(0.10, 0.18), h * 0.065, rng.range(-0.06, 0.06));
        append_tube_segment(&mut m, start, mid, r0 * 0.18, r0 * 0.10, 5, params.trunk_material, "twig");
        append_tube_segment(&mut m, mid, tip, r0 * 0.10, r0 * 0.05, 4, params.trunk_material, "twig");
    }

    // 3. Upper canopy limbs & twigs (`y ∈ [0.46*h, 0.96*h]`) + volumetric 3D canopy lobe centers.
    struct Lobe {
        center: Vec3,
        rx: f32,
        ry: f32,
        rz: f32,
    }
    let mut lobes: Vec<Lobe> = Vec::new();
    let num_limbs = 7usize;
    for b in 0..num_limbs {
        let t = 0.50 + 0.44 * (b as f32 / (num_limbs - 1) as f32);
        let s_idx = ((t * trunk_steps as f32).round() as usize).clamp(5, trunk_steps);
        let origin = spine[s_idx];
        // Alternate left/right across the camera plane so the 2D silhouette is richly balanced.
        let side = if b % 2 == 0 { -1.0 } else { 1.0 };
        let elev_factor = 1.0 - ((t - 0.68).abs() * 1.4).clamp(0.0, 0.62);
        let reach = spread * rng.range(0.45, 0.78) * elev_factor;
        let rise = h * rng.range(0.08, 0.16);
        let z_off = rng.range(-0.35, 0.35) * spread;
        let mid = origin + Vec3::new(side * reach * 0.55, rise * 0.52, z_off * 0.5);
        let tip = origin + Vec3::new(side * reach, rise, z_off);

        let br = r0 * (0.34 - 0.18 * (b as f32 / num_limbs as f32)).max(0.01);
        append_tube_segment(&mut m, origin, mid, br, br * 0.6, 5, params.trunk_material, "limb");
        append_tube_segment(&mut m, mid, tip, br * 0.6, br * 0.25, 4, params.trunk_material, "twig");

        // Sub-twig fork
        let fork = mid
            + Vec3::new(
                side * reach * rng.range(0.25, 0.45),
                rise * rng.range(0.55, 0.95),
                rng.range(-0.22, 0.22) * spread,
            );
        append_tube_segment(&mut m, mid, fork, br * 0.42, br * 0.16, 4, params.trunk_material, "twig");

        let lobe_r = spread * rng.range(0.34, 0.50) * (0.82 + 0.25 * elev_factor);
        lobes.push(Lobe {
            center: tip + Vec3::new(0.0, lobe_r * 0.12, 0.0),
            rx: lobe_r * rng.range(0.95, 1.25),
            ry: lobe_r * rng.range(0.72, 1.02),
            rz: lobe_r * rng.range(0.85, 1.10),
        });
    }
    // Crown apex lobe & central body lobe so the tree has a lush natural dome silhouette.
    let crown_top = spine[trunk_steps] + Vec3::new(rng.range(-0.08, 0.08) * spread, h * 0.11, 0.0);
    lobes.push(Lobe {
        center: crown_top,
        rx: spread * 0.48,
        ry: spread * 0.42,
        rz: spread * 0.42,
    });
    lobes.push(Lobe {
        center: spine[trunk_steps - 2] + Vec3::new(0.0, h * 0.04, 0.08 * spread),
        rx: spread * 0.58,
        ry: spread * 0.46,
        rz: spread * 0.48,
    });

    // 4. Populate volumetric 3D lobes with hundreds of oriented `LeafDab3D` foliage clusters!
    let total_dabs = params.foliage_density.clamp(80, 1400);
    let per_lobe = (total_dabs / lobes.len().max(1)).max(18);
    let y_min = h * 0.42;
    let y_max = h * 1.04;
    let mut canopy_center = Vec3::ZERO;
    for l in &lobes {
        canopy_center = canopy_center + l.center;
    }
    canopy_center = canopy_center * (1.0 / lobes.len().max(1) as f32);

    for lobe in &lobes {
        for _ in 0..per_lobe {
            // Sample unit sphere biased slightly toward shell for airy natural edge clusters.
            let u = rng.range(-1.0, 1.0);
            let theta = rng.range(0.0, TAU);
            let s = (1.0 - u * u).max(0.0).sqrt();
            let dir = Vec3::new(s * theta.cos(), u, s * theta.sin());
            let rad_t = rng.f01().powf(0.42);
            let local = Vec3::new(dir.x * lobe.rx * rad_t, dir.y * lobe.ry * rad_t, dir.z * lobe.rz * rad_t);
            let pos = lobe.center + local;

            // Blend lobe outward normal with overall canopy dome normal for cohesive 3D sunlight!
            let global_n = (pos - canopy_center).normalize();
            let normal = (dir * 0.55 + global_n * 0.45).normalize();
            let crown_t = ((pos.y - y_min) / (y_max - y_min)).clamp(0.0, 1.0);

            // Smaller crisp outer leaf tips near lobe rim; fuller dabs inside the canopy body.
            let is_outer = rad_t > 0.78;
            let radius = if is_outer {
                spread * rng.range(0.038, 0.075)
            } else {
                spread * rng.range(0.068, 0.135)
            };
            m.foliage.push(LeafDab3D {
                pos,
                normal,
                radius,
                crown_t,
                material: params.foliage_material,
                seed: rng.next_u32(),
            });
        }
    }

    // Add a handful of loose stray windblown outer leaf flecks around the canopy silhouette.
    let stray_count = (total_dabs / 14).clamp(12, 48);
    for _ in 0..stray_count {
        let lobe = &lobes[rng.next_u32() as usize % lobes.len()];
        let ang = rng.range(0.0, TAU);
        let dist = rng.range(1.04, 1.30);
        let pos = lobe.center
            + Vec3::new(
                ang.cos() * lobe.rx * dist,
                ang.sin() * lobe.ry * dist,
                rng.range(-0.3, 0.3) * lobe.rz,
            );
        let normal = (pos - canopy_center).normalize();
        let crown_t = ((pos.y - y_min) / (y_max - y_min)).clamp(0.0, 1.0);
        m.foliage.push(LeafDab3D {
            pos,
            normal,
            radius: spread * rng.range(0.025, 0.052),
            crown_t,
            material: params.foliage_material,
            seed: rng.next_u32(),
        });
    }

    m
}
