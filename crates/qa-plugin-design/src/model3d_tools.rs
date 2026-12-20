//! Stateful Blender-style Procedural 3D Modeler tools:
//! - `design__model3d_init`: create a persistent 3D project (`<stem>.q3d.json` + `<stem>.qdesign`).
//! - `design__model3d_add`: add named 3D objects (`box`, `sphere`, `cylinder`, `cone`, `torus`,
//!   `lathe`, `extrude`, `mesh`, `asaro_head`, `tree`, `obj`) with optional `mirror_x` symmetry.
//! - `design__model3d_modify`: apply procedural modifiers & sculpting brushes (`sculpt`,
//!   `slice_plane`, `subdivide` Catmull-Clark, `bevel`, `mirror_x`, `transform`, `set_shading`,
//!   `set_visible`, `delete`) step-by-step with live canvas sync.
//! - `design__model3d_scene`: adjust 3D camera, lighting, painterly shading style
//!   (`clay_wireframe` / `charcoal_planar` / `charcoal_realistic` / `watercolor_painterly` /
//!   `ori_glow`), `shadow_catcher` wall shadow, `crease_lines`, `wetness`, and textbook `callouts`.
//! - `design__model3d_export_obj`: export standard Wavefront `.obj` for Blender/Godot/Unity/Unreal.

use super::{
    DesignVisualScope, preview, read_doc, relative_or_display, resolve_design_path,
    scene3d_tools::{
        build_mesh_from_json, parse_callouts, parse_color_or, parse_materials, parse_scale3,
        parse_style, parse_vec3,
    },
    write_doc,
};
use codex_workspace_mcp::plugin_host::{Workspace, file_edit::display_path};
use anyhow::{Context, Result, anyhow, bail, ensure};
use rust_design::{
    Camera3D, DesignDocument, DesignStepBookmark, DesignTemplate, Light3D, Mat4, Render3DStyle,
    Rgba8, Scene3DProject, SceneObject3D, SculptOp, Vec3, bevel_mesh, export_png,
    export_project_obj, mirror_mesh_x, render_scene3d_to_doc, sculpt_mesh, set_mesh_shading,
    slice_plane_mesh, subdivide_catmull_clark,
};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

fn project_sidecar_path(design_path: &Path) -> PathBuf {
    let mut s = design_path.to_string_lossy().into_owned();
    if let Some(stem) = s.strip_suffix(".qdesign") {
        s = format!("{stem}.q3d.json");
    } else if let Some(stem) = s.strip_suffix(".svg") {
        s = format!("{stem}.q3d.json");
    } else {
        s.push_str(".q3d.json");
    }
    PathBuf::from(s)
}

fn load_project(design_path: &Path) -> Result<Scene3DProject> {
    let p = project_sidecar_path(design_path);
    ensure!(
        p.is_file(),
        "3D scene project `{}` not initialized yet — call `design__model3d_init` first",
        display_path(&p)
    );
    let raw = fs::read_to_string(&p)
        .with_context(|| format!("failed to read 3D project `{}`", display_path(&p)))?;
    serde_json::from_str(&raw)
        .with_context(|| format!("failed to parse 3D project `{}`", display_path(&p)))
}

fn save_project(design_path: &Path, proj: &Scene3DProject) -> Result<PathBuf> {
    let p = project_sidecar_path(design_path);
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = p.with_extension("json.tmp");
    let raw = serde_json::to_string(proj)?;
    fs::write(&tmp, raw)?;
    fs::rename(&tmp, &p)?;
    Ok(p)
}

