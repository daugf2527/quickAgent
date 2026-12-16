//! Pure-Rust, cross-platform 3D Modeling → 2D Painterly Art-Book engine.
//!
//! Bridges deterministic 3D geometry/lighting (primitives, lathe, extrude, custom meshes,
//! Wavefront `.obj` import, sculptural 3D Asaro planar head, and 3D procedural branching
//! trees with volumetric leaf clouds) directly into editable `.qdesign` painterly layers
//! (`charcoal_planar`, `watercolor_painterly`, `ori_glow`, `clay_wireframe`) with
//! toggleable 3D structure/wireframe guides and Dynamic Art Textbook step bookmarks.

pub mod math;
pub mod mesh;
pub mod ops;
pub mod render;

pub use math::{Mat4, Vec3};
pub use mesh::{
    Face3D, LeafDab3D, Mesh3D, Tree3DParams, asaro_planar_head_mesh, box_mesh, cone_mesh,
    cylinder_mesh, extrude_polygon_mesh, lathe_mesh, load_obj_str, procedural_tree_3d,
    sphere_mesh, torus_mesh,
};
pub use ops::{
    Callout3D, Scene3DProject, SceneObject3D, SculptOp, bevel_mesh, export_project_obj,
    mirror_mesh_x, sculpt_mesh, set_mesh_shading, slice_plane_mesh, subdivide_catmull_clark,
};
pub use render::{
    Camera3D, Light3D, Material3D, Render3DReport, Render3DStyle, Scene3D, render_scene3d_to_doc,
};
