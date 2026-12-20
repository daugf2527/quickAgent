//! `design__render_3d_scene`: Pure-Rust 3D Modeling → 2D Painterly Art-Book tool.
//!
//! Lets the AI construct 3D scenes from primitives, lathe/extrude forms, custom meshes,
//! external `.obj` imports, the sculpted 3D Asaro Planar Head, and 3D procedural trees,
//! position a real 3D camera + directional key/rim lights with real shadow maps, and
//! translate the 3D scene into editable `.qdesign` painterly layers (`charcoal_planar`,
//! `watercolor_painterly`, `ori_glow`, `clay_wireframe`) + toggleable 3D wireframe layer.

use super::{
    DesignVisualScope, preview, read_doc, relative_or_display, resolve_design_path, write_doc,
};
use codex_workspace_mcp::plugin_host::{Workspace, file_edit::display_path};
use anyhow::{Result, bail, ensure};
use rust_design::{
    Callout3D, Camera3D, DesignDocument, DesignTemplate, Face3D, Light3D, Mat4, Material3D,
    Mesh3D, Render3DStyle, Rgba8, Scene3D, Tree3DParams, Vec3, asaro_planar_head_mesh, box_mesh,
    cone_mesh, cylinder_mesh, extrude_polygon_mesh, lathe_mesh, load_obj_str, procedural_tree_3d,
    render_scene3d_to_doc, sphere_mesh, torus_mesh,
};
use serde_json::{Value, json};
use std::fs;

pub(super) fn parse_vec3(val: Option<&Value>, fallback: Vec3) -> Vec3 {
    let Some(arr) = val.and_then(Value::as_array) else {
        return fallback;
    };
    if arr.len() < 3 {
        return fallback;
    }
    Vec3::new(
        arr[0].as_f64().unwrap_or(fallback.x as f64) as f32,
        arr[1].as_f64().unwrap_or(fallback.y as f64) as f32,
        arr[2].as_f64().unwrap_or(fallback.z as f64) as f32,
    )
}

pub(super) fn parse_scale3(val: Option<&Value>) -> Vec3 {
    if let Some(s) = val.and_then(Value::as_f64) {
        let f = s as f32;
        return Vec3::new(f, f, f);
    }
    parse_vec3(val, Vec3::ONE)
}

pub(super) fn parse_color_or(val: Option<&Value>, fallback: Rgba8) -> Rgba8 {
    val.and_then(Value::as_str)
        .and_then(Rgba8::from_hex)
        .unwrap_or(fallback)
}

pub(super) fn parse_style(val: Option<&Value>, fallback: Render3DStyle) -> Render3DStyle {
    let Some(raw) = val.and_then(Value::as_str) else {
        return fallback;
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "charcoal_realistic" | "realistic" | "charcoal_smooth" => Render3DStyle::CharcoalRealistic,
        "charcoal_planar" | "planar" | "charcoal" => Render3DStyle::CharcoalPlanar,
        "watercolor" | "watercolor_painterly" => Render3DStyle::WatercolorPainterly,
        "ori" | "ori_glow" | "glow" => Render3DStyle::OriGlow,
        "clay" | "clay_wireframe" | "wireframe" => Render3DStyle::ClayWireframe,
        _ => fallback,
    }
}