fn apply_camera_and_light(proj: &mut Scene3DProject, args: &Value, auto_frame_if_empty: bool) {
    if let Some(c) = args.get("camera").filter(|v| v.is_object()) {
        proj.camera = Camera3D {
            eye: parse_vec3(c.get("eye"), proj.camera.eye),
            target: parse_vec3(c.get("target"), proj.camera.target),
            up: parse_vec3(c.get("up"), proj.camera.up).normalize(),
            fov_y_deg: c["fov_y_deg"]
                .as_f64()
                .unwrap_or(proj.camera.fov_y_deg as f64)
                .clamp(12.0, 95.0) as f32,
        };
    } else if auto_frame_if_empty && !proj.objects.is_empty() {
        let mut combined_min = Vec3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
        let mut combined_max = Vec3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
        let mut any = false;
        for o in &proj.objects {
            if o.visible
                && let Some((mn, mx)) = o.mesh.bounds()
            {
                combined_min = combined_min.min(mn);
                combined_max = combined_max.max(mx);
                any = true;
            }
        }
        if any {
            let center = (combined_min + combined_max) * 0.5;
            let radius = ((combined_max - combined_min).len() * 0.5).max(0.6);
            proj.camera = Camera3D {
                eye: center + Vec3::new(-radius * 0.85, radius * 0.22, radius * 2.45),
                target: center,
                up: Vec3::UP,
                fov_y_deg: proj.camera.fov_y_deg,
            };
        }
    }
    if let Some(l) = args.get("light").filter(|v| v.is_object()) {
        proj.light = Light3D {
            key_dir: parse_vec3(l.get("key_dir"), proj.light.key_dir).normalize(),
            key_intensity: l["key_intensity"]
                .as_f64()
                .unwrap_or(proj.light.key_intensity as f64) as f32,
            fill_intensity: l["fill_intensity"]
                .as_f64()
                .unwrap_or(proj.light.fill_intensity as f64) as f32,
            rim_dir: parse_vec3(l.get("rim_dir"), proj.light.rim_dir).normalize(),
            rim_intensity: l["rim_intensity"]
                .as_f64()
                .unwrap_or(proj.light.rim_intensity as f64) as f32,
            rim_color: parse_color_or(l.get("rim_color"), proj.light.rim_color),
            shadow_strength: l["shadow_strength"]
                .as_f64()
                .unwrap_or(proj.light.shadow_strength as f64) as f32,
        };
    }
}

