//! Pure-Rust 3D Z-buffer + orthographic shadow map + painterly 2D layer translator.
//!
//! Renders a `Scene3D` directly into editable `.qdesign` raster layers (background,
//! tonal/watercolor passes, highlights, and toggleable 3D wireframe structure layer)
//! plus Dynamic Art Textbook step bookmarks (`doc.steps`).

use super::math::{Mat4, Vec3};
use super::mesh::{LeafDab3D, Mesh3D};
use super::ops::Callout3D;
use crate::model::{
    BlendMode, DesignDocument, DesignNode, DesignStepBookmark, NodeKind, Rgba8, TextAlign,
};
use crate::raster::{TILE_SIZE, TiledBitmap};
use crate::render::export_png;
use anyhow::Result;
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Render3DStyle {
    /// Academy charcoal planar sketch (Image 1 style: bold sculptural facets, graphite
    /// rhythm crease lines, 30° directional hatching, wall cast shadow, toggleable wireframe).
    CharcoalPlanar,
    /// Smooth high-poly classical plaster charcoal sketch (Image 2 style: smooth interpolated
    /// normals, emphasized core-shadow terminator, delicate chamois paper tone & wall shadow).
    CharcoalRealistic,
    /// Translucent cold-press watercolor with damp-on-damp pigment diffusion, jagged outer
    /// leaf silhouettes, and dry-brush white-skip bark highlights.
    WatercolorPainterly,
    /// Atmospheric fantasy style (depth fog, volumetric sky gradient, sharp Fresnel
    /// rim lighting, and luminous emissive bloom inspired by Ori).
    OriGlow,
    /// Clean matte studio clay + crisp 3D topology wireframe for step-by-step modeling preview.
    ClayWireframe,
}