pub(super) fn parse_callouts(val: Option<&Value>) -> Vec<Callout3D> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|c| {
                    let label = c["label"].as_str()?.trim();
                    if label.is_empty() {
                        return None;
                    }
                    let f3 = parse_vec3(c.get("from_3d"), Vec3::ZERO).to_arr();
                    let t2_arr = c["to_2d"].as_array()?;
                    if t2_arr.len() < 2 {
                        return None;
                    }
                    let t2 = [t2_arr[0].as_f64()? as f32, t2_arr[1].as_f64()? as f32];
                    let color = parse_color_or(c.get("color"), Rgba8::rgb(210, 56, 56));
                    Some(Callout3D {
                        from_3d: f3,
                        to_2d: t2,
                        label: label.to_owned(),
                        color,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn parse_materials(args: &Value, style: Render3DStyle) -> Vec<Material3D> {
    if let Some(arr) = args["materials"].as_array()
        && !arr.is_empty()
    {
        return arr
            .iter()
            .enumerate()
            .map(|(idx, m)| {
                let name = m["name"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("mat_{idx}"));
                let preset = m["preset"].as_str().unwrap_or("").trim().to_ascii_lowercase();
                let mut base = match preset.as_str() {
                    "bark" | "autumn_bark" => Material3D::autumn_bark(),
                    "autumn_foliage" | "foliage" => Material3D::autumn_foliage(),
                    _ => Material3D::plaster(),
                };
                base.name = name;
                if m.get("color").is_some() || m.get("base_color").is_some() {
                    base.base_color = parse_color_or(
                        m.get("color").or_else(|| m.get("base_color")),
                        base.base_color,
                    );
                }
                if let Some(pal_arr) = m["palette"].as_array()
                    && pal_arr.len() >= 4
                {
                    let c0 = parse_color_or(pal_arr.first(), base.base_color);
                    let c1 = parse_color_or(pal_arr.get(1), c0);
                    let c2 = parse_color_or(pal_arr.get(2), c1);
                    let c3 = parse_color_or(pal_arr.get(3), c2);
                    base.palette = Some([c0, c1, c2, c3]);
                }
                if let Some(em) = m["emissive"].as_f64() {
                    base.emissive = (em as f32).clamp(0.0, 1.0);
                }
                if let Some(db) = m["dry_brush"].as_f64() {
                    base.dry_brush = (db as f32).clamp(0.0, 1.0);
                }
                base
            })
            .collect();
    }
    match style {
        Render3DStyle::WatercolorPainterly => {
            vec![Material3D::autumn_bark(), Material3D::autumn_foliage(), Material3D::plaster()]
        }
        _ => vec![Material3D::plaster(), Material3D::autumn_bark(), Material3D::autumn_foliage()],
    }
}

fn parse_points2(val: Option<&Value>) -> Vec<[f32; 2]> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|p| {
                    let a = p.as_array()?;
                    if a.len() >= 2 {
                        Some([a[0].as_f64()? as f32, a[1].as_f64()? as f32])
                    } else {
                        None
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn build_mesh_from_json(
    workspace: &Workspace,
    obj: &Value,
    style: Render3DStyle,
    max_mat: usize,
    idx: usize,
) -> Result<Mesh3D> {
    let kind = obj["kind"]
        .as_str()
        .or_else(|| obj["type"].as_str())
        .unwrap_or("box")
        .trim()
        .to_ascii_lowercase();
    let mat = (obj["material"].as_u64().unwrap_or(0) as usize).min(max_mat);
    let flat = obj["flat_shade"].as_bool().unwrap_or(true);

    let mesh = match kind.as_str() {
        "asaro_head" | "planar_head" | "head" | "bust" => asaro_planar_head_mesh(mat),
        "tree" | "autumn_tree" | "procedural_tree" => {
            let default_trunk = if style == Render3DStyle::WatercolorPainterly {
                0
            } else {
                1.min(max_mat)
            };
            let default_foliage = if style == Render3DStyle::WatercolorPainterly {
                1.min(max_mat)
            } else {
                2.min(max_mat)
            };
            procedural_tree_3d(&Tree3DParams {
                height: obj["height"].as_f64().unwrap_or(3.4) as f32,
                crown_spread: obj["crown_spread"].as_f64().unwrap_or(1.08) as f32,
                trunk_radius: obj["trunk_radius"].as_f64().unwrap_or(0.056) as f32,
                lean_x: obj["lean_x"].as_f64().unwrap_or(0.0) as f32,
                foliage_density: obj["foliage_density"].as_u64().unwrap_or(420) as usize,
                seed: obj["seed"].as_u64().unwrap_or((idx as u64 + 1) * 37) as u32,
                trunk_material: (obj["trunk_material"]
                    .as_u64()
                    .unwrap_or(default_trunk as u64) as usize)
                    .min(max_mat),
                foliage_material: (obj["foliage_material"]
                    .as_u64()
                    .unwrap_or(default_foliage as u64) as usize)
                    .min(max_mat),
            })
        }
        "box" | "cube" => {
            let sz = if let Some(s) = obj["size"].as_f64() {
                Vec3::new(s as f32, s as f32, s as f32)
            } else {
                parse_vec3(obj.get("size"), Vec3::ONE)
            };
            box_mesh(sz.x, sz.y, sz.z, mat)
        }
        "sphere" => sphere_mesh(
            obj["radius"].as_f64().unwrap_or(0.8) as f32,
            obj["segs"].as_u64().unwrap_or(24) as usize,
            obj["rings"].as_u64().unwrap_or(16) as usize,
            obj["flat_shade"].as_bool().unwrap_or(false),
            mat,
        ),
        "cylinder" => cylinder_mesh(
            obj["r_bottom"]
                .as_f64()
                .or_else(|| obj["radius"].as_f64())
                .unwrap_or(0.5) as f32,
            obj["r_top"]
                .as_f64()
                .or_else(|| obj["radius"].as_f64())
                .unwrap_or(0.5) as f32,
            obj["height"].as_f64().unwrap_or(1.4) as f32,
            obj["segs"].as_u64().unwrap_or(20) as usize,
            flat,
            mat,
        ),
        "cone" => cone_mesh(
            obj["radius"].as_f64().unwrap_or(0.6) as f32,
            obj["height"].as_f64().unwrap_or(1.4) as f32,
            obj["segs"].as_u64().unwrap_or(20) as usize,
            flat,
            mat,
        ),
        "torus" => torus_mesh(
            obj["major_r"].as_f64().unwrap_or(0.75) as f32,
            obj["minor_r"].as_f64().unwrap_or(0.24) as f32,
            obj["segs"].as_u64().unwrap_or(24) as usize,
            obj["tube_segs"].as_u64().unwrap_or(14) as usize,
            flat,
            mat,
        ),
        "lathe" | "revolve" => {
            let profile = parse_points2(obj.get("profile"));
            ensure!(
                profile.len() >= 2,
                "lathe object requires `profile: [[r, y], ...]` (>=2 points)"
            );
            lathe_mesh(
                &profile,
                obj["segs"].as_u64().unwrap_or(24) as usize,
                obj["flat_shade"].as_bool().unwrap_or(false),
                mat,
            )
        }
        "extrude" => {
            let pts = parse_points2(obj.get("points"));
            ensure!(
                pts.len() >= 3,
                "extrude object requires `points: [[x, y], ...]` (>=3 points)"
            );
            extrude_polygon_mesh(&pts, obj["depth"].as_f64().unwrap_or(0.6) as f32, mat)
        }
        "mesh" | "custom" => {
            let verts: Vec<Vec3> = obj["vertices"]
                .as_array()
                .map(|a| a.iter().map(|v| parse_vec3(Some(v), Vec3::ZERO)).collect())
                .unwrap_or_default();
            let faces: Vec<Face3D> = obj["faces"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|f| {
                            let indices: Vec<u32> = f
                                .as_array()?
                                .iter()
                                .filter_map(|i| i.as_u64().map(|u| u as u32))
                                .filter(|&i| (i as usize) < verts.len())
                                .collect();
                            if indices.len() >= 3 {
                                Some(Face3D {
                                    indices,
                                    material: mat,
                                    flat_shade: flat,
                                    part: "custom".into(),
                                })
                            } else {
                                None
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            ensure!(
                !verts.is_empty() && !faces.is_empty(),
                "custom mesh requires non-empty `vertices` and `faces`"
            );
            Mesh3D {
                vertices: verts,
                faces,
                foliage: Vec::new(),
            }
        }
        "obj" => {
            let text = if let Some(raw_obj_path) =
                obj["obj_path"].as_str().filter(|s| !s.trim().is_empty())
            {
                let p = resolve_design_path(workspace, raw_obj_path, false)?;
                ensure!(p.is_file(), "OBJ file not found: {}", display_path(&p));
                fs::read_to_string(&p)?
            } else if let Some(inline) = obj["obj_text"].as_str() {
                inline.to_owned()
            } else {
                bail!("obj object requires `obj_path` or `obj_text`");
            };
            load_obj_str(&text, flat, mat)?
        }
        other => bail!(
            "unsupported 3D object kind `{other}` (expected asaro_head|tree|box|sphere|cylinder|cone|torus|lathe|extrude|mesh|obj)"
        ),
    };
    Ok(mesh)
}

pub(super) fn handle_render_3d_scene(
    workspace: &Workspace,
    args: &Value,
    visual_scope: Option<&DesignVisualScope>,
) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;

    let style = parse_style(args.get("style"), Render3DStyle::CharcoalPlanar);

    let existed = path.is_file();
    let mut doc = if existed {
        read_doc(&path)?
    } else {
        let mut d = DesignDocument::from_template(DesignTemplate::BlankSvg512);
        d.artboard.width = args["width"].as_f64().unwrap_or(640.0).clamp(128.0, 2048.0) as f32;
        d.artboard.height = args["height"].as_f64().unwrap_or(760.0).clamp(128.0, 2048.0) as f32;
        d.artboard.name = args["title"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("3D 建模绘画稿")
            .to_owned();
        let default_bg = match style {
            Render3DStyle::WatercolorPainterly => Rgba8::rgb(239, 236, 230),
            Render3DStyle::OriGlow => Rgba8::rgb(12, 24, 42),
            _ => Rgba8::rgb(245, 242, 235),
        };
        d.artboard.background = parse_color_or(args.get("background"), default_bg);
        d
    };

    let materials = parse_materials(args, style);
    let max_mat = materials.len().saturating_sub(1);

    let objects = args["objects"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| anyhow::anyhow!("`objects` must be a non-empty array of 3D objects"))?;

    let mut scene_mesh = Mesh3D::new();
    for (idx, obj) in objects.iter().enumerate() {
        let mut mesh = build_mesh_from_json(workspace, obj, style, max_mat, idx)?;
        let pos = parse_vec3(obj.get("position"), Vec3::ZERO);
        let rot = parse_vec3(obj.get("rotation_deg"), Vec3::ZERO).to_arr();
        let scl = parse_scale3(obj.get("scale"));
        let trs = Mat4::from_trs(pos, rot, scl);
        mesh.transform(&trs);
        scene_mesh.append(mesh);
    }

    // Smart auto-framing camera if `camera` is omitted.
    let (mn, mx) = scene_mesh
        .bounds()
        .unwrap_or((Vec3::new(-1.0, -1.0, -1.0), Vec3::new(1.0, 1.0, 1.0)));
    let center = (mn + mx) * 0.5;
    let radius = ((mx - mn).len() * 0.5).max(0.6);
    let default_cam = Camera3D {
        eye: center + Vec3::new(-radius * 0.85, radius * 0.25, radius * 2.45),
        target: center,
        up: Vec3::UP,
        fov_y_deg: 36.0,
    };
    let cam_obj = args.get("camera").filter(|v| v.is_object());
    let camera = if let Some(c) = cam_obj {
        Camera3D {
            eye: parse_vec3(c.get("eye"), default_cam.eye),
            target: parse_vec3(c.get("target"), default_cam.target),
            up: parse_vec3(c.get("up"), Vec3::UP).normalize(),
            fov_y_deg: c["fov_y_deg"].as_f64().unwrap_or(36.0).clamp(12.0, 95.0) as f32,
        }
    } else {
        default_cam
    };

    let def_light = Light3D::default();
    let light_obj = args.get("light").filter(|v| v.is_object());
    let light = if let Some(l) = light_obj {
        Light3D {
            key_dir: parse_vec3(l.get("key_dir"), def_light.key_dir).normalize(),
            key_intensity: l["key_intensity"].as_f64().unwrap_or(def_light.key_intensity as f64) as f32,
            fill_intensity: l["fill_intensity"].as_f64().unwrap_or(def_light.fill_intensity as f64) as f32,
            rim_dir: parse_vec3(l.get("rim_dir"), def_light.rim_dir).normalize(),
            rim_intensity: l["rim_intensity"].as_f64().unwrap_or(def_light.rim_intensity as f64) as f32,
            rim_color: parse_color_or(l.get("rim_color"), def_light.rim_color),
            shadow_strength: l["shadow_strength"].as_f64().unwrap_or(def_light.shadow_strength as f64) as f32,
        }
    } else {
        def_light
    };

    let clear_existing = args["clear_existing"].as_bool().unwrap_or(true);
    let show_wireframe = args["show_wireframe"]
        .as_bool()
        .unwrap_or(style == Render3DStyle::ClayWireframe);
    let shadow_catcher = args["shadow_catcher"].as_bool().unwrap_or(matches!(
        style,
        Render3DStyle::CharcoalPlanar
            | Render3DStyle::CharcoalRealistic
            | Render3DStyle::ClayWireframe
    ));
    let crease_lines = args["crease_lines"].as_bool().unwrap_or(matches!(
        style,
        Render3DStyle::CharcoalPlanar | Render3DStyle::CharcoalRealistic
    ));
    let callouts = parse_callouts(args.get("callouts"));
    let record_steps = args["record_steps"].as_bool().unwrap_or(true);
    let wetness = args["wetness"].as_f64().unwrap_or(0.42).clamp(0.0, 1.0) as f32;
    let seed = args["seed"].as_u64().unwrap_or(42) as u32;

    let prepared_preview = match preview::PreviewOptions::parse(args.get("preview"))? {
        Some(opts) => Some(preview::prepare_before_bounds(&doc, None, opts)?),
        None => None,
    };

    let scene = Scene3D {
        mesh: scene_mesh,
        materials,
        camera,
        light,
        style,
        show_wireframe,
        shadow_catcher,
        crease_lines,
        callouts,
        record_steps,
        wetness,
        seed,
    };
    let report = render_scene3d_to_doc(&mut doc, &scene, clear_existing)?;
    write_doc(&path, &doc)?;

    let mut out = json!({
        "created": !existed,
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "style": style,
        "vertices": report.vertices,
        "faces": report.faces,
        "foliage_dabs": report.foliage_dabs,
        "layers_created": report.layers_created,
        "steps_recorded": report.steps_recorded,
    });
    if let Some(note) = args["note"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        out["note"] = json!(note);
    }
    if let Some(prepared) = prepared_preview {
        out["preview"] = preview::finalize_preview(workspace, &path, &doc, prepared, visual_scope)?;
    }
    Ok(out)
}