fn render_project_into_doc(
    workspace: &Workspace,
    design_path: &Path,
    proj: &Scene3DProject,
    args: &Value,
    visual_scope: Option<&DesignVisualScope>,
    extra_meta: Value,
) -> Result<Value> {
    let mut doc = read_doc(design_path)?;
    let prepared_preview = match preview::PreviewOptions::parse(args.get("preview"))? {
        Some(opts) => Some(preview::prepare_before_bounds(&doc, None, opts)?),
        None => None,
    };

    // Preserve previous dynamic textbook steps across incremental modeling calls!
    let prev_steps = doc.steps.clone();
    let auto_record = args["record_steps"].as_bool().unwrap_or(false);
    let scene = proj.to_render_scene(auto_record);
    let report = render_scene3d_to_doc(&mut doc, &scene, true)?;

    if !auto_record {
        doc.steps = prev_steps;
    }

    // Optional named textbook step snapshot for this exact modeling step!
    if let Some(step_title) = args["step_title"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let principle = args["step_principle"]
            .as_str()
            .or_else(|| args["note"].as_str())
            .map(str::trim)
            .unwrap_or("")
            .to_owned();
        let max_dim = doc.artboard.width.max(doc.artboard.height).max(1.0);
        let scale = (560.0 / max_dim).clamp(0.25, 1.0);
        let png = export_png(&doc, scale)?;
        let sw = (doc.artboard.width * scale).round().max(1.0) as u32;
        let sh = (doc.artboard.height * scale).round().max(1.0) as u32;
        let bm = DesignStepBookmark {
            title: step_title.to_owned(),
            principle,
            png_base64: B64.encode(&png),
            width: sw,
            height: sh,
        };
        if let Some(pos) = doc.steps.iter().position(|s| s.title == step_title) {
            doc.steps[pos] = bm;
        } else {
            if doc.steps.len() >= 16 {
                doc.steps.remove(0);
            }
            doc.steps.push(bm);
        }
    }

    write_doc(design_path, &doc)?;

    let obj_summaries: Vec<Value> = proj
        .objects
        .iter()
        .map(|o| {
            json!({
                "id": o.id,
                "name": o.name,
                "visible": o.visible,
                "vertices": o.mesh.vertices.len(),
                "faces": o.mesh.faces.len(),
                "foliage_dabs": o.mesh.foliage.len(),
            })
        })
        .collect();

    let mut out = json!({
        "path": relative_or_display(workspace, design_path),
        "abs_path": display_path(design_path).replace('\\', "/"),
        "style": proj.style,
        "object_count": proj.objects.len(),
        "objects": obj_summaries,
        "vertices": report.vertices,
        "faces": report.faces,
        "foliage_dabs": report.foliage_dabs,
        "step_count": doc.steps.len(),
    });
    if let (Some(dst), Some(src)) = (out.as_object_mut(), extra_meta.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    if let Some(note) = args["note"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        out["note"] = json!(note);
    }
    if let Some(prepared) = prepared_preview {
        out["preview"] = preview::finalize_preview(workspace, design_path, &doc, prepared, visual_scope)?;
    }
    Ok(out)
}

pub(super) fn handle_model3d_init(
    workspace: &Workspace,
    args: &Value,
    visual_scope: Option<&DesignVisualScope>,
) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let style = parse_style(args.get("style"), Render3DStyle::ClayWireframe);
    let mut proj = Scene3DProject::new(style);
    if args.get("materials").is_some() {
        proj.materials = parse_materials(args, style);
    }
    if let Some(w) = args["show_wireframe"].as_bool() {
        proj.show_wireframe = w;
    }
    if let Some(sc) = args["shadow_catcher"].as_bool() {
        proj.shadow_catcher = sc;
    }
    if let Some(cl) = args["crease_lines"].as_bool() {
        proj.crease_lines = cl;
    }
    if let Some(wet) = args["wetness"].as_f64() {
        proj.wetness = (wet as f32).clamp(0.0, 1.0);
    }
    if let Some(seed) = args["seed"].as_u64() {
        proj.seed = seed as u32;
    }
    apply_camera_and_light(&mut proj, args, false);

    let mut doc = DesignDocument::from_template(DesignTemplate::BlankSvg512);
    doc.artboard.width = args["width"].as_f64().unwrap_or(640.0).clamp(128.0, 2048.0) as f32;
    doc.artboard.height = args["height"].as_f64().unwrap_or(760.0).clamp(128.0, 2048.0) as f32;
    doc.artboard.name = args["title"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("3D 过程式建模工作台")
        .to_owned();
    let default_bg = match style {
        Render3DStyle::WatercolorPainterly => Rgba8::rgb(239, 236, 230),
        Render3DStyle::OriGlow => Rgba8::rgb(12, 24, 42),
        _ => Rgba8::rgb(245, 242, 235),
    };
    doc.artboard.background = parse_color_or(args.get("background"), default_bg);
    write_doc(&path, &doc)?;
    let proj_path = save_project(&path, &proj)?;

    render_project_into_doc(
        workspace,
        &path,
        &proj,
        args,
        visual_scope,
        json!({
            "created": true,
            "project_path": relative_or_display(workspace, &proj_path),
        }),
    )
}

pub(super) fn handle_model3d_add(
    workspace: &Workspace,
    args: &Value,
    visual_scope: Option<&DesignVisualScope>,
) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let mut proj = load_project(&path)?;
    let max_mat = proj.materials.len().saturating_sub(1);

    let list: Vec<Value> = if let Some(arr) = args["objects"].as_array() {
        arr.clone()
    } else {
        vec![args.clone()]
    };
    ensure!(!list.is_empty(), "model3d_add requires an object definition or `objects` array");

    let mut added_names = Vec::new();
    for (idx, item) in list.iter().enumerate() {
        let mut mesh = build_mesh_from_json(workspace, item, proj.style, max_mat, idx)?;
        let pos = parse_vec3(item.get("position"), Vec3::ZERO);
        let rot = parse_vec3(item.get("rotation_deg"), Vec3::ZERO).to_arr();
        let scl = parse_scale3(item.get("scale"));
        mesh.transform(&Mat4::from_trs(pos, rot, scl));
        if item["mirror_x"].as_bool().unwrap_or(false) {
            mesh = mirror_mesh_x(&mesh);
        }
        let name = item["name"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("部件_{:02}", proj.objects.len() + 1));
        let id = format!("obj_{:03}", proj.objects.len() + 1);
        proj.objects.push(SceneObject3D {
            id,
            name: name.clone(),
            mesh,
            visible: item["visible"].as_bool().unwrap_or(true),
            history: vec![format!("add:{}", item["kind"].as_str().unwrap_or("mesh"))],
        });
        added_names.push(name);
    }

    let auto_frame = args["auto_frame"].as_bool().unwrap_or(false);
    apply_camera_and_light(&mut proj, args, auto_frame);
    save_project(&path, &proj)?;

    render_project_into_doc(
        workspace,
        &path,
        &proj,
        args,
        visual_scope,
        json!({ "added": added_names }),
    )
}