impl Default for Render3DStyle {
    fn default() -> Self {
        Self::CharcoalPlanar
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Camera3D {
    pub eye: Vec3,
    pub target: Vec3,
    pub up: Vec3,
    pub fov_y_deg: f32,
}

impl Default for Camera3D {
    fn default() -> Self {
        Self {
            eye: Vec3::new(-1.35, 0.25, 3.10),
            target: Vec3::new(0.0, -0.15, 0.0),
            up: Vec3::UP,
            fov_y_deg: 36.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Light3D {
    /// Unit direction pointing TOWARD the key light source (e.g. `[-0.65, 0.72, 0.55]`).
    pub key_dir: Vec3,
    pub key_intensity: f32,
    pub fill_intensity: f32,
    pub rim_dir: Vec3,
    pub rim_intensity: f32,
    pub rim_color: Rgba8,
    pub shadow_strength: f32,
}

impl Default for Light3D {
    fn default() -> Self {
        Self {
            key_dir: Vec3::new(-0.65, 0.72, 0.55).normalize(),
            key_intensity: 0.92,
            fill_intensity: 0.22,
            rim_dir: Vec3::new(0.75, 0.45, -0.55).normalize(),
            rim_intensity: 0.24,
            rim_color: Rgba8::rgb(130, 235, 245),
            shadow_strength: 0.72,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Material3D {
    pub name: String,
    pub base_color: Rgba8,
    /// Optional 4-stop painterly color ramp for foliage / watercolor / stylized shading:
    /// `[lit, mid, shadow, deep]`.
    pub palette: Option<[Rgba8; 4]>,
    pub emissive: f32,
    pub dry_brush: f32,
}

impl Material3D {
    pub fn plaster() -> Self {
        Self {
            name: "plaster".into(),
            base_color: Rgba8::rgb(245, 242, 235),
            palette: None,
            emissive: 0.0,
            dry_brush: 0.0,
        }
    }

    pub fn autumn_bark() -> Self {
        Self {
            name: "bark".into(),
            base_color: Rgba8::rgb(96, 76, 62),
            palette: Some([
                Rgba8::rgb(162, 150, 138), // sunlit dry-brush warm grey
                Rgba8::rgb(112, 92, 76),   // mid bark brown
                Rgba8::rgb(68, 52, 42),    // shadow burnt umber
                Rgba8::rgb(46, 35, 29),    // deep crevice bark
            ]),
            emissive: 0.0,
            dry_brush: 0.75,
        }
    }

    pub fn autumn_foliage() -> Self {
        Self {
            name: "autumn_foliage".into(),
            base_color: Rgba8::rgb(242, 186, 36),
            palette: Some([
                Rgba8::rgb(248, 210, 36),  // vivid sunlit lemon-gold
                Rgba8::rgb(234, 146, 22),  // warm golden amber
                Rgba8::rgb(174, 82, 26),   // rich burnt sienna
                Rgba8::rgb(68, 58, 34),    // deep olive-umber shadow
            ]),
            emissive: 0.0,
            dry_brush: 0.25,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Scene3D {
    pub mesh: Mesh3D,
    pub materials: Vec<Material3D>,
    pub camera: Camera3D,
    pub light: Light3D,
    pub style: Render3DStyle,
    pub show_wireframe: bool,
    /// Project a real 3D cast shadow onto an invisible paper wall behind the sculpture.
    pub shadow_catcher: bool,
    /// Draw lighting-modulated hand-drawn graphite crease/silhouette lines in `CharcoalPlanar`.
    pub crease_lines: bool,
    /// Optional textbook red/blue dashed leader-line callout annotations.
    pub callouts: Vec<Callout3D>,
    pub record_steps: bool,
    /// Watercolor moisture level (`0.0` = crisp dry-on-dry, `0.42` = balanced damp-on-damp,
    /// `0.9` = dreamy wet-in-wet diffusion).
    pub wetness: f32,
    pub seed: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Render3DReport {
    pub vertices: usize,
    pub faces: usize,
    pub foliage_dabs: usize,
    pub layers_created: Vec<String>,
    pub steps_recorded: usize,
}

#[inline]
fn hash2d(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(374_761_393)
        ^ (y as u32).wrapping_mul(668_265_263)
        ^ seed.wrapping_mul(2_246_822_519);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((h ^ (h >> 16)) & 0x00FF_FFFF) as f32 / 16_777_215.0
}

#[inline]
fn value_noise(x: f32, y: f32, seed: u32) -> f32 {
    let xi = x.floor() as i32;
    let yi = y.floor() as i32;
    let fx = x - xi as f32;
    let fy = y - yi as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let a = hash2d(xi, yi, seed);
    let b = hash2d(xi + 1, yi, seed);
    let c = hash2d(xi, yi + 1, seed);
    let d = hash2d(xi + 1, yi + 1, seed);
    let ab = a + (b - a) * ux;
    let cd = c + (d - c) * ux;
    ab + (cd - ab) * uy
}

#[inline]
fn paper_tooth(px: f32, py: f32, seed: u32) -> f32 {
    let n1 = value_noise(px * 0.42, py * 0.42, seed ^ 0x1357);
    let n2 = value_noise(px * 0.16, py * 0.16, seed ^ 0x2468);
    (n1 * 0.62 + n2 * 0.38).clamp(0.0, 1.0)
}

#[inline]
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn lerp_rgb(a: Rgba8, b: Rgba8, t: f32) -> Rgba8 {
    let t = t.clamp(0.0, 1.0);
    Rgba8::rgb(
        (a.r as f32 + (b.r as f32 - a.r as f32) * t).round() as u8,
        (a.g as f32 + (b.g as f32 - a.g as f32) * t).round() as u8,
        (a.b as f32 + (b.b as f32 - a.b as f32) * t).round() as u8,
    )
}

fn sample_palette_4(pal: &[Rgba8; 4], lit: f32) -> Rgba8 {
    // lit ∈ [0, 1]: 0.0 -> deep(3), 0.35 -> shadow(2), 0.68 -> mid(1), 1.0 -> lit(0)
    let t = lit.clamp(0.0, 1.0);
    if t < 0.34 {
        lerp_rgb(pal[3], pal[2], t / 0.34)
    } else if t < 0.68 {
        lerp_rgb(pal[2], pal[1], (t - 0.34) / 0.34)
    } else {
        lerp_rgb(pal[1], pal[0], (t - 0.68) / 0.32)
    }
}

/// Directional charcoal hatching density (`0..1`) with crisp fine-arts 2.4px
/// 30° diamond cross-hatching, flowing stroke taper, and breathable paper tooth.
#[inline]
fn charcoal_hatch_val(px: f32, py: f32, angle_rad: f32, darkness: f32, seed: u32) -> f32 {
    if darkness <= 0.015 {
        return 0.0;
    }
    let pass = |ang: f32, spacing: f32, intensity: f32, s: u32| -> f32 {
        let (sa, ca) = ang.sin_cos();
        let u = px * ca + py * sa;
        let v = -px * sa + py * ca;
        // Gentle low-frequency organic hand wobble (keeps strokes long and flowing, never fabric-noisy).
        let wobble = (value_noise(u * 0.020, v * 0.032, s) - 0.5) * spacing * 0.36;
        let v_shifted = v + wobble;
        let line_id = (v_shifted / spacing).floor() as i32;
        let local_v = (v_shifted / spacing - line_id as f32 - 0.5).abs() * spacing;
        let line_var = hash2d(line_id, 17, s ^ 0x3C6E);
        // Keep pencil tips fine so breathable paper gaps remain visible between strokes.
        let half_w = ((0.44 + intensity * 0.36) * (0.72 + 0.48 * line_var)).clamp(0.32, spacing * 0.44);
        let stroke_profile = smoothstep(half_w + 0.52, (half_w - 0.36).max(0.0), local_v);
        if stroke_profile <= 0.001 {
            return 0.0;
        }
        // Natural long flowing pencil stroke rhythm (entry/exit taper along stroke direction).
        let seg_len = 56.0 + line_var * 84.0;
        let seg_phase = (u + line_var * 97.0).rem_euclid(seg_len) / seg_len;
        let seg_taper = (smoothstep(0.0, 0.14, seg_phase) * smoothstep(1.0, 0.86, seg_phase)).max(0.32);
        let along_grain = 0.58 + 0.42 * value_noise(u * 0.15, line_id as f32 * 1.6, s ^ 0x7711);
        // Sparse lines drop out cleanly in light halftones so tonal density scales organically.
        let line_threshold = (1.0 - intensity).clamp(0.0, 0.90) * 0.62;
        let visibility = smoothstep(line_threshold - 0.12, line_threshold + 0.18, line_var);
        (stroke_profile * seg_taper * along_grain * visibility).clamp(0.0, 1.0)
    };
    // Primary fine pencil pass (~2.5px spacing) + 30° (0.5236 rad) diamond cross-hatching in shadows.
    let p1 = pass(angle_rad, 2.5, darkness, seed);
    let p2 = if darkness > 0.24 {
        let k = smoothstep(0.24, 0.64, darkness);
        pass(angle_rad + 0.5236, 2.6, darkness, seed ^ 0x5A3C) * k * 0.86
    } else {
        0.0
    };
    let p3 = if darkness > 0.64 {
        let k = smoothstep(0.64, 0.92, darkness);
        pass(angle_rad - 0.48, 2.4, darkness, seed ^ 0x91B7) * k * 0.52
    } else {
        0.0
    };
    let h12 = (p1 + p2 * (1.0 - p1 * 0.45)).clamp(0.0, 1.0);
    let hatch = (h12 + p3 * (1.0 - h12 * 0.45)).clamp(0.0, 1.0);
    let tooth = paper_tooth(px, py, seed);
    // Hatch-dominant shading with a light graphite undertone so every 30° stroke reads crisply.
    let body = (0.18 + 0.82 * hatch) * darkness;
    let grain_mod = 0.72 + 0.28 * smoothstep(0.15, 0.85, tooth);
    (body * grain_mod).clamp(0.0, 1.0)
}

/// Fast 2-pass separable box blur for softening 3D cast-shadow penumbra masks while
/// keeping individual 30° charcoal pencil strokes razor-sharp inside the shadow.
fn blur_scalar_field(src: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    if radius == 0 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let mut tmp = vec![0.0f32; w * h];
    let mut dst = vec![0.0f32; w * h];
    let r = radius as isize;
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let mut sum = 0.0f32;
            let mut cnt = 0.0f32;
            for dx in -r..=r {
                let xx = (x as isize + dx).clamp(0, w as isize - 1) as usize;
                sum += src[row + xx];
                cnt += 1.0;
            }
            tmp[row + x] = sum / cnt;
        }
    }
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0.0f32;
            let mut cnt = 0.0f32;
            for dy in -r..=r {
                let yy = (y as isize + dy).clamp(0, h as isize - 1) as usize;
                sum += tmp[yy * w + x];
                cnt += 1.0;
            }
            dst[y * w + x] = sum / cnt;
        }
    }
    dst
}

#[derive(Clone, Copy)]
struct GPixel {
    depth: f32,
    normal: Vec3,
    world_pos: Vec3,
    #[allow(dead_code)]
    face_id: u32,
    material: u16,
    hit: bool,
}

impl Default for GPixel {
    fn default() -> Self {
        Self {
            depth: 1.0,
            normal: Vec3::UP,
            world_pos: Vec3::ZERO,
            face_id: u32::MAX,
            material: 0,
            hit: false,
        }
    }
}

struct TriData {
    v: [Vec3; 3],
    n: [Vec3; 3],
    #[allow(dead_code)]
    face_id: u32,
    material: u16,
}

fn build_triangles(mesh: &Mesh3D, force_smooth: bool) -> Vec<TriData> {
    // Compute smooth vertex normals for non-flat faces.
    let mut v_normals = vec![Vec3::ZERO; mesh.vertices.len()];
    for f in &mesh.faces {
        if f.indices.len() < 3 {
            continue;
        }
        let a = mesh.vertices[f.indices[0] as usize];
        let b = mesh.vertices[f.indices[1] as usize];
        let c = mesh.vertices[f.indices[2] as usize];
        let fn_ = (b - a).cross(c - a);
        for &idx in &f.indices {
            v_normals[idx as usize] = v_normals[idx as usize] + fn_;
        }
    }
    for vn in &mut v_normals {
        if vn.len_sq() > 1e-8 {
            *vn = vn.normalize();
        } else {
            *vn = Vec3::UP;
        }
    }

    let mut tris = Vec::with_capacity(mesh.faces.len() * 2);
    for (fi, f) in mesh.faces.iter().enumerate() {
        if f.indices.len() < 3 {
            continue;
        }
        // Compute a single shared Newell/diagonal normal for flat-shaded quads so
        // 4-sided Asaro planar facets never break into saw-tooth diagonal triangle stripes!
        let quad_n = if f.flat_shade && f.indices.len() == 4 {
            let v0 = mesh.vertices[f.indices[0] as usize];
            let v1 = mesh.vertices[f.indices[1] as usize];
            let v2 = mesh.vertices[f.indices[2] as usize];
            let v3 = mesh.vertices[f.indices[3] as usize];
            let qn = (v2 - v0).cross(v3 - v1);
            if qn.len_sq() > 1e-10 {
                Some(qn.normalize())
            } else {
                None
            }
        } else {
            None
        };
        let i0 = f.indices[0] as usize;
        for k in 1..(f.indices.len() - 1) {
            let i1 = f.indices[k] as usize;
            let i2 = f.indices[k + 1] as usize;
            let v0 = mesh.vertices[i0];
            let v1 = mesh.vertices[i1];
            let v2 = mesh.vertices[i2];
            let raw_n = (v1 - v0).cross(v2 - v0);
            if raw_n.len_sq() < 1e-10 {
                continue;
            }
            let face_n = quad_n.unwrap_or_else(|| raw_n.normalize());
            let n = if f.flat_shade && !force_smooth {
                [face_n, face_n, face_n]
            } else {
                [v_normals[i0], v_normals[i1], v_normals[i2]]
            };
            tris.push(TriData {
                v: [v0, v1, v2],
                n,
                face_id: fi as u32,
                material: f.material as u16,
            });
        }
    }
    tris
}

#[inline]
fn edge_fn(ax: f32, ay: f32, bx: f32, by: f32, px: f32, py: f32) -> f32 {
    (px - ax) * (by - ay) - (py - ay) * (bx - ax)
}

fn build_shadow_map(
    tris: &[TriData],
    bounds: (Vec3, Vec3),
    light_dir: Vec3,
    size: usize,
) -> (Mat4, Vec<f32>) {
    let center = (bounds.0 + bounds.1) * 0.5;
    let ext = (bounds.1 - bounds.0).len().max(1.0) * 0.65;
    let light_eye = center + light_dir.normalize() * (ext * 3.0);
    let up = if light_dir.y.abs() > 0.92 {
        Vec3::new(0.0, 0.0, 1.0)
    } else {
        Vec3::UP
    };
    let view = Mat4::look_at(light_eye, center, up);
    let proj = Mat4::ortho(-ext, ext, -ext, ext, 0.1, ext * 6.5);
    let vp = proj.mul_mat(&view);
    let mut depth = vec![1.0f32; size * size];

    for tri in tris {
        let Some(p0) = vp.project(tri.v[0]) else { continue };
        let Some(p1) = vp.project(tri.v[1]) else { continue };
        let Some(p2) = vp.project(tri.v[2]) else { continue };
        let sx0 = (p0[0] * 0.5 + 0.5) * size as f32;
        let sy0 = (0.5 - p0[1] * 0.5) * size as f32;
        let sx1 = (p1[0] * 0.5 + 0.5) * size as f32;
        let sy1 = (0.5 - p1[1] * 0.5) * size as f32;
        let sx2 = (p2[0] * 0.5 + 0.5) * size as f32;
        let sy2 = (0.5 - p2[1] * 0.5) * size as f32;
        let area = edge_fn(sx0, sy0, sx1, sy1, sx2, sy2);
        if area.abs() < 1e-4 {
            continue;
        }
        let inv_area = 1.0 / area;
        let min_x = (sx0.min(sx1).min(sx2).floor() as i32).clamp(0, size as i32 - 1);
        let max_x = (sx0.max(sx1).max(sx2).ceil() as i32).clamp(0, size as i32 - 1);
        let min_y = (sy0.min(sy1).min(sy2).floor() as i32).clamp(0, size as i32 - 1);
        let max_y = (sy0.max(sy1).max(sy2).ceil() as i32).clamp(0, size as i32 - 1);

        for y in min_y..=max_y {
            let py = y as f32 + 0.5;
            for x in min_x..=max_x {
                let px = x as f32 + 0.5;
                let w0 = edge_fn(sx1, sy1, sx2, sy2, px, py) * inv_area;
                let w1 = edge_fn(sx2, sy2, sx0, sy0, px, py) * inv_area;
                let w2 = edge_fn(sx0, sy0, sx1, sy1, px, py) * inv_area;
                if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                    let z = w0 * p0[2] + w1 * p1[2] + w2 * p2[2];
                    let idx = (y as usize) * size + (x as usize);
                    if z < depth[idx] {
                        depth[idx] = z;
                    }
                }
            }
        }
    }
    (vp, depth)
}

fn sample_shadow_pcf(
    vp: &Mat4,
    shadow_map: &[f32],
    size: usize,
    world_pos: Vec3,
    normal: Vec3,
    light_dir: Vec3,
) -> f32 {
    let bias_pos = world_pos + normal * 0.018 + light_dir * 0.01;
    let Some(p) = vp.project(bias_pos) else {
        return 1.0;
    };
    let u = p[0] * 0.5 + 0.5;
    let v = 0.5 - p[1] * 0.5;
    if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
        return 1.0;
    }
    let sx = (u * size as f32) as i32;
    let sy = (v * size as f32) as i32;
    let z = p[2] - 0.0045;
    let mut lit = 0.0f32;
    for dy in -1..=1 {
        let ny = (sy + dy).clamp(0, size as i32 - 1) as usize;
        for dx in -1..=1 {
            let nx = (sx + dx).clamp(0, size as i32 - 1) as usize;
            if z <= shadow_map[ny * size + nx] {
                lit += 1.0;
            }
        }
    }
    lit / 9.0
}

fn rasterize_gbuffer(tris: &[TriData], vp: &Mat4, w: usize, h: usize) -> Vec<GPixel> {
    let mut gbuf = vec![GPixel::default(); w * h];
    for tri in tris {
        let Some(p0) = vp.project(tri.v[0]) else { continue };
        let Some(p1) = vp.project(tri.v[1]) else { continue };
        let Some(p2) = vp.project(tri.v[2]) else { continue };
        let sx0 = (p0[0] * 0.5 + 0.5) * w as f32;
        let sy0 = (0.5 - p0[1] * 0.5) * h as f32;
        let sx1 = (p1[0] * 0.5 + 0.5) * w as f32;
        let sy1 = (0.5 - p1[1] * 0.5) * h as f32;
        let sx2 = (p2[0] * 0.5 + 0.5) * w as f32;
        let sy2 = (0.5 - p2[1] * 0.5) * h as f32;

        // Backface culling in screen space:
        // World CCW front-facing triangles project to clockwise in Y-down screen space,
        // where `edge_fn(sx0, sy0, sx1, sy1, sx2, sy2) > 0`.
        let area = edge_fn(sx0, sy0, sx1, sy1, sx2, sy2);
        if area <= 1e-4 {
            continue;
        }
        let inv_area = 1.0 / area;
        let min_x = (sx0.min(sx1).min(sx2).floor() as i32).clamp(0, w as i32 - 1);
        let max_x = (sx0.max(sx1).max(sx2).ceil() as i32).clamp(0, w as i32 - 1);
        let min_y = (sy0.min(sy1).min(sy2).floor() as i32).clamp(0, h as i32 - 1);
        let max_y = (sy0.max(sy1).max(sy2).ceil() as i32).clamp(0, h as i32 - 1);

        let inv_w0 = 1.0 / p0[3];
        let inv_w1 = 1.0 / p1[3];
        let inv_w2 = 1.0 / p2[3];

        for y in min_y..=max_y {
            let py = y as f32 + 0.5;
            for x in min_x..=max_x {
                let px = x as f32 + 0.5;
                let w0 = edge_fn(sx1, sy1, sx2, sy2, px, py) * inv_area;
                let w1 = edge_fn(sx2, sy2, sx0, sy0, px, py) * inv_area;
                let w2 = edge_fn(sx0, sy0, sx1, sy1, px, py) * inv_area;
                if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                    let z = w0 * p0[2] + w1 * p1[2] + w2 * p2[2];
                    let idx = (y as usize) * w + (x as usize);
                    if z >= 0.0 && z < gbuf[idx].depth {
                        let pw0 = w0 * inv_w0;
                        let pw1 = w1 * inv_w1;
                        let pw2 = w2 * inv_w2;
                        let inv_pw = 1.0 / (pw0 + pw1 + pw2).max(1e-6);
                        let b0 = pw0 * inv_pw;
                        let b1 = pw1 * inv_pw;
                        let b2 = pw2 * inv_pw;
                        let normal = (tri.n[0] * b0 + tri.n[1] * b1 + tri.n[2] * b2).normalize();
                        let world_pos = tri.v[0] * b0 + tri.v[1] * b1 + tri.v[2] * b2;
                        gbuf[idx] = GPixel {
                            depth: z,
                            normal,
                            world_pos,
                            face_id: tri.face_id,
                            material: tri.material,
                            hit: true,
                        };
                    }
                }
            }
        }
    }
    gbuf
}

fn put_pixel_over(buf: &mut [u8], w: usize, h: usize, x: i32, y: i32, c: Rgba8, alpha: f32) {
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
        return;
    }
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.002 {
        return;
    }
    let idx = ((y as usize) * w + (x as usize)) * 4;
    let dst_a = buf[idx + 3] as f32 / 255.0;
    let out_a = a + dst_a * (1.0 - a);
    if out_a <= 1e-5 {
        return;
    }
    let sr = c.r as f32 / 255.0;
    let sg = c.g as f32 / 255.0;
    let sb = c.b as f32 / 255.0;
    let dr = buf[idx] as f32 / 255.0;
    let dg = buf[idx + 1] as f32 / 255.0;
    let db = buf[idx + 2] as f32 / 255.0;
    buf[idx] = (((sr * a + dr * dst_a * (1.0 - a)) / out_a) * 255.0).round().clamp(0.0, 255.0) as u8;
    buf[idx + 1] = (((sg * a + dg * dst_a * (1.0 - a)) / out_a) * 255.0).round().clamp(0.0, 255.0) as u8;
    buf[idx + 2] = (((sb * a + db * dst_a * (1.0 - a)) / out_a) * 255.0).round().clamp(0.0, 255.0) as u8;
    buf[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

/// Watercolor glaze blend: pigment darkens/tints transparently without opaque chalkiness.
fn put_pixel_glaze(buf: &mut [u8], w: usize, h: usize, x: i32, y: i32, c: Rgba8, alpha: f32) {
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
        return;
    }
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.002 {
        return;
    }
    let idx = ((y as usize) * w + (x as usize)) * 4;
    let dst_a = buf[idx + 3] as f32 / 255.0;
    if dst_a < 0.01 {
        put_pixel_over(buf, w, h, x, y, c, a);
        return;
    }
    let sr = c.r as f32 / 255.0;
    let sg = c.g as f32 / 255.0;
    let sb = c.b as f32 / 255.0;
    let dr = buf[idx] as f32 / 255.0;
    let dg = buf[idx + 1] as f32 / 255.0;
    let db = buf[idx + 2] as f32 / 255.0;
    // Blend 65% multiply glaze + 35% normal pigment for vibrant watercolor warmth without blackening.
    let mr = dr * (1.0 - a + a * sr);
    let mg = dg * (1.0 - a + a * sg);
    let mb = db * (1.0 - a + a * sb);
    let nr = sr * a + dr * (1.0 - a);
    let ng = sg * a + dg * (1.0 - a);
    let nb = sb * a + db * (1.0 - a);
    let out_a = (dst_a + a * (1.0 - dst_a * 0.65)).clamp(0.0, 1.0);
    buf[idx] = ((mr * 0.55 + nr * 0.45) * 255.0).round().clamp(0.0, 255.0) as u8;
    buf[idx + 1] = ((mg * 0.55 + ng * 0.45) * 255.0).round().clamp(0.0, 255.0) as u8;
    buf[idx + 2] = ((mb * 0.55 + nb * 0.45) * 255.0).round().clamp(0.0, 255.0) as u8;
    buf[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

/// Continuous 2D wet-on-wet watercolor pigment & water field.
///
/// Overlapping leaf dabs deposit pigment into a shared wet pool so yellow, amber,
/// burnt sienna, and olive-umber diffuse seamlessly across wet cotton fibers with
/// ZERO harsh internal stamp rings, while preserving razor-crisp jagged silhouettes
/// and subtle natural capillary granulation strictly at the outer wet-to-dry paper edge!
struct WetPigmentField {
    w: usize,
    h: usize,
    pig_r: Vec<f32>,
    pig_g: Vec<f32>,
    pig_b: Vec<f32>,
    weight: Vec<f32>,
    wet_mask: Vec<f32>,
}

impl WetPigmentField {
    fn new(w: usize, h: usize) -> Self {
        let n = w * h;
        Self {
            w,
            h,
            pig_r: vec![0.0; n],
            pig_g: vec![0.0; n],
            pig_b: vec![0.0; n],
            weight: vec![0.0; n],
            wet_mask: vec![0.0; n],
        }
    }

    fn deposit_leaf_dab(&mut self, cx: f32, cy: f32, radius: f32, color: Rgba8, density: f32, seed: u32) {
        let r = radius.clamp(2.0, 68.0);
        let pad = (r * 1.48).ceil() as i32;
        let x0 = (cx.floor() as i32 - pad).max(0);
        let x1 = (cx.ceil() as i32 + pad).min(self.w as i32 - 1);
        let y0 = (cy.floor() as i32 - pad).max(0);
        let y1 = (cy.ceil() as i32 + pad).min(self.h as i32 - 1);

        let ph1 = hash2d(seed as i32, 3, 19) * std::f32::consts::TAU;
        let ph2 = hash2d(seed as i32, 7, 37) * std::f32::consts::TAU;
        let ph3 = hash2d(seed as i32, 13, 73) * std::f32::consts::TAU;
        let stretch = 0.72 + hash2d(seed as i32, 23, 91) * 0.55;
        let rot = hash2d(seed as i32, 31, 101) * std::f32::consts::TAU;
        let (srot, crot) = rot.sin_cos();

        let cr = color.r as f32 / 255.0;
        let cg = color.g as f32 / 255.0;
        let cb = color.b as f32 / 255.0;

        for y in y0..=y1 {
            let dy = (y as f32 + 0.5) - cy;
            for x in x0..=x1 {
                let dx = (x as f32 + 0.5) - cx;
                let lx = (dx * crot - dy * srot) * stretch;
                let ly = dx * srot + dy * crot;
                let dist = lx.hypot(ly);
                if dist > r * 1.42 {
                    continue;
                }
                let ang = ly.atan2(lx);
                let lobe = 1.0
                    + 0.25 * (3.0 * ang + ph1).sin()
                    + 0.18 * (5.0 * ang + ph2).cos()
                    + 0.12 * (8.0 * ang + ph3).sin();
                let eff_r = (r * lobe).max(1.5);
                let tooth = paper_tooth(x as f32, y as f32, seed ^ 0x51C3);
                let sdf = dist - eff_r + (tooth - 0.5) * (r * 0.26).min(3.2);
                if sdf > 1.4 {
                    continue;
                }
                let mask = smoothstep(1.3, -1.2, sdf);
                // Soft bell-shaped pigment load so center merges smoothly into neighbors.
                let radial_soft = (1.0 - (dist / (eff_r * 1.15)).powi(2)).clamp(0.18, 1.0);
                let wgt = mask * density * radial_soft;
                let idx = (y as usize) * self.w + (x as usize);
                self.wet_mask[idx] = self.wet_mask[idx].max(mask);
                self.pig_r[idx] += cr * wgt;
                self.pig_g[idx] += cg * wgt;
                self.pig_b[idx] += cb * wgt;
                self.weight[idx] += wgt;
            }
        }
    }

    /// Wet-on-wet capillary diffusion strictly INSIDE the wet silhouette (`wet_mask > 0.04`).
    /// Eliminates dried stamp edges inside the wash while keeping the outer silhouette crisp!
    fn diffuse_wet_on_wet(&mut self, passes: usize) {
        let w = self.w;
        let h = self.h;
        let n = w * h;
        let mut r_cur = vec![0.0f32; n];
        let mut g_cur = vec![0.0f32; n];
        let mut b_cur = vec![0.0f32; n];
        let mut d_cur = vec![0.0f32; n];
        for i in 0..n {
            if self.weight[i] > 1e-5 {
                let inv = 1.0 / self.weight[i];
                r_cur[i] = self.pig_r[i] * inv;
                g_cur[i] = self.pig_g[i] * inv;
                b_cur[i] = self.pig_b[i] * inv;
                d_cur[i] = self.weight[i].min(2.6);
            }
        }

        let mut r_tmp = vec![0.0f32; n];
        let mut g_tmp = vec![0.0f32; n];
        let mut b_tmp = vec![0.0f32; n];
        let mut d_tmp = vec![0.0f32; n];
        let k_weights = [0.12f32, 0.22, 0.32, 0.22, 0.12];

        for _ in 0..passes {
            // Horizontal pass constrained strictly to wet pixels.
            for y in 0..h {
                let row = y * w;
                for x in 0..w {
                    let idx = row + x;
                    if self.wet_mask[idx] < 0.04 {
                        r_tmp[idx] = r_cur[idx];
                        g_tmp[idx] = g_cur[idx];
                        b_tmp[idx] = b_cur[idx];
                        d_tmp[idx] = d_cur[idx];
                        continue;
                    }
                    let mut sr = 0.0f32;
                    let mut sg = 0.0f32;
                    let mut sb = 0.0f32;
                    let mut sd = 0.0f32;
                    let mut sw = 0.0f32;
                    for (ki, &kw) in k_weights.iter().enumerate() {
                        let nx = (x as i32 + ki as i32 - 2).clamp(0, w as i32 - 1) as usize;
                        let nidx = row + nx;
                        let wm = self.wet_mask[nidx];
                        if wm > 0.04 {
                            let eff = kw * wm;
                            sr += r_cur[nidx] * eff;
                            sg += g_cur[nidx] * eff;
                            sb += b_cur[nidx] * eff;
                            sd += d_cur[nidx] * eff;
                            sw += eff;
                        }
                    }
                    if sw > 1e-5 {
                        r_tmp[idx] = sr / sw;
                        g_tmp[idx] = sg / sw;
                        b_tmp[idx] = sb / sw;
                        d_tmp[idx] = sd / sw;
                    }
                }
            }
            // Vertical pass constrained strictly to wet pixels.
            for y in 0..h {
                for x in 0..w {
                    let idx = y * w + x;
                    if self.wet_mask[idx] < 0.04 {
                        r_cur[idx] = r_tmp[idx];
                        g_cur[idx] = g_tmp[idx];
                        b_cur[idx] = b_tmp[idx];
                        d_cur[idx] = d_tmp[idx];
                        continue;
                    }
                    let mut sr = 0.0f32;
                    let mut sg = 0.0f32;
                    let mut sb = 0.0f32;
                    let mut sd = 0.0f32;
                    let mut sw = 0.0f32;
                    for (ki, &kw) in k_weights.iter().enumerate() {
                        let ny = (y as i32 + ki as i32 - 2).clamp(0, h as i32 - 1) as usize;
                        let nidx = ny * w + x;
                        let wm = self.wet_mask[nidx];
                        if wm > 0.04 {
                            let eff = kw * wm;
                            sr += r_tmp[nidx] * eff;
                            sg += g_tmp[nidx] * eff;
                            sb += b_tmp[nidx] * eff;
                            sd += d_tmp[nidx] * eff;
                            sw += eff;
                        }
                    }
                    if sw > 1e-5 {
                        r_cur[idx] = sr / sw;
                        g_cur[idx] = sg / sw;
                        b_cur[idx] = sb / sw;
                        d_cur[idx] = sd / sw;
                    }
                }
            }
        }

        // Write diffused pigments back.
        for i in 0..n {
            if self.wet_mask[i] >= 0.04 {
                self.weight[i] = d_cur[i];
                self.pig_r[i] = r_cur[i] * d_cur[i];
                self.pig_g[i] = g_cur[i] * d_cur[i];
                self.pig_b[i] = b_cur[i] * d_cur[i];
            }
        }
    }

    /// Bake diffused wet-on-wet watercolor pool to RGBA with subtle granulation strictly at
    /// the OUTER wet-to-dry paper boundary (zero harsh dried seams inside the wash!).
    fn bake_to_rgba(&self, seed: u32) -> Vec<u8> {
        let w = self.w;
        let h = self.h;
        let mut out = vec![0u8; w * h * 4];
        for y in 0..h {
            let ym = y.saturating_sub(2);
            let yp = (y + 2).min(h - 1);
            for x in 0..w {
                let idx = y * w + x;
                let wm = self.wet_mask[idx];
                if wm <= 0.02 || self.weight[idx] <= 1e-5 {
                    continue;
                }
                let xm = x.saturating_sub(2);
                let xp = (x + 2).min(w - 1);
                let nb_wet = 0.25
                    * (self.wet_mask[ym * w + x]
                        + self.wet_mask[yp * w + x]
                        + self.wet_mask[y * w + xm]
                        + self.wet_mask[y * w + xp]);
                // Only true outer silhouette edges (touching dry paper!) get gentle capillary rim pooling.
                let outer_rim = ((wm - nb_wet) * 1.45).clamp(0.0, 1.0);
                let inv = 1.0 / self.weight[idx];
                let mut r = (self.pig_r[idx] * inv).clamp(0.0, 1.0);
                let mut g = (self.pig_g[idx] * inv).clamp(0.0, 1.0);
                let mut b = (self.pig_b[idx] * inv).clamp(0.0, 1.0);

                // Very subtle outer capillary darkening (14% max) + paper granulation.
                let rim_dark = 1.0 - outer_rim * 0.14;
                r *= rim_dark;
                g *= rim_dark;
                b *= rim_dark;

                let tooth = paper_tooth(x as f32, y as f32, seed ^ 0x9E21);
                // Beer-Lambert-style translucent watercolor density curve: luminous thin washes, richer deep zones.
                let conc = 1.0 - (-self.weight[idx] * 0.92).exp();
                let grain_mod = 0.84 + 0.16 * tooth;
                let alpha = (wm * (0.28 + 0.68 * conc) * grain_mod * (1.0 + outer_rim * 0.12))
                    .clamp(0.0, 0.96);

                let oi = idx * 4;
                out[oi] = (r * 255.0).round().clamp(0.0, 255.0) as u8;
                out[oi + 1] = (g * 255.0).round().clamp(0.0, 255.0) as u8;
                out[oi + 2] = (b * 255.0).round().clamp(0.0, 255.0) as u8;
                out[oi + 3] = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
        out
    }
}

/// Stamp a delicate soft-edged botanical finishing leaf fleck (dry-on-wet accent, no harsh dark ring).
fn stamp_crisp_accent_leaf(
    buf: &mut [u8],
    w: usize,
    h: usize,
    cx: f32,
    cy: f32,
    radius: f32,
    color: Rgba8,
    alpha: f32,
    seed: u32,
) {
    let r = radius.clamp(1.8, 22.0);
    let pad = (r * 1.45).ceil() as i32;
    let x0 = (cx.floor() as i32 - pad).max(0);
    let x1 = (cx.ceil() as i32 + pad).min(w as i32 - 1);
    let y0 = (cy.floor() as i32 - pad).max(0);
    let y1 = (cy.ceil() as i32 + pad).min(h as i32 - 1);

    let ph1 = hash2d(seed as i32, 3, 19) * std::f32::consts::TAU;
    let ph2 = hash2d(seed as i32, 7, 37) * std::f32::consts::TAU;
    let stretch = 0.65 + hash2d(seed as i32, 23, 91) * 0.65;
    let rot = hash2d(seed as i32, 31, 101) * std::f32::consts::TAU;
    let (srot, crot) = rot.sin_cos();

    for y in y0..=y1 {
        let dy = (y as f32 + 0.5) - cy;
        for x in x0..=x1 {
            let dx = (x as f32 + 0.5) - cx;
            let lx = (dx * crot - dy * srot) * stretch;
            let ly = dx * srot + dy * crot;
            let dist = lx.hypot(ly);
            if dist > r * 1.4 {
                continue;
            }
            let ang = ly.atan2(lx);
            let lobe = 1.0 + 0.28 * (3.0 * ang + ph1).sin() + 0.16 * (5.0 * ang + ph2).cos();
            let eff_r = (r * lobe).max(1.2);
            let tooth = paper_tooth(x as f32, y as f32, seed ^ 0x51C3);
            let sdf = dist - eff_r + (tooth - 0.5) * 2.0;
            if sdf > 1.2 {
                continue;
            }
            let edge_mask = smoothstep(1.2, -1.0, sdf);
            let a = (alpha * edge_mask * (0.78 + 0.22 * tooth)).clamp(0.0, 0.90);
            put_pixel_glaze(buf, w, h, x, y, color, a);
        }
    }
}

fn draw_dashed_aa_line(
    buf: &mut [u8],
    w: usize,
    h: usize,
    a: [f32; 2],
    b: [f32; 2],
    color: Rgba8,
    alpha: f32,
    thickness: f32,
    dash_on: f32,
    dash_off: f32,
) {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = dx.hypot(dy);
    if len < 0.5 {
        return;
    }
    let period = (dash_on + dash_off).max(2.0);
    let mut d = 0.0f32;
    while d < len {
        let d1 = (d + dash_on).min(len);
        let t0 = d / len;
        let t1 = d1 / len;
        draw_aa_line(
            buf,
            w,
            h,
            [a[0] + dx * t0, a[1] + dy * t0],
            [a[0] + dx * t1, a[1] + dy * t1],
            color,
            alpha,
            thickness,
        );
        d += period;
    }
}

fn draw_aa_line_ztested(
    buf: &mut [u8],
    w: usize,
    h: usize,
    a: [f32; 2],
    b: [f32; 2],
    z0: f32,
    z1: f32,
    gbuf_hi: &[GPixel],
    sw: usize,
    sh: usize,
    color: Rgba8,
    alpha: f32,
    thickness: f32,
) {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = dx.hypot(dy);
    if len < 0.5 {
        return;
    }
    let steps = (len * 1.6).ceil() as i32;
    let r = (thickness * 0.5).max(0.55);
    let ir = (r + 1.0).ceil() as i32;
    // Perspective Z in [0,1] compresses tightly near 0.96..0.99; use a tight 0.0005 bias
    // and check the 3×3 neighborhood at 2× G-buffer resolution so true silhouettes pass cleanly
    // while buried back ears/neck caps are 100% occluded!
    let z_bias = 0.00055f32;
    for s in 0..=steps {
        let t = s as f32 / steps as f32;
        let cx = a[0] + dx * t;
        let cy = a[1] + dy * t;
        let z = z0 + (z1 - z0) * t;
        let hx = (cx * 2.0).round() as i32;
        let hy = (cy * 2.0).round() as i32;
        if hx < 0 || hy < 0 || hx >= sw as i32 || hy >= sh as i32 {
            continue;
        }
        let mut visible = false;
        for oy in -1..=1 {
            let ny = (hy + oy).clamp(0, sh as i32 - 1) as usize;
            for ox in -1..=1 {
                let nx = (hx + ox).clamp(0, sw as i32 - 1) as usize;
                let g = gbuf_hi[ny * sw + nx];
                if !g.hit || z <= g.depth + z_bias {
                    visible = true;
                    break;
                }
            }
            if visible {
                break;
            }
        }
        if !visible {
            continue;
        }
        let ix0 = (cx.floor() as i32 - ir).max(0);
        let ix1 = (cx.ceil() as i32 + ir).min(w as i32 - 1);
        let iy0 = (cy.floor() as i32 - ir).max(0);
        let iy1 = (cy.ceil() as i32 + ir).min(h as i32 - 1);
        for y in iy0..=iy1 {
            for x in ix0..=ix1 {
                let d = ((x as f32 + 0.5) - cx).hypot((y as f32 + 0.5) - cy);
                let cov = smoothstep(r + 0.65, (r - 0.35).max(0.0), d);
                if cov > 0.01 {
                    put_pixel_over(buf, w, h, x, y, color, alpha * cov);
                }
            }
        }
    }
}

fn draw_aa_line(
    buf: &mut [u8],
    w: usize,
    h: usize,
    a: [f32; 2],
    b: [f32; 2],
    color: Rgba8,
    alpha: f32,
    thickness: f32,
) {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = dx.hypot(dy);
    if len < 0.5 {
        return;
    }
    let steps = (len * 1.4).ceil() as i32;
    let r = (thickness * 0.5).max(0.55);
    let ir = (r + 1.0).ceil() as i32;
    for s in 0..=steps {
        let t = s as f32 / steps as f32;
        let cx = a[0] + dx * t;
        let cy = a[1] + dy * t;
        let ix0 = (cx.floor() as i32 - ir).max(0);
        let ix1 = (cx.ceil() as i32 + ir).min(w as i32 - 1);
        let iy0 = (cy.floor() as i32 - ir).max(0);
        let iy1 = (cy.ceil() as i32 + ir).min(h as i32 - 1);
        for y in iy0..=iy1 {
            for x in ix0..=ix1 {
                let d = ((x as f32 + 0.5) - cx).hypot((y as f32 + 0.5) - cy);
                let cov = smoothstep(r + 0.65, (r - 0.35).max(0.0), d);
                if cov > 0.01 {
                    put_pixel_over(buf, w, h, x, y, color, alpha * cov);
                }
            }
        }
    }
}

fn downsample_rgba_2x(src: &[u8], w: usize, h: usize) -> Vec<u8> {
    let sw = w * 2;
    let mut dst = vec![0u8; w * h * 4];
    for y in 0..h {
        let sy = y * 2;
        for x in 0..w {
            let sx = x * 2;
            let mut pr = 0.0f32;
            let mut pg = 0.0f32;
            let mut pb = 0.0f32;
            let mut pa = 0.0f32;
            for dy in 0..2 {
                let row = (sy + dy) * sw;
                for dx in 0..2 {
                    let i = (row + sx + dx) * 4;
                    let a = src[i + 3] as f32 / 255.0;
                    pr += (src[i] as f32 / 255.0) * a;
                    pg += (src[i + 1] as f32 / 255.0) * a;
                    pb += (src[i + 2] as f32 / 255.0) * a;
                    pa += a;
                }
            }
            let out_a = pa * 0.25;
            let di = (y * w + x) * 4;
            if out_a > 1e-4 {
                let inv = 1.0 / pa;
                dst[di] = (pr * inv * 255.0).round().clamp(0.0, 255.0) as u8;
                dst[di + 1] = (pg * inv * 255.0).round().clamp(0.0, 255.0) as u8;
                dst[di + 2] = (pb * inv * 255.0).round().clamp(0.0, 255.0) as u8;
                dst[di + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    dst
}

fn rgba_to_tiled_bitmap(w: u32, h: u32, rgba: &[u8]) -> TiledBitmap {
    let mut bm = TiledBitmap::new();
    let ts = TILE_SIZE as usize;
    let tiles_x = (w as usize + ts - 1) / ts;
    let tiles_y = (h as usize + ts - 1) / ts;
    for ty in 0..tiles_y {
        for tx in 0..tiles_x {
            let mut tile = vec![0u8; ts * ts * 4];
            let mut any_opaque = false;
            let x0 = tx * ts;
            let y0 = ty * ts;
            let copy_w = (w as usize - x0).min(ts);
            let copy_h = (h as usize - y0).min(ts);
            for ly in 0..copy_h {
                let src_row = ((y0 + ly) * w as usize + x0) * 4;
                let dst_row = ly * ts * 4;
                let slice = &rgba[src_row..(src_row + copy_w * 4)];
                tile[dst_row..(dst_row + copy_w * 4)].copy_from_slice(slice);
                if !any_opaque && slice.chunks_exact(4).any(|p| p[3] > 0) {
                    any_opaque = true;
                }
            }
            if any_opaque {
                bm.tiles.insert((tx as i32, ty as i32), tile);
            }
        }
    }
    bm
}

fn push_rgba_layer(
    doc: &mut DesignDocument,
    name: &str,
    w: u32,
    h: u32,
    rgba: &[u8],
    blend: BlendMode,
    opacity: f32,
    visible: bool,
) {
    let bm = rgba_to_tiled_bitmap(w, h, rgba);
    let mut node = DesignNode::new(name, NodeKind::Raster { bitmap: bm });
    node.blend_mode = blend;
    node.opacity = opacity.clamp(0.0, 1.0);
    node.visible = visible;
    doc.layers.push(node);
}

fn push_step_bookmark(doc: &mut DesignDocument, title: &str, principle: &str) -> Result<()> {
    let max_dim = doc.artboard.width.max(doc.artboard.height).max(1.0);
    let scale = (560.0 / max_dim).clamp(0.25, 1.0);
    let png = export_png(doc, scale)?;
    let sw = (doc.artboard.width * scale).round().max(1.0) as u32;
    let sh = (doc.artboard.height * scale).round().max(1.0) as u32;
    doc.steps.push(DesignStepBookmark {
        title: title.to_owned(),
        principle: principle.to_owned(),
        png_base64: B64.encode(&png),
        width: sw,
        height: sh,
    });
    Ok(())
}

/// Render a full `Scene3D` directly into editable painterly layers & textbook steps inside `doc`.
pub fn render_scene3d_to_doc(
    doc: &mut DesignDocument,
    scene: &Scene3D,
    clear_existing: bool,
) -> Result<Render3DReport> {
    let w = doc.artboard.width.round().clamp(64.0, 2048.0) as usize;
    let h = doc.artboard.height.round().clamp(64.0, 2048.0) as usize;
    let aspect = w as f32 / h as f32;

    if clear_existing {
        doc.layers.clear();
        doc.steps.clear();
    }

    let view = Mat4::look_at(scene.camera.eye, scene.camera.target, scene.camera.up);
    let proj = Mat4::perspective(scene.camera.fov_y_deg, aspect, 0.1, 80.0);
    let vp = proj.mul_mat(&view);
    let key_dir = scene.light.key_dir.normalize();
    let rim_dir = scene.light.rim_dir.normalize();

    let force_smooth = scene.style == Render3DStyle::CharcoalRealistic;
    let tris = build_triangles(&scene.mesh, force_smooth);
    let bounds = scene
        .mesh
        .bounds()
        .unwrap_or((Vec3::new(-1.0, -1.0, -1.0), Vec3::new(1.0, 1.0, 1.0)));

    let shadow_size = 512usize;
    let (shadow_vp, shadow_map) = if !tris.is_empty() && scene.light.shadow_strength > 0.01 {
        build_shadow_map(&tris, bounds, key_dir, shadow_size)
    } else {
        (Mat4::IDENTITY, vec![1.0f32; shadow_size * shadow_size])
    };

    // 2×2 Supersampled G-Buffer (`sw × sh`) for razor-smooth anti-aliased 3D silhouettes,
    // nose/jaw/facet edges, and fine tree twigs (eliminating 1× pixel stair-stepping!).
    let sw = w * 2;
    let sh = h * 2;
    let gbuf_hi = rasterize_gbuffer(&tris, &vp, sw, sh);

    // Precompute screen-space crevice occlusion on the 2×2 supersampled G-buffer.
    let mut ao_hi = vec![1.0f32; sw * sh];
    for y in 3..(sh.saturating_sub(3)) {
        for x in 3..(sw.saturating_sub(3)) {
            let c = gbuf_hi[y * sw + x];
            if !c.hit {
                continue;
            }
            let mut occ = 0.0f32;
            let offsets = [(-3i32, 0), (3, 0), (0, -3), (0, 3), (-3, -3), (3, 3), (-3, 3), (3, -3)];
            for (dx, dy) in offsets {
                let n = gbuf_hi[(y as i32 + dy) as usize * sw + (x as i32 + dx) as usize];
                if n.hit {
                    let dz = c.depth - n.depth;
                    if dz > 0.0005 && dz < 0.018 {
                        occ += (dz / 0.018).min(1.0);
                    }
                    let nd = 1.0 - c.normal.dot(n.normal).clamp(-1.0, 1.0);
                    if nd > 0.35 && dz > -0.002 {
                        occ += (nd - 0.35) * 0.45;
                    }
                }
            }
            ao_hi[y * sw + x] = (1.0 - (occ / 8.0) * 0.72).clamp(0.32, 1.0);
        }
    }

    // Build crisp 3D silhouette & planar crease wireframe buffer (shared across styles!)
    // plus lighting-modulated graphite pencil crease lines for Image 1 `CharcoalPlanar`!
    let mut wire_rgba = vec![0u8; w * h * 4];
    let mut pencil_crease_rgba = vec![0u8; w * h * 4];
    let build_pencil_creases = scene.crease_lines
        && matches!(scene.style, Render3DStyle::CharcoalPlanar | Render3DStyle::CharcoalRealistic);
    {
        let wire_col = match scene.style {
            Render3DStyle::OriGlow => Rgba8::rgb(120, 225, 240),
            Render3DStyle::ClayWireframe => Rgba8::rgb(37, 99, 235),
            _ => Rgba8::rgb(52, 88, 168),
        };
        let graphite_col = Rgba8::rgb(42, 39, 36);
        // Collect unique mesh edges with adjacent face normals to draw clean silhouette + crease lines.
        let mut edge_faces: HashMap<(u32, u32), Vec<(Vec3, bool)>> = HashMap::new();
        for f in &scene.mesh.faces {
            if f.indices.len() < 3 {
                continue;
            }
            let a = scene.mesh.vertices[f.indices[0] as usize];
            let b = scene.mesh.vertices[f.indices[1] as usize];
            let c = scene.mesh.vertices[f.indices[2] as usize];
            let fn_ = (b - a).cross(c - a);
            if fn_.len_sq() < 1e-10 {
                continue;
            }
            let fn_ = fn_.normalize();
            let centroid = (a + b + c) * (1.0 / 3.0);
            let front = fn_.dot(scene.camera.eye - centroid) > 0.0;
            let n = f.indices.len();
            for i in 0..n {
                let u = f.indices[i];
                let v = f.indices[(i + 1) % n];
                let key = if u < v { (u, v) } else { (v, u) };
                edge_faces.entry(key).or_default().push((fn_, front));
            }
        }
        for ((u, v), adj) in edge_faces {
            let any_front = adj.iter().any(|&(_, fr)| fr);
            if !any_front {
                continue;
            }
            let is_silhouette = adj.len() == 1 || adj.iter().any(|&(_, fr)| !fr);
            let dihedral = if adj.len() >= 2 {
                adj[0].0.dot(adj[1].0)
            } else {
                0.0
            };
            let is_crease = adj.len() >= 2 && dihedral < 0.965;
            if !is_silhouette && !is_crease {
                continue;
            }
            let Some(p0) = vp.project(scene.mesh.vertices[u as usize]) else { continue };
            let Some(p1) = vp.project(scene.mesh.vertices[v as usize]) else { continue };
            let s0 = [(p0[0] * 0.5 + 0.5) * w as f32, (0.5 - p0[1] * 0.5) * h as f32];
            let s1 = [(p1[0] * 0.5 + 0.5) * w as f32, (0.5 - p1[1] * 0.5) * h as f32];
            let alpha = if is_silhouette { 0.72 } else { 0.36 };
            let thick = if is_silhouette { 1.35 } else { 0.9 };
            draw_aa_line_ztested(
                &mut wire_rgba,
                w,
                h,
                s0,
                s1,
                p0[2],
                p1[2],
                &gbuf_hi,
                sw,
                sh,
                wire_col,
                alpha,
                thick,
            );

            if build_pencil_creases {
                // Academy lighting-modulated pencil edges: bright sunlit borders dissolve into the
                // hatched background (never cartoon cel-shaded outlines!), while shadow-side turns
                // retain crisp delicate graphite accents.
                let avg_lit = adj
                    .iter()
                    .map(|(fn_, _)| (fn_.dot(key_dir) * 0.5 + 0.5).clamp(0.0, 1.0))
                    .sum::<f32>()
                    / adj.len().max(1) as f32;
                let shadow_boost = (1.0 - avg_lit).clamp(0.0, 1.0);
                if scene.style == Render3DStyle::CharcoalPlanar {
                    let sharp = ((0.96 - dihedral) / 0.55).clamp(0.15, 1.0);
                    let pa = if is_silhouette {
                        (0.04 + 0.38 * shadow_boost * shadow_boost).clamp(0.03, 0.42)
                    } else if dihedral < 0.945 {
                        (0.06 + 0.32 * sharp * shadow_boost).clamp(0.04, 0.38)
                    } else {
                        0.0
                    };
                    if pa > 0.05 {
                        let pt = if is_silhouette { 0.95 } else { 0.82 };
                        draw_aa_line_ztested(
                            &mut pencil_crease_rgba,
                            w,
                            h,
                            s0,
                            s1,
                            p0[2],
                            p1[2],
                            &gbuf_hi,
                            sw,
                            sh,
                            graphite_col,
                            pa,
                            pt,
                        );
                    }
                } else if is_silhouette {
                    // Ultra-subtle graphite contour only on shadow-side silhouette of realistic plaster.
                    let pa = (0.02 + 0.28 * shadow_boost * shadow_boost).clamp(0.0, 0.30);
                    if pa > 0.05 {
                        draw_aa_line_ztested(
                            &mut pencil_crease_rgba,
                            w,
                            h,
                            s0,
                            s1,
                            p0[2],
                            p1[2],
                            &gbuf_hi,
                            sw,
                            sh,
                            graphite_col,
                            pa,
                            0.85,
                        );
                    }
                }
            }
        }
    }

    let mut layers_created = Vec::new();
    let mut steps_recorded = 0usize;

    // Step 1: Structure wireframe preview bookmark if recording textbook steps.
    if scene.record_steps {
        push_rgba_layer(doc, "3D 结构透视层", w as u32, h as u32, &wire_rgba, BlendMode::Normal, 0.82, true);
        push_step_bookmark(
            doc,
            "01 3D 透视结构与分面拓扑",
            "先由 3D 几何投影锁定精确的透视、比例、轮廓线与分面转折棱，确保造型绝对端正不漂移。",
        )?;
        steps_recorded += 1;
        doc.layers.pop(); // Re-append on top at the end so structure layer always overlays cleanly!
    }

    match scene.style {
        Render3DStyle::CharcoalPlanar
        | Render3DStyle::CharcoalRealistic
        | Render3DStyle::ClayWireframe => {
            let is_clay = scene.style == Render3DStyle::ClayWireframe;
            let is_realistic = scene.style == Render3DStyle::CharcoalRealistic;

            // Layer 1: Academy background + optional 3D Shadow-Catcher Wall Cast Shadow!
            let mut bg_rgba = vec![0u8; w * h * 4];
            let bg_charcoal = Rgba8::rgb(72, 68, 64);
            let cam_fwd = (scene.camera.target - scene.camera.eye).normalize();
            let mut cam_right = cam_fwd.cross(scene.camera.up);
            if cam_right.len_sq() < 1e-6 {
                cam_right = cam_fwd.cross(Vec3::new(0.0, 0.0, 1.0));
            }
            cam_right = cam_right.normalize();
            let cam_up = cam_right.cross(cam_fwd);
            let tan_half = (scene.camera.fov_y_deg.to_radians() * 0.5).tan();
            let center3d = (bounds.0 + bounds.1) * 0.5;
            let ext_r = (bounds.1 - bounds.0).len().max(1.0) * 0.5;
            let wall_pt = center3d + cam_fwd * (ext_r * 0.55);
            let wall_n = -cam_fwd;

            // Pre-evaluate raw 3D wall cast shadow scalar mask and apply a fast 2-pass
            // separable penumbra blur so cast shadow edges fade softly like real charcoal
            // while preserving razor-sharp 30° pencil strokes inside the shadow.
            let mut raw_wall_shadow = vec![0.0f32; w * h];
            if scene.shadow_catcher && !tris.is_empty() && scene.light.shadow_strength > 0.01 {
                for y in 0..h {
                    let ndc_y = 1.0 - 2.0 * (y as f32 + 0.5) / h as f32;
                    for x in 0..w {
                        let ndc_x = 2.0 * (x as f32 + 0.5) / w as f32 - 1.0;
                        let ray_dir = (cam_fwd
                            + cam_right * (ndc_x * aspect * tan_half)
                            + cam_up * (ndc_y * tan_half))
                        .normalize();
                        let denom = ray_dir.dot(wall_n);
                        if denom.abs() > 1e-5 {
                            let t = (wall_pt - scene.camera.eye).dot(wall_n) / denom;
                            if t > 0.0 {
                                let hit = scene.camera.eye + ray_dir * t;
                                let lit_s = sample_shadow_pcf(
                                    &shadow_vp,
                                    &shadow_map,
                                    shadow_size,
                                    hit,
                                    wall_n,
                                    key_dir,
                                );
                                let dist_fade = (1.0 - ((hit - wall_pt).len() / (ext_r * 1.75)).powi(2))
                                    .clamp(0.0, 1.0);
                                raw_wall_shadow[y * w + x] =
                                    ((1.0 - lit_s) * dist_fade * 0.46).clamp(0.0, 0.48);
                            }
                        }
                    }
                }
            }
            let penumbra_r = ((w.min(h) as f32 * 0.012).round() as usize).clamp(3, 10);
            let soft_wall_shadow = if scene.shadow_catcher && !tris.is_empty() {
                let pass1 = blur_scalar_field(&raw_wall_shadow, w, h, penumbra_r);
                blur_scalar_field(&pass1, w, h, (penumbra_r / 2).max(2))
            } else {
                raw_wall_shadow
            };

            for y in 0..h {
                let ny = y as f32 / h as f32;
                for x in 0..w {
                    let nx = x as f32 / w as f32;
                    let idx = (y * w + x) * 4;
                    let wall_shadow = soft_wall_shadow[y * w + x];

                    if is_clay {
                        let grad = (0.07 + 0.07 * ny + wall_shadow * 0.55).clamp(0.0, 0.45);
                        bg_rgba[idx] = 178;
                        bg_rgba[idx + 1] = 186;
                        bg_rgba[idx + 2] = 198;
                        bg_rgba[idx + 3] = (grad * 255.0) as u8;
                    } else {
                        // Academy background tonal wash: stronger crisp 30° hatching behind the
                        // upper-left sunlit side so bright white plaster edges pop without outlines!
                        let border_fade = smoothstep(0.02, 0.14, nx)
                            * smoothstep(0.98, 0.84, nx)
                            * smoothstep(0.02, 0.12, ny)
                            * smoothstep(0.98, 0.82, ny);
                        let lit_side = (1.0 - nx * 1.05).clamp(0.0, 1.0) * (1.0 - ny * 0.62).clamp(0.0, 1.0);
                        let ambient = (lit_side * 0.34 * border_fade).clamp(0.0, 0.34);
                        let strength = (ambient + wall_shadow).clamp(0.0, 0.56);
                        let tooth = paper_tooth(x as f32, y as f32, scene.seed ^ 0xBB);
                        let hval = charcoal_hatch_val(x as f32, y as f32, -0.74, strength, scene.seed ^ 0xBB);
                        let soft_bg = ((hval * 0.84 + strength * 0.16) * (0.76 + 0.24 * tooth)).clamp(0.0, 0.54);
                        bg_rgba[idx] = bg_charcoal.r;
                        bg_rgba[idx + 1] = bg_charcoal.g;
                        bg_rgba[idx + 2] = bg_charcoal.b;
                        bg_rgba[idx + 3] = (soft_bg * 255.0).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
            push_rgba_layer(doc, "背景与墙面投影层", w as u32, h as u32, &bg_rgba, BlendMode::Normal, 1.0, true);
            layers_created.push("背景与墙面投影层".into());

            // Layer 2: Base silhouette + Binary Notan Shadow & full 3D planar charcoal body
            // rendered at 2×2 SSAA and box-downsampled for crisp anti-aliased nose/jaw/facet edges!
            let mut body_hi = vec![0u8; sw * sh * 4];
            let mut notan_hi = vec![0u8; sw * sh * 4];
            let paper = doc.artboard.background;
            let charcoal_mid = Rgba8::rgb(82, 78, 74);
            let charcoal_dark = Rgba8::rgb(30, 28, 27);

            for y in 0..sh {
                let ay = y as f32 * 0.5;
                for x in 0..sw {
                    let g = gbuf_hi[y * sw + x];
                    if !g.hit {
                        continue;
                    }
                    let ax = x as f32 * 0.5;
                    let ndotl = g.normal.dot(key_dir);
                    let shadow = if scene.light.shadow_strength > 0.01 && ndotl > 0.0 {
                        let s = sample_shadow_pcf(
                            &shadow_vp,
                            &shadow_map,
                            shadow_size,
                            g.world_pos,
                            g.normal,
                            key_dir,
                        );
                        1.0 - (1.0 - s) * scene.light.shadow_strength
                    } else {
                        1.0
                    };
                    let ao = ao_hi[y * sw + x];
                    let direct = ndotl.max(0.0) * scene.light.key_intensity * shadow;
                    let view_dir = (scene.camera.eye - g.world_pos).normalize();
                    let rim = (1.0 - g.normal.dot(view_dir).abs()).powf(1.8) * (-ndotl).max(0.0) * 0.16;
                    let fill = scene.light.fill_intensity * (0.5 + 0.5 * g.normal.y) * ao;
                    let lit = (direct + fill + rim).clamp(0.0, 1.0) * (0.45 + 0.55 * ao);

                    let idx = (y * sw + x) * 4;
                    if is_clay {
                        let base = scene
                            .materials
                            .get(g.material as usize)
                            .map(|m| m.base_color)
                            .unwrap_or(Rgba8::rgb(225, 224, 220));
                        let k = 0.22 + 0.78 * lit;
                        body_hi[idx] = (base.r as f32 * k).round().clamp(0.0, 255.0) as u8;
                        body_hi[idx + 1] = (base.g as f32 * k).round().clamp(0.0, 255.0) as u8;
                        body_hi[idx + 2] = (base.b as f32 * k).round().clamp(0.0, 255.0) as u8;
                        body_hi[idx + 3] = 255;
                    } else {
                        let hatch_ang = -0.78 + (g.normal.x * 0.20 - g.normal.y * 0.10);
                        // Emphasize the academic core-shadow terminator (`ndotl ≈ 0.05`) while
                        // letting shadow-side bounce light breathe softly.
                        let core_boost = (-((ndotl - 0.06) / 0.22).powi(2)).exp()
                            * if is_realistic { 0.14 } else { 0.08 };
                        let darkness = (((0.88 - lit) / 0.88).clamp(0.0, 1.0).powf(1.22) * 0.88 + core_boost)
                            .clamp(0.0, 0.94);
                        let tooth = paper_tooth(ax, ay, scene.seed ^ 0x4123);
                        // Use continuous plane-coherent seed (never per-triangle confetti!) so long
                        // 30° pencil strokes flow seamlessly across coplanar cube faces & smooth spheres.
                        let plane_seed = if is_realistic {
                            scene.seed ^ 0x31
                        } else {
                            let qx = (g.normal.x * 3.0).round() as i32 as u32;
                            let qy = (g.normal.y * 3.0).round() as i32 as u32;
                            let qz = (g.normal.z * 3.0).round() as i32 as u32;
                            scene.seed ^ qx.wrapping_mul(374761393) ^ qy.wrapping_mul(668265263) ^ qz.wrapping_mul(2147483647)
                        };
                        let hval = charcoal_hatch_val(
                            ax,
                            ay,
                            hatch_ang,
                            darkness,
                            plane_seed,
                        );
                        let chamois = darkness * (0.76 + 0.24 * tooth);
                        let tone = if is_realistic {
                            (hval * 0.72 + chamois * 0.28).clamp(0.0, 0.94)
                        } else {
                            (hval * 0.82 + chamois * 0.18).clamp(0.0, 0.94)
                        };
                        let ink = lerp_rgb(charcoal_mid, charcoal_dark, smoothstep(0.32, 0.84, darkness));
                        let final_col = lerp_rgb(paper, ink, tone);
                        body_hi[idx] = final_col.r;
                        body_hi[idx + 1] = final_col.g;
                        body_hi[idx + 2] = final_col.b;
                        body_hi[idx + 3] = 255;

                        let notan_dark = if lit < 0.42 { 0.62 } else { 0.04 };
                        let nh = charcoal_hatch_val(ax, ay, -0.78, notan_dark, scene.seed);
                        let nc = lerp_rgb(paper, charcoal_dark, nh);
                        notan_hi[idx] = nc.r;
                        notan_hi[idx + 1] = nc.g;
                        notan_hi[idx + 2] = nc.b;
                        notan_hi[idx + 3] = 255;
                    }
                }
            }
            let body_rgba = downsample_rgba_2x(&body_hi, w, h);
            let notan_rgba = downsample_rgba_2x(&notan_hi, w, h);

            if scene.record_steps && !is_clay {
                push_rgba_layer(doc, "3D 黑白二分铺底", w as u32, h as u32, &notan_rgba, BlendMode::Normal, 1.0, true);
                push_step_bookmark(
                    doc,
                    "02 黑白灰二分与投影大关系",
                    "由 3D 强侧光与真实投影图瞬间切出受光亮部与背光暗部，奠定雕塑级黑白大框架。",
                )?;
                steps_recorded += 1;
                doc.layers.pop();
            }

            let main_name = if is_clay {
                "3D 白模光影层"
            } else if is_realistic {
                "3D 写实炭笔主体"
            } else {
                "3D 炭笔分面主体"
            };
            push_rgba_layer(doc, main_name, w as u32, h as u32, &body_rgba, BlendMode::Normal, 1.0, true);
            layers_created.push(main_name.into());

            if build_pencil_creases {
                push_rgba_layer(
                    doc,
                    "铅笔结构棱线层",
                    w as u32,
                    h as u32,
                    &pencil_crease_rgba,
                    BlendMode::Multiply,
                    0.92,
                    true,
                );
                layers_created.push("铅笔结构棱线层".into());
            }

            if scene.record_steps {
                let (st_title, st_prin) = if is_realistic {
                    (
                        "03 写实高模炭笔光影与交界线",
                        "平滑插值法线强化明暗交界线转折、保留柔和暗部反光与墙面投影，还原经典学院石膏写实素描。",
                    )
                } else {
                    (
                        "03 几何切面炭笔排线与铅笔折棱",
                        "按每个 3D 分面朝向铺 30° 炭笔排线，叠加轻重有节奏的铅笔折棱线与真实墙面投影。",
                    )
                };
                push_step_bookmark(doc, st_title, st_prin)?;
                steps_recorded += 1;
            }
        }

        Render3DStyle::WatercolorPainterly => {
            // Layer 1: Subtle Cold-Press Cotton Watercolor Paper Texture across artboard.
            let mut paper_rgba = vec![0u8; w * h * 4];
            for y in 0..h {
                for x in 0..w {
                    let t = paper_tooth(x as f32, y as f32, scene.seed ^ 0x7711);
                    let shade = ((0.5 - t).max(0.0) * 0.16).clamp(0.0, 0.12);
                    let idx = (y * w + x) * 4;
                    paper_rgba[idx] = 158;
                    paper_rgba[idx + 1] = 152;
                    paper_rgba[idx + 2] = 142;
                    paper_rgba[idx + 3] = (shade * 255.0).round() as u8;
                }
            }
            push_rgba_layer(doc, "冷压水彩纸肌理", w as u32, h as u32, &paper_rgba, BlendMode::Multiply, 0.85, true);
            layers_created.push("冷压水彩纸肌理".into());

            // Project & sort all 3D foliage dabs back-to-front by camera depth!
            struct ProjDab {
                sx: f32,
                sy: f32,
                depth: f32,
                screen_r: f32,
                lit: f32,
                dab: LeafDab3D,
            }
            let focal_px = (h as f32 * 0.5) / (scene.camera.fov_y_deg.to_radians() * 0.5).tan();
            let mut proj_dabs: Vec<ProjDab> = Vec::with_capacity(scene.mesh.foliage.len());
            for &dab in &scene.mesh.foliage {
                let Some(p) = vp.project(dab.pos) else { continue };
                let sx = (p[0] * 0.5 + 0.5) * w as f32;
                let sy = (0.5 - p[1] * 0.5) * h as f32;
                let sr = (dab.radius * focal_px / p[3].max(0.2)).clamp(2.2, 60.0);
                let ndotl = (dab.normal.dot(key_dir) * 0.5 + 0.5).clamp(0.0, 1.0);
                let lit = (ndotl * 0.62 + dab.crown_t * 0.38).clamp(0.0, 1.0);
                proj_dabs.push(ProjDab {
                    sx,
                    sy,
                    depth: p[2],
                    screen_r: sr,
                    lit,
                    dab,
                });
            }
            // Back-to-front sorting (`larger depth` painted first).
            proj_dabs.sort_by(|a, b| b.depth.total_cmp(&a.depth));

            // True physical Wet-on-Wet watercolor fields (back-of-trunk pool + front-of-trunk pool)
            // so sunlit gold, amber, burnt sienna, and olive-umber bleed seamlessly into each other
            // with ZERO harsh internal dab rings, plus a sparse layer of crisp finishing leaf flecks!
            let mut back_pool = WetPigmentField::new(w, h);
            let mut front_pool = WetPigmentField::new(w, h);
            let mut lit_preview_pool = WetPigmentField::new(w, h);
            let mut crisp_accents = vec![0u8; w * h * 4];

            let default_pal = Material3D::autumn_foliage().palette.unwrap();
            for (di, pd) in proj_dabs.iter().enumerate() {
                let pal = scene
                    .materials
                    .get(pd.dab.material)
                    .and_then(|m| m.palette)
                    .unwrap_or(default_pal);
                let jitter = (hash2d(pd.dab.seed as i32, 5, 11) - 0.5) * 0.14;
                let lit_j = (pd.lit.powf(0.80) + jitter).clamp(0.0, 1.0);
                let col = sample_palette_4(&pal, lit_j);

                let cx_i = ((pd.sx * 2.0).round() as i32).clamp(0, sw as i32 - 1) as usize;
                let cy_i = ((pd.sy * 2.0).round() as i32).clamp(0, sh as i32 - 1) as usize;
                let trunk_g = gbuf_hi[cy_i * sw + cx_i];
                let behind_trunk = trunk_g.hit && pd.depth > trunk_g.depth;

                let wetness = scene.wetness.clamp(0.0, 1.0);
                let density = if lit_j > 0.56 {
                    0.94
                } else if lit_j > 0.32 {
                    1.28
                } else {
                    2.35
                };
                if behind_trunk {
                    back_pool.deposit_leaf_dab(pd.sx, pd.sy, pd.screen_r, col, density, pd.dab.seed);
                } else {
                    front_pool.deposit_leaf_dab(pd.sx, pd.sy, pd.screen_r, col, density, pd.dab.seed);
                }
                if lit_j >= 0.44 {
                    lit_preview_pool.deposit_leaf_dab(
                        pd.sx,
                        pd.sy,
                        pd.screen_r,
                        sample_palette_4(&pal, (lit_j + 0.18).clamp(0.0, 1.0)),
                        0.76,
                        pd.dab.seed,
                    );
                }
                // Balanced dry-on-damp botanical leaf flecks (more crisp brushwork at drier wetness!).
                let accent_stride = if wetness < 0.35 { 3 } else if wetness < 0.65 { 4 } else { 7 };
                let accent_alpha = (0.76 - wetness * 0.32).clamp(0.42, 0.80);
                if (di % accent_stride == 0 && (pd.screen_r < 16.0 || lit_j > 0.72 || lit_j < 0.34))
                    || (di % 3 == 0 && lit_j < 0.24)
                {
                    stamp_crisp_accent_leaf(
                        &mut crisp_accents,
                        w,
                        h,
                        pd.sx,
                        pd.sy,
                        pd.screen_r * 0.84,
                        col,
                        if lit_j < 0.28 { (accent_alpha + 0.12).min(0.86) } else { accent_alpha },
                        pd.dab.seed ^ 0xA1B2,
                    );
                }
            }

            // Controlled damp-on-damp pigment diffusion (`wetness = 0.42` -> 2 tight passes):
            // melts harsh overlapping stamp seams while keeping crisp tactile foliage texture!
            let wetness = scene.wetness.clamp(0.0, 1.0);
            let diff_passes = ((wetness * 4.5).round() as usize).clamp(1, 5);
            back_pool.diffuse_wet_on_wet(diff_passes.min(2));
            front_pool.diffuse_wet_on_wet(diff_passes);
            if scene.record_steps {
                lit_preview_pool.diffuse_wet_on_wet(diff_passes.min(2));
                let lit_rgba = lit_preview_pool.bake_to_rgba(scene.seed ^ 0x111);
                push_rgba_layer(doc, "01 亮部湿画法金黄底染", w as u32, h as u32, &lit_rgba, BlendMode::Normal, 0.92, true);
                push_step_bookmark(
                    doc,
                    "02 半湿画法亮黄底色晕染",
                    "在适度湿润的棉纸上铺出受光面明透的柠檬金黄水彩底色，保留自然破碎叶缘与透气孔隙。",
                )?;
                steps_recorded += 1;
                doc.layers.pop();
            }

            let back_rgba = back_pool.bake_to_rgba(scene.seed ^ 0x222);
            push_rgba_layer(doc, "01 远侧半湿水彩叶群", w as u32, h as u32, &back_rgba, BlendMode::Normal, 0.94, true);
            layers_created.push("01 远侧半湿水彩叶群".into());

            // 3D Dry-brush watercolor trunks, twigs & solid meshes rendered at 2×2 SSAA for zero jaggies!
            let mut trunk_hi = vec![0u8; sw * sh * 4];
            let bark_pal = Material3D::autumn_bark().palette.unwrap();
            for y in 0..sh {
                let ay = y as f32 * 0.5;
                for x in 0..sw {
                    let g = gbuf_hi[y * sw + x];
                    if !g.hit {
                        continue;
                    }
                    let ax = x as f32 * 0.5;
                    let mat = scene.materials.get(g.material as usize);
                    let pal = mat.and_then(|m| m.palette).unwrap_or(bark_pal);
                    let dry = mat.map(|m| m.dry_brush).unwrap_or(0.65);
                    let ndotl = (g.normal.dot(key_dir) * 0.5 + 0.5).clamp(0.0, 1.0);
                    let ao = ao_hi[y * sw + x];
                    let lit = (ndotl * 0.85 + 0.15) * ao;
                    let tooth = paper_tooth(ax, ay, scene.seed ^ 0x33AA);

                    let skip_threshold = dry * (0.20 + 0.48 * ndotl.powf(1.4));
                    let dry_alpha = smoothstep(skip_threshold - 0.12, skip_threshold + 0.18, tooth);
                    let col = sample_palette_4(&pal, lit);
                    let idx = (y * sw + x) * 4;
                    trunk_hi[idx] = col.r;
                    trunk_hi[idx + 1] = col.g;
                    trunk_hi[idx + 2] = col.b;
                    trunk_hi[idx + 3] = (dry_alpha * 242.0).round().clamp(0.0, 255.0) as u8;
                }
            }
            let trunk_rgba = downsample_rgba_2x(&trunk_hi, w, h);
            push_rgba_layer(doc, "02 枯笔飞白树干与细枝", w as u32, h as u32, &trunk_rgba, BlendMode::Normal, 0.96, true);
            layers_created.push("02 枯笔飞白树干与细枝".into());

            let front_rgba = front_pool.bake_to_rgba(scene.seed ^ 0x444);
            push_rgba_layer(doc, "03 半湿画法融合主叶群", w as u32, h as u32, &front_rgba, BlendMode::Normal, 0.95, true);
            layers_created.push("03 半湿画法融合主叶群".into());
            if scene.record_steps {
                push_step_bookmark(
                    doc,
                    "03 半湿画法色彩融合与树干穿插",
                    "控制水分让柠檬金、琥珀橙、焦赭与橄榄褐自然衔接而不糊成一团，树干枯笔飞白穿插其间。",
                )?;
                steps_recorded += 1;
            }

            push_rgba_layer(doc, "04 干画法碎叶笔触点睛", w as u32, h as u32, &crisp_accents, BlendMode::Normal, 0.92, true);
            layers_created.push("04 干画法碎叶笔触点睛".into());
            if scene.record_steps {
                push_step_bookmark(
                    doc,
                    "04 干画法碎叶笔触与水彩定稿",
                    "在半湿渐变底色上补足清脆的干笔碎叶与深橄榄褐暗部点睛，兼顾柔和过渡与灵动水彩笔触感。",
                )?;
                steps_recorded += 1;
            }
        }

        Render3DStyle::OriGlow => {
            // Layer 1: Luminous twilight gradient + soft volumetric shafts.
            let mut sky_rgba = vec![0u8; w * h * 4];
            let top_col = Rgba8::rgb(12, 24, 42);
            let mid_col = Rgba8::rgb(22, 58, 78);
            let glow_col = Rgba8::rgb(86, 198, 212);
            for y in 0..h {
                let ny = y as f32 / h as f32;
                for x in 0..w {
                    let nx = x as f32 / w as f32;
                    let base = lerp_rgb(top_col, mid_col, ny);
                    let shaft = ((nx * 0.72 - ny * 0.45 + 0.35).cos().max(0.0)).powf(5.0) * (1.0 - ny * 0.6);
                    let col = lerp_rgb(base, glow_col, (shaft * 0.45).clamp(0.0, 0.6));
                    let idx = (y * w + x) * 4;
                    sky_rgba[idx] = col.r;
                    sky_rgba[idx + 1] = col.g;
                    sky_rgba[idx + 2] = col.b;
                    sky_rgba[idx + 3] = 255;
                }
            }
            push_rgba_layer(doc, "远景夜光氛围层", w as u32, h as u32, &sky_rgba, BlendMode::Normal, 1.0, true);
            layers_created.push("远景夜光氛围层".into());

            // Layer 2: 3D Depth-fogged forms + crisp Fresnel rim lighting rendered at 2×2 SSAA!
            let mut body_hi = vec![0u8; sw * sh * 4];
            let fog_col = Rgba8::rgb(34, 88, 108);
            for y in 0..sh {
                for x in 0..sw {
                    let g = gbuf_hi[y * sw + x];
                    if !g.hit {
                        continue;
                    }
                    let mat = scene.materials.get(g.material as usize);
                    let base = mat.map(|m| m.base_color).unwrap_or(Rgba8::rgb(52, 86, 102));
                    let emissive = mat.map(|m| m.emissive).unwrap_or(0.0);
                    let ndotl = g.normal.dot(key_dir).max(0.0);
                    let view_dir = (scene.camera.eye - g.world_pos).normalize();
                    let fresnel = (1.0 - g.normal.dot(view_dir).abs()).powf(2.6);
                    let rim_mask = (g.normal.dot(rim_dir) * 0.5 + 0.5).clamp(0.0, 1.0);
                    let rim_glow = fresnel * (0.45 + 0.55 * rim_mask) * (0.55 + scene.light.rim_intensity);
                    let ao = ao_hi[y * sw + x];
                    let shade = (0.16 + 0.84 * ndotl * scene.light.key_intensity) * ao;
                    let lit_col = Rgba8::rgb(
                        (base.r as f32 * shade).round().clamp(0.0, 255.0) as u8,
                        (base.g as f32 * shade).round().clamp(0.0, 255.0) as u8,
                        (base.b as f32 * shade).round().clamp(0.0, 255.0) as u8,
                    );
                    let with_rim = lerp_rgb(lit_col, scene.light.rim_color, rim_glow.clamp(0.0, 0.92));
                    let with_em = lerp_rgb(with_rim, Rgba8::WHITE, (emissive * 0.85).clamp(0.0, 0.95));
                    let fog_t = smoothstep(0.65, 0.98, g.depth) * 0.55;
                    let final_c = lerp_rgb(with_em, fog_col, fog_t);
                    let idx = (y * sw + x) * 4;
                    body_hi[idx] = final_c.r;
                    body_hi[idx + 1] = final_c.g;
                    body_hi[idx + 2] = final_c.b;
                    body_hi[idx + 3] = 255;
                }
            }
            let body_rgba = downsample_rgba_2x(&body_hi, w, h);
            push_rgba_layer(doc, "3D 景深与轮廓光主体", w as u32, h as u32, &body_rgba, BlendMode::Normal, 1.0, true);
            layers_created.push("3D 景深与轮廓光主体".into());
            if scene.record_steps {
                push_step_bookmark(
                    doc,
                    "02 3D 景深雾层与菲涅尔边缘光",
                    "基于 3D 深度缓冲与法线菲涅尔项自动生成冷暖雾层与锐利轮廓发光边。",
                )?;
                steps_recorded += 1;
            }
        }
    }

    // Optional Textbook Red/Blue Dashed Leader-Line Callout Annotations (`教学批注层` + editable text)!
    if !scene.callouts.is_empty() {
        let mut callout_rgba = vec![0u8; w * h * 4];
        let mut text_nodes = Vec::new();
        for (ci, co) in scene.callouts.iter().enumerate() {
            let Some(p) = vp.project(Vec3::from_arr(co.from_3d)) else { continue };
            let from_2d = [(p[0] * 0.5 + 0.5) * w as f32, (0.5 - p[1] * 0.5) * h as f32];
            let to_2d = if co.to_2d[0] <= 1.01 && co.to_2d[1] <= 1.01 {
                [co.to_2d[0] * w as f32, co.to_2d[1] * h as f32]
            } else {
                co.to_2d
            };
            draw_dashed_aa_line(&mut callout_rgba, w, h, from_2d, to_2d, co.color, 0.85, 1.15, 5.0, 3.5);
            // Tiny crisp target dot at the 3D landmark point.
            draw_aa_line(&mut callout_rgba, w, h, from_2d, [from_2d[0] + 0.6, from_2d[1] + 0.6], co.color, 0.95, 3.6);
            let on_left = to_2d[0] < w as f32 * 0.5;
            let text_w = (co.label.chars().count() as f32 * 14.0 + 16.0).clamp(64.0, 220.0);
            let tx = if on_left {
                (to_2d[0] - text_w - 6.0).max(6.0)
            } else {
                (to_2d[0] + 6.0).min((w as f32 - text_w - 6.0).max(6.0))
            };
            let text_node = DesignNode::new(
                format!("批注 {:02}", ci + 1),
                NodeKind::Text {
                    x: tx,
                    y: (to_2d[1] - 8.0).clamp(10.0, h as f32 - 24.0),
                    width: text_w,
                    height: 22.0,
                    content: co.label.clone(),
                    font_size: 13.0,
                    bold: false,
                    color: co.color,
                    align: if on_left { TextAlign::Right } else { TextAlign::Left },
                },
            );
            text_nodes.push(text_node);
        }
        push_rgba_layer(doc, "教学引线层", w as u32, h as u32, &callout_rgba, BlendMode::Normal, 0.92, true);
        layers_created.push("教学引线层".into());
        for tn in text_nodes {
            layers_created.push(tn.name.clone());
            doc.layers.push(tn);
        }
    }

    // Always append the toggleable 3D Structure Wireframe layer on top so user can flip `结构线：开/关`!
    push_rgba_layer(
        doc,
        "结构辅助层",
        w as u32,
        h as u32,
        &wire_rgba,
        BlendMode::Normal,
        0.72,
        scene.show_wireframe,
    );
    layers_created.push("结构辅助层".into());

    Ok(Render3DReport {
        vertices: scene.mesh.vertices.len(),
        faces: scene.mesh.faces.len(),
        foliage_dabs: scene.mesh.foliage.len(),
        layers_created,
        steps_recorded,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Artboard, DesignTemplate};
    use crate::scene3d::mesh::{Tree3DParams, asaro_planar_head_mesh, procedural_tree_3d};

    #[test]
    fn renders_asaro_planar_head_in_charcoal_with_steps_and_wireframe() {
        let mut doc = DesignDocument::from_template(DesignTemplate::BlankSvg512);
        doc.artboard = Artboard {
            name: "阿萨罗3D分面石膏像".into(),
            width: 400.0,
            height: 480.0,
            background: Rgba8::rgb(245, 242, 235),
        };
        let scene = Scene3D {
            mesh: asaro_planar_head_mesh(0),
            materials: vec![Material3D::plaster()],
            camera: Camera3D {
                eye: Vec3::new(-1.35, 0.15, 3.05),
                target: Vec3::new(0.0, -0.22, 0.0),
                up: Vec3::UP,
                fov_y_deg: 36.0,
            },
            light: Light3D::default(),
            style: Render3DStyle::CharcoalPlanar,
            show_wireframe: false,
            shadow_catcher: true,
            crease_lines: true,
            callouts: vec![
                Callout3D {
                    from_3d: [0.35, 0.05, 0.35],
                    to_2d: [0.80, 0.24],
                    label: "明暗交界线".into(),
                    color: Rgba8::rgb(210, 56, 56),
                },
            ],
            record_steps: true,
            wetness: 0.42,
            seed: 42,
        };
        let report = render_scene3d_to_doc(&mut doc, &scene, true).expect("render asaro head");
        assert!(report.vertices > 400);
        assert!(report.faces > 400);
        assert!(report.steps_recorded >= 3);
        assert!(doc.layers.iter().any(|l| l.name == "结构辅助层"));
        let png = export_png(&doc, 1.0).expect("export charcoal asaro PNG");
        if let Ok(dir) = std::env::var("SCENE3D_DUMP_DIR") {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(std::path::Path::new(&dir).join("asaro_charcoal.png"), &png);
        }
        assert!(png.len() > 8_000, "rendered charcoal bust PNG should be rich, got {} bytes", png.len());

        // Also verify Catmull-Clark subdivided `CharcoalRealistic` (Image 2 smooth plaster style!).
        let mut smooth_head = asaro_planar_head_mesh(0);
        crate::scene3d::ops::subdivide_catmull_clark(&mut smooth_head, 1);
        let mut doc_real = DesignDocument::from_template(DesignTemplate::BlankSvg512);
        doc_real.artboard = doc.artboard.clone();
        let scene_real = Scene3D {
            mesh: smooth_head,
            style: Render3DStyle::CharcoalRealistic,
            crease_lines: true,
            ..scene
        };
        let rep_real = render_scene3d_to_doc(&mut doc_real, &scene_real, true).expect("render realistic bust");
        assert!(rep_real.faces > report.faces);
        let png_real = export_png(&doc_real, 1.0).expect("export realistic bust PNG");
        if let Ok(dir) = std::env::var("SCENE3D_DUMP_DIR") {
            let _ = std::fs::write(std::path::Path::new(&dir).join("asaro_realistic.png"), &png_real);
        }
        assert!(png_real.len() > 8_000);
    }

    #[test]
    fn renders_procedural_autumn_trees_in_watercolor_painterly_style() {
        let mut doc = DesignDocument::from_template(DesignTemplate::BlankSvg512);
        doc.artboard = Artboard {
            name: "3D 金秋双树水彩".into(),
            width: 360.0,
            height: 480.0,
            background: Rgba8::rgb(239, 236, 230),
        };
        let mut mesh = Mesh3D::new();
        let mut left = procedural_tree_3d(&Tree3DParams {
            height: 3.55,
            crown_spread: 1.02,
            trunk_radius: 0.052,
            lean_x: -0.06,
            foliage_density: 320,
            seed: 17,
            trunk_material: 0,
            foliage_material: 1,
        });
        left.transform(&Mat4::translate(Vec3::new(-0.92, -1.65, 0.0)));
        mesh.append(left);

        let mut right = procedural_tree_3d(&Tree3DParams {
            height: 3.35,
            crown_spread: 1.18,
            trunk_radius: 0.064,
            lean_x: 0.05,
            foliage_density: 380,
            seed: 89,
            trunk_material: 0,
            foliage_material: 1,
        });
        right.transform(&Mat4::translate(Vec3::new(0.86, -1.72, 0.15)));
        mesh.append(right);

        let scene = Scene3D {
            mesh,
            materials: vec![Material3D::autumn_bark(), Material3D::autumn_foliage()],
            camera: Camera3D {
                eye: Vec3::new(0.0, 0.25, 8.1),
                target: Vec3::new(0.0, 0.10, 0.0),
                up: Vec3::UP,
                fov_y_deg: 38.0,
            },
            light: Light3D::default(),
            style: Render3DStyle::WatercolorPainterly,
            show_wireframe: false,
            shadow_catcher: false,
            crease_lines: false,
            callouts: Vec::new(),
            record_steps: true,
            wetness: 0.42,
            seed: 7,
        };
        let report = render_scene3d_to_doc(&mut doc, &scene, true).expect("render watercolor trees");
        assert!(report.foliage_dabs >= 600);
        assert!(report.steps_recorded >= 4);
        let png = export_png(&doc, 1.0).expect("export watercolor trees PNG");
        if let Ok(dir) = std::env::var("SCENE3D_DUMP_DIR") {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(std::path::Path::new(&dir).join("autumn_trees_wc.png"), &png);
        }
        assert!(png.len() > 8_000);
    }
}
