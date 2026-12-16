//! Stateful procedural 3D modeling workspace (Blender-style non-destructive scene tree,
//! sculpting brushes, planar clay slicer, Mirror modifier, Bevel, Catmull-Clark
//! subdivision surface, and standard Wavefront `.obj` game-asset export).

use super::math::Vec3;
use super::mesh::{Face3D, Mesh3D};
use super::render::{Camera3D, Light3D, Material3D, Render3DStyle, Scene3D};
use crate::model::Rgba8;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt::Write as _;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Callout3D {
    /// 3D point on the model surface where the leader line begins.
    pub from_3d: [f32; 3],
    /// 2D normalized `[0..1, 0..1]` or pixel `[x, y]` position on the artboard for the text label.
    pub to_2d: [f32; 2],
    pub label: String,
    #[serde(default = "default_callout_color")]
    pub color: Rgba8,
}

fn default_callout_color() -> Rgba8 {
    Rgba8::rgb(210, 56, 56)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SceneObject3D {
    pub id: String,
    pub name: String,
    pub mesh: Mesh3D,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default)]
    pub history: Vec<String>,
}

fn default_true() -> bool {
    true
}

/// Persistent procedural 3D modeling project saved alongside `.qdesign` (`<stem>.q3d.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scene3DProject {
    pub version: u32,
    pub objects: Vec<SceneObject3D>,
    pub materials: Vec<Material3D>,
    pub camera: Camera3D,
    pub light: Light3D,
    pub style: Render3DStyle,
    #[serde(default)]
    pub show_wireframe: bool,
    #[serde(default = "default_true")]
    pub shadow_catcher: bool,
    #[serde(default = "default_true")]
    pub crease_lines: bool,
    #[serde(default = "default_wetness")]
    pub wetness: f32,
    #[serde(default)]
    pub callouts: Vec<Callout3D>,
    #[serde(default = "default_seed")]
    pub seed: u32,
}

fn default_wetness() -> f32 {
    0.42
}

fn default_seed() -> u32 {
    42
}

impl Scene3DProject {
    pub fn new(style: Render3DStyle) -> Self {
        let materials = match style {
            Render3DStyle::WatercolorPainterly => {
                vec![Material3D::autumn_bark(), Material3D::autumn_foliage(), Material3D::plaster()]
            }
            _ => vec![Material3D::plaster(), Material3D::autumn_bark(), Material3D::autumn_foliage()],
        };
        Self {
            version: 1,
            objects: Vec::new(),
            materials,
            camera: Camera3D::default(),
            light: Light3D::default(),
            style,
            show_wireframe: style == Render3DStyle::ClayWireframe,
            shadow_catcher: matches!(
                style,
                Render3DStyle::CharcoalPlanar
                    | Render3DStyle::CharcoalRealistic
                    | Render3DStyle::ClayWireframe
            ),
            crease_lines: style == Render3DStyle::CharcoalPlanar,
            wetness: 0.42,
            callouts: Vec::new(),
            seed: 42,
        }
    }

    /// Combine all visible objects into a unified `Scene3D` ready for rendering.
    pub fn to_render_scene(&self, record_steps: bool) -> Scene3D {
        let mut combined = Mesh3D::new();
        for obj in &self.objects {
            if obj.visible {
                combined.append(obj.mesh.clone());
            }
        }
        Scene3D {
            mesh: combined,
            materials: self.materials.clone(),
            camera: self.camera.clone(),
            light: self.light.clone(),
            style: self.style,
            show_wireframe: self.show_wireframe,
            shadow_catcher: self.shadow_catcher,
            crease_lines: self.crease_lines,
            callouts: self.callouts.clone(),
            record_steps,
            wetness: self.wetness,
            seed: self.seed,
        }
    }