pub(super) fn handle_model3d_modify(
    workspace: &Workspace,
    args: &Value,
    visual_scope: Option<&DesignVisualScope>,
) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let mut proj = load_project(&path)?;

    let target = args["target"]
        .as_str()
        .or_else(|| args["object"].as_str())
        .unwrap_or("")
        .trim()
        .to_owned();
    ensure!(!target.is_empty(), "`target` object name or id (or `*` for all) is required");

    let ops: Vec<Value> = if let Some(arr) = args["ops"].as_array() {
        arr.clone()
    } else {
        vec![args.clone()]
    };
    ensure!(!ops.is_empty(), "`ops` (or single `op`) must be provided");

    let mut applied = Vec::new();
    let mut deleted = false;

    for op_val in &ops {
        let op_name = op_val["op"]
            .as_str()
            .or_else(|| op_val["modifier"].as_str())
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if op_name == "delete" || op_name == "remove" {
            let before = proj.objects.len();
            if target == "*" {
                proj.objects.clear();
            } else {
                proj.objects.retain(|o| o.id != target && o.name != target);
            }
            if proj.objects.len() < before {
                deleted = true;
                applied.push("delete".to_owned());
            }
            continue;
        }

        let indices: Vec<usize> = if target == "*" {
            (0..proj.objects.len()).collect()
        } else if let Some(pos) = proj
            .objects
            .iter()
            .position(|o| o.id == target || o.name == target)
            .or_else(|| {
                let tl = target.to_ascii_lowercase();
                proj.objects
                    .iter()
                    .position(|o| o.name.to_ascii_lowercase().contains(&tl))
            })
        {
            vec![pos]
        } else {
            bail!("3D object `{target}` not found in scene");
        };

        for oi in indices {
            let obj = &mut proj.objects[oi];
            match op_name.as_str() {
                "sculpt" => {
                    let brush = match op_val["brush"]
                        .as_str()
                        .unwrap_or("inflate")
                        .trim()
                        .to_ascii_lowercase()
                        .as_str()
                    {
                        "push" | "grab" | "move" => SculptOp::Push,
                        "indent" | "carve" | "dig" => SculptOp::Indent,
                        "flatten" | "scrape" => SculptOp::Flatten,
                        "smooth" | "relax" => SculptOp::Smooth,
                        "pinch" | "crease" => SculptOp::Pinch,
                        _ => SculptOp::Inflate,
                    };
                    let center = parse_vec3(op_val.get("center"), Vec3::ZERO);
                    let radius = op_val["radius"].as_f64().unwrap_or(0.28) as f32;
                    let strength = op_val["strength"].as_f64().unwrap_or(0.12) as f32;
                    let dir = op_val
                        .get("direction")
                        .map(|v| parse_vec3(Some(v), Vec3::new(0.0, 0.0, 1.0)));
                    let mirror = op_val["mirror_x"].as_bool().unwrap_or(false);
                    let touched = sculpt_mesh(&mut obj.mesh, brush, center, radius, strength, dir, mirror);
                    obj.history.push(format!("sculpt:{brush:?}({touched})"));
                    applied.push(format!("sculpt:{brush:?}"));
                }
                "slice_plane" | "slice" | "planar_cut" => {
                    let origin = parse_vec3(op_val.get("origin"), Vec3::ZERO);
                    let normal = parse_vec3(op_val.get("normal"), Vec3::new(1.0, 0.0, 0.0));
                    let strength = op_val["strength"].as_f64().unwrap_or(1.0) as f32;
                    let mirror = op_val["mirror_x"].as_bool().unwrap_or(false);
                    let touched = slice_plane_mesh(&mut obj.mesh, origin, normal, strength, mirror);
                    obj.history.push(format!("slice_plane({touched})"));
                    applied.push("slice_plane".to_owned());
                }
                "subdivide" | "catmull_clark" | "subsurf" => {
                    let levels = op_val["levels"].as_u64().unwrap_or(1).clamp(1, 2) as usize;
                    subdivide_catmull_clark(&mut obj.mesh, levels);
                    obj.history.push(format!("subdivide:{levels}"));
                    applied.push(format!("subdivide:{levels}"));
                }
                "bevel" | "chamfer" => {
                    let amount = op_val["amount"].as_f64().unwrap_or(0.12) as f32;
                    bevel_mesh(&mut obj.mesh, amount);
                    obj.history.push(format!("bevel:{amount:.2}"));
                    applied.push("bevel".to_owned());
                }
                "mirror_x" | "mirror" => {
                    obj.mesh = mirror_mesh_x(&obj.mesh);
                    obj.history.push("mirror_x".to_owned());
                    applied.push("mirror_x".to_owned());
                }
                "transform" => {
                    let pos = parse_vec3(op_val.get("position"), Vec3::ZERO);
                    let rot = parse_vec3(op_val.get("rotation_deg"), Vec3::ZERO).to_arr();
                    let scl = parse_scale3(op_val.get("scale"));
                    obj.mesh.transform(&Mat4::from_trs(pos, rot, scl));
                    obj.history.push("transform".to_owned());
                    applied.push("transform".to_owned());
                }
                "set_shading" | "shading" => {
                    let flat = op_val["flat_shade"].as_bool().unwrap_or(false);
                    set_mesh_shading(&mut obj.mesh, flat);
                    obj.history.push(format!("flat_shade:{flat}"));
                    applied.push(format!("set_shading:{flat}"));
                }
                "set_visible" | "visible" => {
                    obj.visible = op_val["visible"].as_bool().unwrap_or(true);
                    applied.push(format!("visible:{}", obj.visible));
                }
                other => bail!(
                    "unsupported 3D modifier `{other}` (expected sculpt|slice_plane|subdivide|bevel|mirror_x|transform|set_shading|set_visible|delete)"
                ),
            }
        }
    }

    save_project(&path, &proj)?;
    render_project_into_doc(
        workspace,
        &path,
        &proj,
        args,
        visual_scope,
        json!({
            "target": target,
            "applied": applied,
            "deleted": deleted,
        }),
    )
}

pub(super) fn handle_model3d_scene(
    workspace: &Workspace,
    args: &Value,
    visual_scope: Option<&DesignVisualScope>,
) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let mut proj = load_project(&path)?;

    if args.get("style").is_some() {
        let new_style = parse_style(args.get("style"), proj.style);
        proj.style = new_style;
        // Apply sensible style defaults unless explicitly overridden in this call.
        if args.get("show_wireframe").is_none() {
            proj.show_wireframe = new_style == Render3DStyle::ClayWireframe;
        }
        if args.get("crease_lines").is_none() {
            proj.crease_lines = matches!(
                new_style,
                Render3DStyle::CharcoalPlanar | Render3DStyle::CharcoalRealistic
            );
        }
        if args.get("shadow_catcher").is_none() {
            proj.shadow_catcher = matches!(
                new_style,
                Render3DStyle::CharcoalPlanar
                    | Render3DStyle::CharcoalRealistic
                    | Render3DStyle::ClayWireframe
            );
        }
    }
    if let Some(w) = args["show_wireframe"].as_bool() {
        proj.show_wireframe = w;
    }
    if let Some(sc) = args["shadow_catcher"].as_bool() {
        proj.shadow_catcher = sc;
    }
    if let Some(cl) = args["crease_lines"].as_bool() {
        proj.crease_lines = cl;
    }
    if let Some(wet) = args["wetness"].as_f64() {
        proj.wetness = (wet as f32).clamp(0.0, 1.0);
    }
    if args.get("materials").is_some() {
        proj.materials = parse_materials(args, proj.style);
    }
    if args.get("callouts").is_some() {
        proj.callouts = parse_callouts(args.get("callouts"));
    }
    let auto_frame = args["auto_frame"].as_bool().unwrap_or(false);
    apply_camera_and_light(&mut proj, args, auto_frame);
    save_project(&path, &proj)?;

    render_project_into_doc(
        workspace,
        &path,
        &proj,
        args,
        visual_scope,
        json!({
            "shadow_catcher": proj.shadow_catcher,
            "crease_lines": proj.crease_lines,
            "callout_count": proj.callouts.len(),
        }),
    )
}

pub(super) fn handle_model3d_export_obj(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let proj = load_project(&path)?;
    let obj_text = export_project_obj(&proj);

    let out_path = if let Some(raw_out) = args["output_path"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        resolve_design_path(workspace, raw_out, false)?
    } else {
        path.with_extension("obj")
    };
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&out_path, &obj_text)
        .map_err(|e| anyhow!("failed to write OBJ `{}`: {e}", display_path(&out_path)))?;

    let total_v: usize = proj
        .objects
        .iter()
        .filter(|o| o.visible)
        .map(|o| o.mesh.vertices.len())
        .sum();
    let total_f: usize = proj
        .objects
        .iter()
        .filter(|o| o.visible)
        .map(|o| o.mesh.faces.len())
        .sum();

    Ok(json!({
        "path": relative_or_display(workspace, &path),
        "output_path": relative_or_display(workspace, &out_path),
        "abs_output_path": display_path(&out_path).replace('\\', "/"),
        "bytes": obj_text.len(),
        "vertices": total_v,
        "faces": total_f,
    }))
}