    pub fn find_object_mut(&mut self, target: &str) -> Option<&mut SceneObject3D> {
        let q = target.trim();
        if let Some(pos) = self.objects.iter().position(|o| o.id == q || o.name == q) {
            return self.objects.get_mut(pos);
        }
        let ql = q.to_ascii_lowercase();
        self.objects
            .iter_mut()
            .find(|o| o.name.to_ascii_lowercase().contains(&ql))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SculptOp {
    /// Move vertices along an explicit 3D `direction` vector.
    Push,
    /// Expand vertices outward along their local surface normal.
    Inflate,
    /// Carve vertices inward along their negative surface normal (eye sockets, creases, grooves).
    Indent,
    /// Pull vertices onto the local weighted average plane (sculptor's clay-flatten rake).
    Flatten,
    /// Laplacian surface smoothing within radius.
    Smooth,
    /// Pull vertices inward toward brush center to sharpen ridges (nose ridge, brow, lips).
    Pinch,
}

fn compute_vertex_normals(mesh: &Mesh3D) -> Vec<Vec3> {
    let mut vn = vec![Vec3::ZERO; mesh.vertices.len()];
    for f in &mesh.faces {
        if f.indices.len() < 3 {
            continue;
        }
        let a = mesh.vertices[f.indices[0] as usize];
        let b = mesh.vertices[f.indices[1] as usize];
        let c = mesh.vertices[f.indices[2] as usize];
        let n = (b - a).cross(c - a);
        for &idx in &f.indices {
            vn[idx as usize] = vn[idx as usize] + n;
        }
    }
    for n in &mut vn {
        if n.len_sq() > 1e-8 {
            *n = n.normalize();
        } else {
            *n = Vec3::UP;
        }
    }
    vn
}

fn build_vertex_neighbors(mesh: &Mesh3D) -> Vec<Vec<usize>> {
    let mut adj = vec![Vec::new(); mesh.vertices.len()];
    for f in &mesh.faces {
        let n = f.indices.len();
        for i in 0..n {
            let a = f.indices[i] as usize;
            let b = f.indices[(i + 1) % n] as usize;
            if !adj[a].contains(&b) {
                adj[a].push(b);
            }
            if !adj[b].contains(&a) {
                adj[b].push(a);
            }
        }
    }
    adj
}

fn apply_single_sculpt(
    mesh: &mut Mesh3D,
    op: SculptOp,
    center: Vec3,
    radius: f32,
    strength: f32,
    direction: Option<Vec3>,
) -> usize {
    let r = radius.abs().max(0.01);
    let r2 = r * r;
    let normals = compute_vertex_normals(mesh);
    let adj = if op == SculptOp::Smooth {
        build_vertex_neighbors(mesh)
    } else {
        Vec::new()
    };

    // For Flatten, compute the local weighted average position & normal inside the brush sphere.
    let (plane_p, plane_n) = if op == SculptOp::Flatten {
        let mut p_sum = Vec3::ZERO;
        let mut n_sum = Vec3::ZERO;
        let mut w_sum = 0.0f32;
        for (i, &v) in mesh.vertices.iter().enumerate() {
            let d2 = (v - center).len_sq();
            if d2 < r2 {
                let t = 1.0 - (d2.sqrt() / r);
                let w = t * t * (3.0 - 2.0 * t);
                p_sum = p_sum + v * w;
                n_sum = n_sum + normals[i] * w;
                w_sum += w;
            }
        }
        if w_sum > 1e-5 {
            (p_sum * (1.0 / w_sum), n_sum.normalize())
        } else {
            (center, Vec3::new(0.0, 0.0, 1.0))
        }
    } else {
        (center, Vec3::UP)
    };

    let orig = mesh.vertices.clone();
    let mut touched = 0usize;

    for i in 0..orig.len() {
        let v = orig[i];
        let d2 = (v - center).len_sq();
        if d2 >= r2 {
            continue;
        }
        let dist = d2.sqrt();
        let u = (1.0 - dist / r).clamp(0.0, 1.0);
        let falloff = u * u * (3.0 - 2.0 * u);
        let delta = match op {
            SculptOp::Push => {
                let dir = direction.unwrap_or(normals[i]);
                dir * (strength * falloff)
            }
            SculptOp::Inflate => normals[i] * (strength * falloff),
            SculptOp::Indent => -normals[i] * (strength * falloff),
            SculptOp::Flatten => {
                let signed = (v - plane_p).dot(plane_n);
                -plane_n * (signed * strength.clamp(0.0, 1.0) * falloff)
            }
            SculptOp::Smooth => {
                if adj[i].is_empty() {
                    Vec3::ZERO
                } else {
                    let mut avg = Vec3::ZERO;
                    for &nb in &adj[i] {
                        avg = avg + orig[nb];
                    }
                    avg = avg * (1.0 / adj[i].len() as f32);
                    (avg - v) * (strength.clamp(0.0, 1.0) * falloff)
                }
            }
            SculptOp::Pinch => (center - v) * (strength.clamp(-0.8, 0.8) * falloff),
        };
        mesh.vertices[i] = v + delta;
        touched += 1;
    }
    touched
}

/// Apply a ZBrush/Blender-style 3D sculpting brush (with optional `mirror_x` symmetry!).
pub fn sculpt_mesh(
    mesh: &mut Mesh3D,
    op: SculptOp,
    center: Vec3,
    radius: f32,
    strength: f32,
    direction: Option<Vec3>,
    mirror_x: bool,
) -> usize {
    let mut count = apply_single_sculpt(mesh, op, center, radius, strength, direction);
    if mirror_x && center.x.abs() > 1e-3 {
        let m_center = Vec3::new(-center.x, center.y, center.z);
        let m_dir = direction.map(|d| Vec3::new(-d.x, d.y, d.z));
        count += apply_single_sculpt(mesh, op, m_center, radius, strength, m_dir);
    }
    count
}

/// Clay sculptor's flat wire-knife cut (`Asaro planar slice`):
/// projects every vertex on the positive side of `(origin, normal)` smoothly onto the plane.
pub fn slice_plane_mesh(
    mesh: &mut Mesh3D,
    origin: Vec3,
    normal: Vec3,
    strength: f32,
    mirror_x: bool,
) -> usize {
    let n = normal.normalize();
    let s = strength.clamp(0.0, 1.0);
    let mut cut = |orig: Vec3, norm: Vec3| -> usize {
        let mut touched = 0usize;
        for v in &mut mesh.vertices {
            let d = (*v - orig).dot(norm);
            if d > 0.0 {
                *v = *v - norm * (d * s);
                touched += 1;
            }
        }
        touched
    };
    let mut total = cut(origin, n);
    if mirror_x && (origin.x.abs() > 1e-3 || n.x.abs() > 1e-3) {
        total += cut(
            Vec3::new(-origin.x, origin.y, origin.z),
            Vec3::new(-n.x, n.y, n.z).normalize(),
        );
    }
    total
}

/// Blender Mirror Modifier across X=0 (`x -> -x`, reversing face winding to preserve outward normals).
pub fn mirror_mesh_x(src: &Mesh3D) -> Mesh3D {
    let mut out = src.clone();
    let base = out.vertices.len() as u32;
    for &v in &src.vertices {
        out.vertices.push(Vec3::new(-v.x, v.y, v.z));
    }
    for f in &src.faces {
        let mut rev: Vec<u32> = f.indices.iter().rev().map(|&i| base + i).collect();
        // Keep vertex order clean.
        if rev.len() >= 3 {
            out.faces.push(Face3D {
                indices: std::mem::take(&mut rev),
                material: f.material,
                flat_shade: f.flat_shade,
                part: format!("{}_mirror", f.part),
            });
        }
    }
    for &d in &src.foliage {
        let mut md = d;
        md.pos.x = -md.pos.x;
        md.normal.x = -md.normal.x;
        md.seed ^= 0x55AA_33CC;
        out.foliage.push(md);
    }
    out
}

/// True **Catmull-Clark Subdivision Surface** (`levels` in `1..=2`, capped safely to protect CPU/RAM).
///
/// Transforms blocky low-poly planar sculptures (Image 1) into silky, organic high-poly
/// classical forms (Image 2) while keeping pure quad topology!
pub fn subdivide_catmull_clark(mesh: &mut Mesh3D, levels: usize) {
    let levels = levels.clamp(1, 2);
    for _ in 0..levels {
        if mesh.faces.len() > 24_000 {
            break;
        }
        let n_verts = mesh.vertices.len();
        let n_faces = mesh.faces.len();
        if n_verts == 0 || n_faces == 0 {
            break;
        }

        // 1. Compute face points (average of face vertices).
        let mut face_pts = Vec::with_capacity(n_faces);
        for f in &mesh.faces {
            let mut sum = Vec3::ZERO;
            for &vi in &f.indices {
                sum = sum + mesh.vertices[vi as usize];
            }
            face_pts.push(sum * (1.0 / f.indices.len().max(1) as f32));
        }

        // 2. Collect edge adjacencies: canonical (min_v, max_v) -> adjacent face indices.
        let mut edge_faces: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
        let mut vert_faces: Vec<Vec<usize>> = vec![Vec::new(); n_verts];
        for (fi, f) in mesh.faces.iter().enumerate() {
            let k = f.indices.len();
            for i in 0..k {
                let a = f.indices[i];
                let b = f.indices[(i + 1) % k];
                let key = if a < b { (a, b) } else { (b, a) };
                edge_faces.entry(key).or_default().push(fi);
                vert_faces[a as usize].push(fi);
            }
        }

        // 3. Compute edge points & vertex incident edges.
        let mut edge_point_idx: HashMap<(u32, u32), u32> = HashMap::new();
        let mut vert_edges: Vec<Vec<(u32, u32)>> = vec![Vec::new(); n_verts];
        let mut new_verts = Vec::with_capacity(n_verts + n_faces + edge_faces.len());
        new_verts.resize(n_verts, Vec3::ZERO);

        // Append face points right after original vertices.
        let face_pt_base = n_verts as u32;
        new_verts.extend_from_slice(&face_pts);

        for (&(a, b), adj_f) in &edge_faces {
            vert_edges[a as usize].push((a, b));
            vert_edges[b as usize].push((a, b));
            let va = mesh.vertices[a as usize];
            let vb = mesh.vertices[b as usize];
            let ep = if adj_f.len() == 2 {
                (va + vb + face_pts[adj_f[0]] + face_pts[adj_f[1]]) * 0.25
            } else {
                (va + vb) * 0.5
            };
            let idx = new_verts.len() as u32;
            new_verts.push(ep);
            edge_point_idx.insert((a, b), idx);
        }

        // 4. Update original vertex positions using Catmull-Clark weights `(F + 2R + (n-3)P) / n`.
        for vi in 0..n_verts {
            let p = mesh.vertices[vi];
            let inc_edges = &vert_edges[vi];
            let inc_faces = &vert_faces[vi];
            // Check boundary edges (adjacent to only 1 face) to preserve open borders cleanly.
            let mut boundary_sum = Vec3::ZERO;
            let mut boundary_n = 0usize;
            for &ek in inc_edges {
                if edge_faces.get(&ek).map_or(0, Vec::len) == 1 {
                    let other = if ek.0 as usize == vi { ek.1 } else { ek.0 };
                    boundary_sum = boundary_sum + mesh.vertices[other as usize];
                    boundary_n += 1;
                }
            }
            if boundary_n > 0 {
                new_verts[vi] = (p * 0.75) + (boundary_sum * (0.25 / boundary_n as f32));
            } else if !inc_faces.is_empty() && inc_edges.len() >= 3 {
                let n = inc_edges.len() as f32;
                let mut f_avg = Vec3::ZERO;
                for &fi in inc_faces {
                    f_avg = f_avg + face_pts[fi];
                }
                f_avg = f_avg * (1.0 / inc_faces.len() as f32);

                let mut r_avg = Vec3::ZERO;
                for &(a, b) in inc_edges {
                    r_avg = r_avg + (mesh.vertices[a as usize] + mesh.vertices[b as usize]) * 0.5;
                }
                r_avg = r_avg * (1.0 / n);

                new_verts[vi] = (f_avg + r_avg * 2.0 + p * (n - 3.0)) * (1.0 / n);
            } else {
                new_verts[vi] = p;
            }
        }

        // 5. Split every n-gon face into `n` clean quads `[v_i, edge_next, face_pt, edge_prev]`.
        let mut new_faces = Vec::with_capacity(n_faces * 4);
        for (fi, f) in mesh.faces.iter().enumerate() {
            let k = f.indices.len();
            let fp = face_pt_base + fi as u32;
            for i in 0..k {
                let v_cur = f.indices[i];
                let v_next = f.indices[(i + 1) % k];
                let v_prev = f.indices[(i + k - 1) % k];
                let ke_next = if v_cur < v_next { (v_cur, v_next) } else { (v_next, v_cur) };
                let ke_prev = if v_prev < v_cur { (v_prev, v_cur) } else { (v_cur, v_prev) };
                if let (Some(&ep_next), Some(&ep_prev)) =
                    (edge_point_idx.get(&ke_next), edge_point_idx.get(&ke_prev))
                {
                    new_faces.push(Face3D {
                        indices: vec![v_cur, ep_next, fp, ep_prev],
                        material: f.material,
                        flat_shade: f.flat_shade,
                        part: f.part.clone(),
                    });
                }
            }
        }

        mesh.vertices = new_verts;
        mesh.faces = new_faces;
    }
}

/// Architectural inset/chamfer bevel: turns sharp 90° edges into sculpted chamfered stone/plaster blocks.
pub fn bevel_mesh(mesh: &mut Mesh3D, amount: f32) {
    let t = amount.clamp(0.03, 0.35);
    if mesh.faces.is_empty() || mesh.faces.len() > 8_000 {
        return;
    }
    let mut new_verts = Vec::new();
    let mut new_faces = Vec::new();
    // Map directed half-edge `(a, b)` -> inset vertices `(ia, ib)` on that face.
    let mut half_edge_inset: HashMap<(u32, u32), (u32, u32, usize)> = HashMap::new();

    for f in &mesh.faces {
        let k = f.indices.len();
        if k < 3 {
            continue;
        }
        let mut c = Vec3::ZERO;
        for &vi in &f.indices {
            c = c + mesh.vertices[vi as usize];
        }
        c = c * (1.0 / k as f32);

        let mut inset_ring = Vec::with_capacity(k);
        for &vi in &f.indices {
            let p = mesh.vertices[vi as usize];
            let q = p.lerp(c, t);
            let idx = new_verts.len() as u32;
            new_verts.push(q);
            inset_ring.push(idx);
        }
        for i in 0..k {
            let a = f.indices[i];
            let b = f.indices[(i + 1) % k];
            half_edge_inset.insert((a, b), (inset_ring[i], inset_ring[(i + 1) % k], f.material));
        }
        new_faces.push(Face3D {
            indices: inset_ring,
            material: f.material,
            flat_shade: true,
            part: f.part.clone(),
        });
    }

    // Stitch chamfer bevel quads along every shared manifold edge `(a, b)` <-> `(b, a)`.
    let mut visited = std::collections::HashSet::new();
    for (&(a, b), &(ia, ib, mat)) in &half_edge_inset {
        let canon = if a < b { (a, b) } else { (b, a) };
        if !visited.insert(canon) {
            continue;
        }
        if let Some(&(ib2, ia2, _)) = half_edge_inset.get(&(b, a)) {
            // Connect chamfer strip between the two inset face edges with outward winding.
            new_faces.push(Face3D {
                indices: vec![ib, ia, ia2, ib2],
                material: mat,
                flat_shade: true,
                part: "bevel_chamfer".into(),
            });
        }
    }

    mesh.vertices = new_verts;
    mesh.faces = new_faces;
}

pub fn set_mesh_shading(mesh: &mut Mesh3D, flat: bool) {
    for f in &mut mesh.faces {
        f.flat_shade = flat;
    }
}

/// Export the entire 3D project to standard Wavefront `.obj` format
/// (compatible with Blender, Godot, Unity, and Unreal Engine!).
pub fn export_project_obj(project: &Scene3DProject) -> String {
    let mut out = String::from("# Exported by QuickAgent Pure-Rust 3D Modeler\n");
    let mut v_offset = 1usize;
    for obj in &project.objects {
        if !obj.visible || obj.mesh.vertices.is_empty() {
            continue;
        }
        let safe_name: String = obj
            .name
            .chars()
            .map(|c| if c.is_whitespace() { '_' } else { c })
            .collect();
        let _ = writeln!(out, "o {safe_name}");
        for v in &obj.mesh.vertices {
            let _ = writeln!(out, "v {:.5} {:.5} {:.5}", v.x, v.y, v.z);
        }
        for f in &obj.mesh.faces {
            if f.indices.len() < 3 {
                continue;
            }
            out.push('f');
            for &idx in &f.indices {
                let _ = write!(out, " {}", v_offset + idx as usize);
            }
            out.push('\n');
        }
        v_offset += obj.mesh.vertices.len();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene3d::mesh::{box_mesh, load_obj_str};

    #[test]
    fn catmull_clark_sculpt_slice_bevel_mirror_and_obj_export_work() {
        let mut cube = box_mesh(1.0, 1.0, 1.0, 0);
        subdivide_catmull_clark(&mut cube, 2);
        assert_eq!(cube.faces.len(), 6 * 16, "2 Catmull-Clark passes split 6 quads into 96 quads");

        let touched = sculpt_mesh(
            &mut cube,
            SculptOp::Indent,
            Vec3::new(0.25, 0.15, 0.45),
            0.35,
            0.12,
            None,
            true,
        );
        assert!(touched > 0, "symmetric indent sculpt should modify vertices");

        let sliced = slice_plane_mesh(
            &mut cube,
            Vec3::new(0.38, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            1.0,
            true,
        );
        assert!(sliced > 0, "symmetric planar slice should flatten side planes");

        let mut beveled = box_mesh(1.0, 1.0, 1.0, 0);
        bevel_mesh(&mut beveled, 0.15);
        assert!(beveled.faces.len() > 6, "bevel should generate chamfer quads");

        let mut proj = Scene3DProject::new(Render3DStyle::CharcoalPlanar);
        proj.objects.push(SceneObject3D {
            id: "o1".into(),
            name: "sculpted_block".into(),
            mesh: mirror_mesh_x(&beveled),
            visible: true,
            history: vec!["bevel".into(), "mirror_x".into()],
        });
        let obj_text = export_project_obj(&proj);
        assert!(obj_text.contains("o sculpted_block"));
        let reloaded = load_obj_str(&obj_text, true, 0).expect("re-import exported OBJ");
        assert_eq!(reloaded.faces.len(), proj.objects[0].mesh.faces.len());
    }
}
