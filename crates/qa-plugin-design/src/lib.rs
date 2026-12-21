//! Built-in `design` plugin: gives the AI full, human-equivalent real-time control
//! over QuickAgent's native Rust Vector / SVG / UI / Krita-style Tiled Raster Studio.

mod batch_tools;
mod inspect_visual;
mod model3d_tools;
mod photo_pro_tools;
pub(crate) mod photo_tools;
mod preview;
mod proto_tools;
mod region_tools;
mod review;
mod scene3d_tools;
mod schema;
mod sketch_tools;

use codex_workspace_mcp::plugin_host::{
    DesignPluginHooks, DesignVisualScope, NativeContributions, NativeTool, Package, ToolHandler,
    ToolPermission, Workspace, current_design_visual_scope,
    file_edit::{display_path, strip_verbatim_prefix, workspace_path},
    load_builtin_static, register_design_plugin, resources_root,
};
#[cfg(test)]
use codex_workspace_mcp::plugin_host::VisualContext;
use anyhow::{Context, Result, anyhow, bail, ensure};
use rust_design::raster::{AngleProfile, PressureProfile};
use rust_design::{
    BlendMode, BrushPresetId, DesignDocument, DesignNode, DesignTemplate, GradientMapPreset,
    ImportedBrush, LayerFilters, LayerMask, NodeKind, Paint, PosterFontStyle, PosterTextStyle,
    Rgba8, StrokeStyle, TextAlign, TiledBitmap, export_png, export_svg, format_svg_path_d,
    import_svg, load_brushes_from_dir, load_qdesign, parse_svg_path_d, save_qdesign,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

/// Register the `design` builtin plugin and its generative-fill hook into `codex-workspace-mcp`.
/// Called once during bridge/desktop startup so core backend builds never depend on `rust-design`.
pub fn register() {
    register_design_plugin(DesignPluginHooks {
        package,
        generative_fill: |state, workspace, args, cancel| {
            Box::pin(photo_tools::handle_generative_fill_with_state(
                state, workspace, args, cancel,
            ))
        },
    });
}

pub fn package() -> Result<Package> {
    let handler: ToolHandler = Arc::new(|workspace, name, args| {
        Box::pin(async move {
            let scope = current_design_visual_scope();
            tokio::task::spawn_blocking(move || dispatch_with_scope(&workspace, &name, &args, scope.as_ref()))
                .await
                .context("design tool worker panicked")?
        })
    });

    let mut tools = BTreeMap::new();
    for definition in schema::tool_definitions() {
        let name = definition["name"]
            .as_str()
            .ok_or_else(|| anyhow!("design tool schema missing name"))?
            .to_owned();
        let permission = match name.as_str() {
            "design__inspect"
            | "design__focus_view"
            | "design__analyze_proportions"
            | "design__compare_proportions"
            | "design__transform_proportions"
            | "design__measure_landmarks"
            | "design__measure_contour"
            | "design__fit_curve"
            | "design__compare_contour"
            | "design__sample_profile"
            | "design__find_edges"
            | "design__inspect_visual"
            | "design__analyze_region"
            | "design__list_checkpoints"
            | "design__recall_strategies"
            | "design__analyze_reference" => ToolPermission::ReadOnly,
            _ => ToolPermission::WorkspaceWrite,
        };
        tools.insert(
            name,
            NativeTool {
                definition,
                handler: handler.clone(),
                permission,
            },
        );
    }

    let contributions = Arc::new(NativeContributions {
        tools,
        frontend_entries: Vec::new(),
        on_unmount: None,
    });
    let root = resources_root();
    load_builtin_static(
        &root.join("src/server/builtin_plugins/design"),
        contributions,
    )
}

#[cfg(test)]
fn dispatch(workspace: &Workspace, name: &str, args: &Value) -> Result<Value> {
    dispatch_with_scope(workspace, name, args, None)
}

fn dispatch_with_scope(
    workspace: &Workspace,
    name: &str,
    args: &Value,
    visual_scope: Option<&DesignVisualScope>,
) -> Result<Value> {
    let mut out = match name {
        "design__inspect" => handle_inspect(workspace, args),
        "design__inspect_visual" => inspect_visual::handle_inspect_visual(workspace, args, visual_scope),
        "design__analyze_proportions"
        | "design__compare_proportions"
        | "design__transform_proportions"
        | "design__measure_landmarks"
        | "design__measure_contour"
        | "design__fit_curve"
        | "design__compare_contour"
        | "design__sample_profile"
        | "design__find_edges"
        | "design__overlay_reference"
        | "design__compare_reference"
        | "design__compare_versions"
        | "design__analyze_region"
        | "design__create_checkpoint"
        | "design__list_checkpoints"
        | "design__restore_checkpoint"
        | "design__recall_strategies"
        | "design__review_strategy" => {
            review::run(workspace, name, args, visual_scope)
        },
        "design__create_document" => handle_create_document(workspace, args),
        "design__compose_svg" => handle_compose_svg(workspace, args),
        "design__add_layer" => handle_add_layer(workspace, args),
        "design__update_layer" => handle_update_layer(workspace, args),
        "design__delete_layer" => handle_delete_layer(workspace, args),
        "design__reorder_layer" => handle_reorder_layer(workspace, args),
        "design__align_layers" => handle_align_layers(workspace, args),
        "design__paint_stroke" => handle_paint_stroke(workspace, args, visual_scope),
        "design__paint_region" => region_tools::handle_paint_region(workspace, args, visual_scope),
        "design__lift_tone" => sketch_tools::handle_lift_tone(workspace, args, visual_scope),
        "design__hatch_block" => sketch_tools::handle_hatch_block(workspace, args, visual_scope),
        "design__hatch_groups" => sketch_tools::handle_hatch_groups(workspace, args, visual_scope),
        "design__sketch_guide" => sketch_tools::handle_sketch_guide(workspace, args, visual_scope),
        "design__shadow_band" => sketch_tools::handle_shadow_band(workspace, args, visual_scope),
        "design__blend_tone" => sketch_tools::handle_blend_tone(workspace, args, visual_scope),
        "design__draw_structure" => region_tools::handle_draw_structure(workspace, args, visual_scope),
        "design__record_step" => region_tools::handle_record_step(workspace, args),
        "design__analyze_reference" => region_tools::handle_analyze_reference(workspace, args),
        "design__ruler_view" => preview::tool_ruler_view(workspace, args, visual_scope),
        "design__render_3d_scene" => scene3d_tools::handle_render_3d_scene(workspace, args, visual_scope),
        "design__model3d_init" => model3d_tools::handle_model3d_init(workspace, args, visual_scope),
        "design__model3d_add" => model3d_tools::handle_model3d_add(workspace, args, visual_scope),
        "design__model3d_modify" => model3d_tools::handle_model3d_modify(workspace, args, visual_scope),
        "design__model3d_scene" => model3d_tools::handle_model3d_scene(workspace, args, visual_scope),
        "design__model3d_export_obj" => model3d_tools::handle_model3d_export_obj(workspace, args),
        "design__import_image" => photo_tools::handle_import_image(workspace, args),
        "design__crop_artboard" => photo_tools::handle_crop_artboard(workspace, args),
        "design__build_mask" => photo_tools::handle_build_mask(workspace, args),
        "design__extract_subject" => photo_tools::handle_extract_subject(workspace, args),
        "design__inpaint_remove" => photo_tools::handle_inpaint_remove(workspace, args),
        "design__clone_stamp" => photo_tools::handle_clone_stamp(workspace, args),
        "design__generative_fill" => photo_tools::handle_generative_fill_local(workspace, args),
        "design__apply_lens_blur" => photo_tools::handle_apply_lens_blur(workspace, args),
        "design__adjust_photo" => photo_tools::handle_adjust_photo(workspace, args),
        "design__liquify" => photo_pro_tools::handle_liquify(workspace, args),
        "design__color_grade_pro" => photo_pro_tools::handle_color_grade_pro(workspace, args),
        "design__frequency_separation" => photo_pro_tools::handle_frequency_separation(workspace, args),
        "design__perspective_warp" => photo_pro_tools::handle_perspective_warp(workspace, args),
        "design__export_png" => handle_export_png(workspace, args),
        "design__focus_view" => handle_focus_view(workspace, args),
        "design__coach_step" => handle_coach_step(workspace, args),
        "design__proto_add_screen" => proto_tools::handle_proto_add_screen(workspace, args),
        "design__proto_link" => proto_tools::handle_proto_link(workspace, args),
        "design__proto_annotate" => proto_tools::handle_proto_annotate(workspace, args),
        "design__proto_export_html" => proto_tools::handle_proto_export_html(workspace, args),
        "design__proto_design_system" => proto_tools::handle_proto_design_system(workspace, args),
        "design__proto_export_code" => proto_tools::handle_proto_export_code(workspace, args),
        "design__proto_theme_variant" => proto_tools::handle_proto_theme_variant(workspace, args),
        "design__attach_source_script" => proto_tools::handle_attach_source_script(workspace, args),
        "design__get_source_script" => proto_tools::handle_get_source_script(workspace, args),
        "design__exec_batch" => batch_tools::handle_exec_batch(workspace, args, visual_scope),
        other => bail!("unknown design tool: {other}"),
    }?;
    if let Some(scope) = visual_scope
        && !scope.visual.task_id().is_empty()
        && let Some(obj) = out.as_object_mut()
    {
        obj.entry("task_id".to_owned())
            .or_insert_with(|| json!(scope.visual.task_id()));
    }
    Ok(out)
}

pub(crate) fn resolve_design_path(workspace: &Workspace, raw: &str, require_ext: bool) -> Result<PathBuf> {
    let trimmed = raw.trim();
    ensure!(!trimmed.is_empty(), "path must not be empty");
    let root = args_workspace_root(workspace);
    let candidate = Path::new(trimmed);
    let resolved = if candidate.is_absolute() {
        let cleaned = strip_verbatim_prefix(candidate);
        // Ensure absolute paths without parent traversal are normalized consistently.
        ensure!(
            !cleaned
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir)),
            "parent traversal (`..`) is not allowed in design path"
        );
        cleaned
    } else {
        workspace_path(&root, trimmed)?
    };
    if require_ext {
        let ext = resolved
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        ensure!(
            matches!(ext.as_str(), "svg" | "qdesign"),
            "design file must end with .svg or .qdesign (got `{}`)",
            display_path(&resolved)
        );
    }
    Ok(resolved)
}

fn args_workspace_root(workspace: &Workspace) -> PathBuf {
    strip_verbatim_prefix(workspace.root())
}

fn is_qdesign(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("qdesign"))
}

pub(crate) fn read_doc(path: &Path) -> Result<DesignDocument> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("failed to read {}", display_path(path)))?;
    if is_qdesign(path) {
        load_qdesign(&raw)
    } else {
        import_svg(&raw)
    }
}

pub(crate) fn write_doc(path: &Path, doc: &DesignDocument) -> Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .with_context(|| format!("failed to create directory {}", display_path(parent)))?;
    let content = if is_qdesign(path) {
        save_qdesign(doc)?
    } else {
        export_svg(doc)
    };
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let fname = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("design");
    let tmp = parent.join(format!(".{fname}.qa-tmp-{}-{seq}", std::process::id()));
    fs::write(&tmp, content.as_bytes())
        .with_context(|| format!("failed to write temp file {}", display_path(&tmp)))?;
    if let Err(err) = fs::rename(&tmp, path) {
        // Windows `MoveFile` cannot overwrite an existing target without removing it first.
        #[cfg(windows)]
        {
            let _ = fs::remove_file(path);
            if fs::rename(&tmp, path).is_ok() {
                return Ok(());
            }
        }
        let _ = fs::remove_file(&tmp);
        return Err(err)
            .with_context(|| format!("failed to atomically commit {}", display_path(path)));
    }
    Ok(())
}

pub(crate) fn relative_or_display(workspace: &Workspace, path: &Path) -> String {
    let clean_path = strip_verbatim_prefix(path);
    let clean_root = strip_verbatim_prefix(workspace.root());
    if let Ok(rel) = clean_path.strip_prefix(&clean_root) {
        return rel.to_string_lossy().replace('\\', "/");
    }
    display_path(&clean_path).replace('\\', "/")
}

fn node_summary(index: usize, node: &DesignNode) -> Value {
    let [x, y, w, h] = node.bounds();
    let mut obj = json!({
        "index": index,
        "id": node.id,
        "name": node.name,
        "kind": match &node.kind {
            NodeKind::Rect { .. } => "rect",
            NodeKind::Ellipse { .. } => "ellipse",
            NodeKind::Line { .. } => "line",
            NodeKind::Path { .. } => "path",
            NodeKind::Text { .. } => "text",
            NodeKind::Raster { .. } => "raster",
            NodeKind::Image { .. } => "image",
        },
        "kind_label": node.kind_badge(),
        "visible": node.visible,
        "locked": node.locked,
        "opacity": node.opacity,
        "blend_mode": node.blend_mode.svg_css(),
        "bounds": [x, y, w, h],
    });
    if let Some(map) = obj.as_object_mut() {
        match &node.kind {
            NodeKind::Rect { radius, fill, stroke, .. } => {
                map.insert("radius".into(), json!(radius));
                map.insert("fill".into(), paint_summary(fill));
                if let Some(st) = stroke {
                    map.insert("stroke".into(), stroke_summary(st));
                }
            }
            NodeKind::Ellipse { fill, stroke, .. } => {
                map.insert("fill".into(), paint_summary(fill));
                if let Some(st) = stroke {
                    map.insert("stroke".into(), stroke_summary(st));
                }
            }
            NodeKind::Line { x1, y1, x2, y2, stroke } => {
                map.insert("line".into(), json!([x1, y1, x2, y2]));
                map.insert("stroke".into(), stroke_summary(stroke));
            }
            NodeKind::Path { points, closed, fill, stroke } => {
                map.insert("points_count".into(), json!(points.len()));
                map.insert("closed".into(), json!(closed));
                map.insert("d".into(), json!(format_svg_path_d(points, *closed)));
                if points.len() <= 32 {
                    let anchors: Vec<Value> = points
                        .iter()
                        .enumerate()
                        .map(|(i, pt)| {
                            json!({
                                "index": i,
                                "anchor": pt.anchor,
                                "handle_in": pt.handle_in,
                                "handle_out": pt.handle_out,
                            })
                        })
                        .collect();
                    map.insert("anchors".into(), json!(anchors));
                }
                map.insert("fill".into(), paint_summary(fill));
                if let Some(st) = stroke {
                    map.insert("stroke".into(), stroke_summary(st));
                }
            }
            NodeKind::Text { content, font_size, bold, color, align, .. } => {
                map.insert("content".into(), json!(content));
                map.insert("font_size".into(), json!(font_size));
                map.insert("bold".into(), json!(bold));
                map.insert("color".into(), json!(color.to_hex()));
                map.insert("align".into(), json!(match align {
                    TextAlign::Left => "left",
                    TextAlign::Center => "center",
                    TextAlign::Right => "right",
                }));
            }
            NodeKind::Raster { bitmap } => {
                map.insert("tiles_count".into(), json!(bitmap.tiles.len()));
            }
            NodeKind::Image { img_width, img_height, mask_png_base64, adjustments, .. } => {
                map.insert("image_size".into(), json!([img_width, img_height]));
                map.insert("has_mask".into(), json!(mask_png_base64.is_some()));
                map.insert("adjustments".into(), json!(adjustments));
            }
        }
        if node.clip_to_below {
            map.insert("clip_to_below".into(), json!(true));
        }
        if let Some(lm) = &node.layer_mask {
            map.insert(
                "layer_mask".into(),
                json!({ "inverted": lm.inverted, "tiles_count": lm.bitmap.tiles.len() }),
            );
        }
        if !node.filters.is_default() {
            map.insert("filters".into(), json!(node.filters));
        }
        if !node.text_style.is_default() {
            map.insert("text_style".into(), json!(node.text_style));
        }
    }
    obj
}

fn paint_summary(paint: &Paint) -> Value {
    match paint {
        Paint::None => json!("none"),
        Paint::Solid { color } => json!(color.to_hex()),
        Paint::LinearGradient { start, end, from, to } => json!({
            "type": "linear_gradient",
            "from": from.to_hex(),
            "to": to.to_hex(),
            "start": start,
            "end": end,
        }),
        Paint::MultiLinearGradient { start, end, stops } => json!({
            "type": "multi_linear_gradient",
            "start": start,
            "end": end,
            "stops": stops.iter().map(|s| json!({ "offset": s.offset, "color": s.color.to_hex() })).collect::<Vec<_>>(),
        }),
        Paint::RadialGradient { center, focal, radius, stops } => json!({
            "type": "radial_gradient",
            "center": center,
            "focal": focal,
            "radius": radius,
            "stops": stops.iter().map(|s| json!({ "offset": s.offset, "color": s.color.to_hex() })).collect::<Vec<_>>(),
        }),
    }
}

fn stroke_summary(st: &StrokeStyle) -> Value {
    json!({
        "color": st.color.to_hex(),
        "width": st.width,
        "dashed": st.dashed,
    })
}

pub(crate) fn parse_blend_mode(raw: &str) -> Result<BlendMode> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "normal" => Ok(BlendMode::Normal),
        "multiply" => Ok(BlendMode::Multiply),
        "screen" => Ok(BlendMode::Screen),
        "overlay" => Ok(BlendMode::Overlay),
        "color_dodge" | "color-dodge" | "dodge" => Ok(BlendMode::ColorDodge),
        "linear_dodge" | "linear-dodge" | "add" | "plus" | "add_glow" => Ok(BlendMode::LinearDodge),
        "soft_light" | "soft-light" | "softlight" => Ok(BlendMode::SoftLight),
        "hard_light" | "hard-light" | "hardlight" => Ok(BlendMode::HardLight),
        "color_burn" | "color-burn" | "burn" => Ok(BlendMode::ColorBurn),
        "darken" => Ok(BlendMode::Darken),
        "color" => Ok(BlendMode::Color),
        "luminosity" => Ok(BlendMode::Luminosity),
        other => bail!(
            "unsupported blend_mode `{other}` (expected normal|multiply|screen|overlay|color_dodge|linear_dodge|soft_light|hard_light|color_burn|darken|color|luminosity)"
        ),
    }
}

fn apply_layer_filters_from_args(filters: &mut LayerFilters, args: &Value) {
    let Some(obj) = args.get("filters").and_then(Value::as_object) else {
        return;
    };
    if obj.get("reset").and_then(Value::as_bool).unwrap_or(false) {
        *filters = LayerFilters::default();
    }
    if let Some(v) = obj.get("blur_px").and_then(Value::as_f64) {
        filters.blur_px = (v as f32).clamp(0.0, 64.0);
    }
    if let Some(v) = obj.get("motion_blur_px").and_then(Value::as_f64) {
        filters.motion_blur_px = (v as f32).clamp(0.0, 64.0);
    }
    if let Some(v) = obj.get("motion_blur_angle_deg").and_then(Value::as_f64) {
        filters.motion_blur_angle_deg = (v as f32).clamp(-180.0, 180.0);
    }
    if let Some(v) = obj.get("bloom_strength").and_then(Value::as_f64) {
        filters.bloom_strength = (v as f32).clamp(0.0, 2.0);
    }
    if let Some(v) = obj.get("bloom_radius").and_then(Value::as_f64) {
        filters.bloom_radius = (v as f32).clamp(2.0, 64.0);
    }
    if let Some(v) = obj.get("chromatic_aberration_px").and_then(Value::as_f64) {
        filters.chromatic_aberration_px = (v as f32).clamp(0.0, 12.0);
    }
    if let Some(v) = obj.get("hue_shift_deg").and_then(Value::as_f64) {
        filters.hue_shift_deg = (v as f32).clamp(-180.0, 180.0);
    }
    if let Some(v) = obj.get("saturation").and_then(Value::as_f64) {
        filters.saturation = (v as f32).clamp(-1.0, 1.0);
    }
    if let Some(v) = obj.get("lightness").and_then(Value::as_f64) {
        filters.lightness = (v as f32).clamp(-1.0, 1.0);
    }
    if let Some(v) = obj.get("brightness").and_then(Value::as_f64) {
        filters.brightness = (v as f32).clamp(-0.5, 0.5);
    }
    if let Some(v) = obj.get("contrast").and_then(Value::as_f64) {
        filters.contrast = (v as f32).clamp(-0.5, 0.5);
    }
    if let Some(gm) = obj.get("gradient_map").and_then(Value::as_str)
        && let Some(preset) = GradientMapPreset::from_name(gm)
    {
        filters.gradient_map = preset;
        if preset != GradientMapPreset::None && filters.gradient_map_strength <= 0.01 {
            filters.gradient_map_strength = 0.65;
        }
    }
    if let Some(v) = obj.get("gradient_map_strength").and_then(Value::as_f64) {
        filters.gradient_map_strength = (v as f32).clamp(0.0, 1.0);
    }
}

fn apply_poster_text_style_from_args(ts: &mut PosterTextStyle, args: &Value) {
    let src = args.get("text_style").filter(|v| v.is_object()).unwrap_or(args);
    if let Some(fs) = src.get("font_style").and_then(Value::as_str)
        && let Some(parsed) = PosterFontStyle::from_name(fs)
    {
        ts.font_style = parsed;
    }
    if let Some(v) = src.get("letter_spacing").and_then(Value::as_f64) {
        ts.letter_spacing = (v as f32).clamp(-6.0, 48.0);
    }
    if let Some(v) = src.get("line_height").and_then(Value::as_f64) {
        ts.line_height = (v as f32).clamp(0.0, 3.0);
    }
    if let Some(v) = src.get("vertical").and_then(Value::as_bool) {
        ts.vertical = v;
    }
    if let Some(sc) = src
        .get("stroke_color")
        .or_else(|| args.get("text_stroke_color"))
        .and_then(Value::as_str)
    {
        if sc.eq_ignore_ascii_case("none") {
            ts.stroke_color = None;
            ts.stroke_width = 0.0;
        } else if let Some(col) = Rgba8::from_hex(sc) {
            ts.stroke_color = Some(col);
            if ts.stroke_width <= 0.05 {
                ts.stroke_width = 2.0;
            }
        }
    }
    if let Some(v) = src
        .get("stroke_width")
        .or_else(|| args.get("text_stroke_width"))
        .and_then(Value::as_f64)
    {
        ts.stroke_width = (v as f32).clamp(0.0, 24.0);
    }
    if let Some(gc) = src.get("glow_color").and_then(Value::as_str) {
        if gc.eq_ignore_ascii_case("none") {
            ts.glow_color = None;
            ts.glow_radius = 0.0;
        } else if let Some(col) = Rgba8::from_hex(gc) {
            ts.glow_color = Some(col);
            if ts.glow_radius <= 0.05 {
                ts.glow_radius = 8.0;
            }
        }
    }
    if let Some(v) = src.get("glow_radius").and_then(Value::as_f64) {
        ts.glow_radius = (v as f32).clamp(0.0, 48.0);
    }
}

fn apply_layer_mask_action(node: &mut DesignNode, args: &Value) {
    let Some(raw) = args.get("layer_mask").and_then(Value::as_str) else {
        return;
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "reveal_all" | "add" | "white" => node.layer_mask = Some(LayerMask::reveal_all()),
        "hide_all" | "black" => node.layer_mask = Some(LayerMask::hide_all()),
        "invert" => {
            if let Some(lm) = node.layer_mask.as_mut() {
                lm.inverted = !lm.inverted;
            }
        }
        "remove" | "delete" | "none" => node.layer_mask = None,
        _ => {}
    }
}

fn parse_text_align(raw: &str) -> Result<TextAlign> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "left" | "start" => Ok(TextAlign::Left),
        "center" | "middle" => Ok(TextAlign::Center),
        "right" | "end" => Ok(TextAlign::Right),
        other => bail!("unsupported align `{other}` (expected left|center|right)"),
    }
}

fn parse_paint_from_args(args: &Value) -> Result<Option<Paint>> {
    if let Some(grad) = args.get("gradient").and_then(Value::as_object) {
        let from_s = grad
            .get("from")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("gradient.from must be a hex color string"))?;
        let to_s = grad
            .get("to")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("gradient.to must be a hex color string"))?;
        let from = Rgba8::from_hex(from_s)
            .ok_or_else(|| anyhow!("invalid gradient.from color `{from_s}`"))?;
        let to = Rgba8::from_hex(to_s)
            .ok_or_else(|| anyhow!("invalid gradient.to color `{to_s}`"))?;
        let start = parse_vec2(grad.get("start")).unwrap_or([0.0, 0.0]);
        let end = parse_vec2(grad.get("end")).unwrap_or([1.0, 1.0]);
        return Ok(Some(Paint::LinearGradient { start, end, from, to }));
    }
    if let Some(fill_s) = args.get("fill").and_then(Value::as_str) {
        if fill_s.trim().eq_ignore_ascii_case("none") || fill_s.trim().is_empty() {
            return Ok(Some(Paint::None));
        }
        let c = Rgba8::from_hex(fill_s)
            .ok_or_else(|| anyhow!("invalid fill hex color `{fill_s}`"))?;
        return Ok(Some(Paint::solid(c)));
    }
    Ok(None)
}

fn parse_stroke_from_args(args: &Value, existing: Option<&StrokeStyle>) -> Result<Option<Option<StrokeStyle>>> {
    let has_stroke = args.get("stroke").is_some();
    let has_width = args.get("stroke_width").is_some();
    let has_dashed = args.get("dashed").is_some();
    if !has_stroke && !has_width && !has_dashed {
        return Ok(None);
    }
    if let Some(s) = args.get("stroke").and_then(Value::as_str)
        && (s.trim().eq_ignore_ascii_case("none") || s.trim().is_empty())
    {
        return Ok(Some(None));
    }
    let color = if let Some(s) = args.get("stroke").and_then(Value::as_str) {
        Rgba8::from_hex(s).ok_or_else(|| anyhow!("invalid stroke hex color `{s}`"))?
    } else if let Some(ex) = existing {
        ex.color
    } else {
        Rgba8::rgb(15, 118, 110)
    };
    let width = args
        .get("stroke_width")
        .and_then(Value::as_f64)
        .map(|v| (v as f32).clamp(0.25, 64.0))
        .or_else(|| existing.map(|e| e.width))
        .unwrap_or(2.0);
    let dashed = args
        .get("dashed")
        .and_then(Value::as_bool)
        .or_else(|| existing.map(|e| e.dashed))
        .unwrap_or(false);
    Ok(Some(Some(StrokeStyle { color, width, dashed, paint: None })))
}

pub(crate) fn parse_vec2(val: Option<&Value>) -> Option<[f32; 2]> {
    let arr = val?.as_array()?;
    if arr.len() < 2 {
        return None;
    }
    Some([arr[0].as_f64()? as f32, arr[1].as_f64()? as f32])
}

pub(crate) fn find_layer_index(doc: &DesignDocument, args: &Value) -> Result<usize> {
    if let Some(id) = args.get("layer_id").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
        if let Some(idx) = doc.layers.iter().position(|n| n.id == id) {
            return Ok(idx);
        }
        bail!("layer_id `{id}` not found");
    }
    if let Some(name) = args
        .get("layer_name")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        if let Some(idx) = doc.layers.iter().rposition(|n| n.name == name) {
            return Ok(idx);
        }
        bail!("layer_name `{name}` not found");
    }
    bail!("either layer_id or layer_name is required")
}

fn installed_design_brushes_dir() -> Option<PathBuf> {
    if let Some(env_dir) = std::env::var_os("GROW_DATA_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(env_dir).join("design-brushes"));
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(|base| PathBuf::from(base).join("com.grow.agent").join("design-brushes"))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|h| {
            PathBuf::from(h)
                .join("Library")
                .join("Application Support")
                .join("com.grow.agent")
                .join("design-brushes")
        })
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(xdg).join("com.grow.agent").join("design-brushes"));
        }
        std::env::var_os("HOME").map(|h| {
            PathBuf::from(h)
                .join(".local")
                .join("share")
                .join("com.grow.agent")
                .join("design-brushes")
        })
    }
}

#[derive(Clone)]
struct InstalledBrushCache {
    dir: PathBuf,
    fingerprint: Vec<(String, u64, u128)>,
    brushes: Arc<Vec<ImportedBrush>>,
}

fn design_brushes_fingerprint(dir: &Path) -> Vec<(String, u64, u128)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut fp = Vec::new();
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let mtime_nanos = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        fp.push((name, meta.len(), mtime_nanos));
    }
    fp.sort();
    fp
}

fn load_installed_brushes_from_cached(dir: &Path) -> Arc<Vec<ImportedBrush>> {
    use std::sync::{OnceLock, RwLock};

    static CACHE: OnceLock<RwLock<Option<InstalledBrushCache>>> = OnceLock::new();
    let lock = CACHE.get_or_init(|| RwLock::new(None));
    let fp = design_brushes_fingerprint(dir);
    if let Ok(guard) = lock.read()
        && let Some(entry) = guard.as_ref()
        && entry.dir == dir
        && entry.fingerprint == fp
    {
        return Arc::clone(&entry.brushes);
    }
    let loaded = Arc::new(load_brushes_from_dir(dir));
    if let Ok(mut guard) = lock.write() {
        *guard = Some(InstalledBrushCache {
            dir: dir.to_path_buf(),
            fingerprint: fp,
            brushes: Arc::clone(&loaded),
        });
    }
    loaded
}

pub(crate) fn load_installed_brushes() -> Arc<Vec<ImportedBrush>> {
    match installed_design_brushes_dir().filter(|d| d.is_dir()) {
        Some(dir) => load_installed_brushes_from_cached(&dir),
        None => Arc::new(Vec::new()),
    }
}

pub(crate) fn find_installed_brush<'a>(brushes: &'a [ImportedBrush], raw: &str) -> Option<&'a ImportedBrush> {
    let q = raw.trim().to_ascii_lowercase();
    if q.is_empty() {
        return None;
    }
    brushes
        .iter()
        .find(|b| b.id.eq_ignore_ascii_case(&q) || b.name.eq_ignore_ascii_case(&q))
        .or_else(|| {
            brushes.iter().find(|b| {
                b.id.to_ascii_lowercase().contains(&q) || b.name.to_ascii_lowercase().contains(&q)
            })
        })
}

fn handle_inspect(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let doc = read_doc(&path)?;
    let include_svg = args["include_svg"].as_bool().unwrap_or(false);
    let layers: Vec<Value> = doc
        .layers
        .iter()
        .enumerate()
        .map(|(i, n)| node_summary(i, n))
        .collect();
    let installed_brushes: Vec<String> = load_installed_brushes()
        .iter()
        .map(|b| b.name.clone())
        .collect();
    let steps_summary: Vec<Value> = doc
        .steps
        .iter()
        .enumerate()
        .map(|(i, s)| {
            json!({
                "index": i,
                "title": s.title,
                "principle": s.principle,
                "width": s.width,
                "height": s.height,
            })
        })
        .collect();
    let mut out = json!({
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "artboard": {
            "name": doc.artboard.name,
            "width": doc.artboard.width,
            "height": doc.artboard.height,
            "background": doc.artboard.background.to_hex(),
        },
        "layer_count": doc.layers.len(),
        "layers": layers,
        "swatches": doc.swatches.iter().map(|c| c.to_hex()).collect::<Vec<_>>(),
        "installed_brushes": installed_brushes,
        "steps": steps_summary,
        "screens": doc.effective_screens(),
        "links": doc.links,
        "annotations": doc.annotations,
        "source_script": doc.source_script.as_ref().map(|s| json!({
            "attached": true,
            "language": s.language,
            "path": s.path,
            "run_command": s.run_command,
            "line_count": s.line_count(),
            "note": s.note,
            "hint": "此画稿内置了过程生成源码脚本！需要局部修改时请先调用 design__get_source_script 读取源码，精准修改对应部位代码后重跑，切勿整幅推倒重画。",
        })),
    });
    if include_svg && let Some(obj) = out.as_object_mut() {
        obj.insert("svg".into(), json!(export_svg(&doc)));
    }
    Ok(out)
}

fn handle_create_document(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let tpl = match args["template"].as_str().unwrap_or("blank_svg_512") {
        "vector_leaf_icon" => DesignTemplate::VectorLeafIcon,
        "ui_dashboard_card" => DesignTemplate::UiDashboardCard,
        "mobile_app_screen" => DesignTemplate::MobileAppScreen,
        "mobile_prototype_flow" => DesignTemplate::MobilePrototypeFlow,
        _ => DesignTemplate::BlankSvg512,
    };
    let mut doc = DesignDocument::from_template(tpl);
    if let Some(name) = args["name"].as_str().filter(|s| !s.trim().is_empty()) {
        doc.artboard.name = name.trim().to_owned();
    }
    if let Some(grain) = args["paper_grain"].as_f64() {
        doc.paper_grain = (grain as f32).clamp(0.0, 1.0);
    }
    if let Some(w) = args["width"].as_f64() {
        doc.artboard.width = (w as f32).clamp(32.0, 8192.0);
    }
    if let Some(h) = args["height"].as_f64() {
        doc.artboard.height = (h as f32).clamp(32.0, 8192.0);
    }
    if let Some(bg) = args["background"].as_str() {
        doc.artboard.background = Rgba8::from_hex(bg)
            .ok_or_else(|| anyhow!("invalid background color `{bg}`"))?;
    }
    if let Some(grain) = args["paper_grain"].as_f64() {
        doc.paper_grain = (grain as f32).clamp(0.0, 1.0);
    }
    write_doc(&path, &doc)?;
    Ok(json!({
        "created": true,
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "artboard": {
            "name": doc.artboard.name,
            "width": doc.artboard.width,
            "height": doc.artboard.height,
            "background": doc.artboard.background.to_hex(),
        },
        "layer_count": doc.layers.len(),
        "layer_id": doc.layers.last().map(|n| n.id.clone()),
    }))
}

fn handle_compose_svg(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let svg_raw = args["svg"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| anyhow!("svg must be a non-empty SVG document string"))?;
    let path = resolve_design_path(workspace, raw_path, true)?;
    let mode = args["mode"].as_str().unwrap_or("create");
    let parsed = import_svg(svg_raw).context("failed to parse SVG markup")?;
    let existed = path.is_file();

    let mut doc = if mode == "append" && existed {
        let mut cur = read_doc(&path)?;
        cur.layers.extend(parsed.layers);
        cur
    } else {
        parsed
    };
    if let Some(name) = args["name"].as_str().filter(|s| !s.trim().is_empty()) {
        doc.artboard.name = name.trim().to_owned();
    }
    if let Some(grain) = args["paper_grain"].as_f64() {
        doc.paper_grain = (grain as f32).clamp(0.0, 1.0);
    }
    write_doc(&path, &doc)?;
    let layers: Vec<Value> = doc
        .layers
        .iter()
        .enumerate()
        .map(|(i, n)| node_summary(i, n))
        .collect();
    Ok(json!({
        "created": !existed || mode == "create",
        "mode": mode,
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "artboard": {
            "name": doc.artboard.name,
            "width": doc.artboard.width,
            "height": doc.artboard.height,
        },
        "layer_count": doc.layers.len(),
        "layer_id": doc.layers.last().map(|n| n.id.clone()),
        "layers": layers,
    }))
}

fn handle_add_layer(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let existed = path.is_file();
    let mut doc = if existed {
        read_doc(&path)?
    } else {
        DesignDocument::from_template(DesignTemplate::BlankSvg512)
    };

    let kind_str = args["kind"]
        .as_str()
        .ok_or_else(|| anyhow!("kind is required"))?;
    let x = args["x"].as_f64().unwrap_or(64.0) as f32;
    let y = args["y"].as_f64().unwrap_or(64.0) as f32;
    let width = args["width"].as_f64().unwrap_or(180.0).max(4.0) as f32;
    let height = args["height"].as_f64().unwrap_or(110.0).max(4.0) as f32;
    let fill = parse_paint_from_args(args)?.unwrap_or_else(|| Paint::solid(Rgba8::rgb(29, 158, 117)));
    let stroke = parse_stroke_from_args(args, None)?.unwrap_or(None);

    let (default_name, kind) = match kind_str {
        "rect" => (
            "矩形图层",
            NodeKind::Rect {
                x,
                y,
                width,
                height,
                radius: args["radius"].as_f64().unwrap_or(12.0).max(0.0) as f32,
                fill,
                stroke,
            },
        ),
        "ellipse" => (
            "椭圆图层",
            NodeKind::Ellipse {
                x,
                y,
                width,
                height,
                fill,
                stroke,
            },
        ),
        "line" => {
            let x1 = args["x1"].as_f64().unwrap_or(x as f64) as f32;
            let y1 = args["y1"].as_f64().unwrap_or(y as f64) as f32;
            let x2 = args["x2"].as_f64().unwrap_or((x + width) as f64) as f32;
            let y2 = args["y2"].as_f64().unwrap_or((y + height) as f64) as f32;
            (
                "直线图层",
                NodeKind::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    stroke: stroke.unwrap_or_else(|| StrokeStyle::new(Rgba8::rgb(15, 118, 110), 3.0)),
                },
            )
        }
        "path" => {
            let d = args["d"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| anyhow!("path layer requires SVG `d` string"))?;
            let (points, parsed_closed) = parse_svg_path_d(d);
            ensure!(!points.is_empty(), "SVG path `d` produced zero anchor points");
            let closed = args["closed"].as_bool().unwrap_or(parsed_closed);
            (
                "贝塞尔路径",
                NodeKind::Path {
                    points,
                    closed,
                    fill: if closed { fill } else { parse_paint_from_args(args)?.unwrap_or(Paint::None) },
                    stroke: stroke.or_else(|| {
                        (!closed).then(|| StrokeStyle::new(Rgba8::rgb(15, 118, 110), 3.0))
                    }),
                },
            )
        }
        "text" => {
            let content = args["content"].as_str().unwrap_or("新建文本").to_owned();
            let font_size = args["font_size"].as_f64().unwrap_or(22.0).clamp(6.0, 240.0) as f32;
            let bold = args["bold"].as_bool().unwrap_or(false);
            let align = args["align"]
                .as_str()
                .map(parse_text_align)
                .transpose()?
                .unwrap_or(TextAlign::Left);
            let color = fill.solid_color().unwrap_or(Rgba8::BLACK);
            (
                "文本图层",
                NodeKind::Text {
                    x,
                    y,
                    width,
                    height: args["height"].as_f64().map(|v| v as f32).unwrap_or(font_size * 1.5),
                    content,
                    font_size,
                    bold,
                    color,
                    align,
                },
            )
        }
        "raster" => ("手绘位图层", NodeKind::Raster { bitmap: TiledBitmap::new() }),
        other => bail!("unsupported layer kind `{other}`"),
    };

    let name = args["name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(default_name);
    let mut node = DesignNode::new(name, kind);
    if let Some(op) = args["opacity"].as_f64() {
        node.opacity = (op as f32).clamp(0.0, 1.0);
    }
    if let Some(bm) = args["blend_mode"].as_str() {
        node.blend_mode = parse_blend_mode(bm)?;
    }
    if let Some(clip) = args["clip_to_below"].as_bool() {
        node.clip_to_below = clip;
    }
    apply_layer_filters_from_args(&mut node.filters, args);
    apply_poster_text_style_from_args(&mut node.text_style, args);
    apply_layer_mask_action(&mut node, args);
    let layer_id = node.id.clone();
    let idx = if let Some(ins) = args["insert_index"].as_u64() {
        let pos = (ins as usize).min(doc.layers.len());
        doc.layers.insert(pos, node);
        pos
    } else {
        doc.layers.push(node);
        doc.layers.len() - 1
    };
    write_doc(&path, &doc)?;
    Ok(json!({
        "created": !existed,
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "layer_id": layer_id,
        "layer": node_summary(idx, &doc.layers[idx]),
        "layer_count": doc.layers.len(),
    }))
}

fn handle_update_layer(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let mut doc = read_doc(&path)?;
    let idx = find_layer_index(&doc, args)?;
    let new_paint = parse_paint_from_args(args)?;

    let node = &mut doc.layers[idx];
    if let Some(name) = args["name"].as_str().filter(|s| !s.trim().is_empty()) {
        node.name = name.trim().to_owned();
    }
    if let Some(v) = args["visible"].as_bool() {
        node.visible = v;
    }
    if let Some(l) = args["locked"].as_bool() {
        node.locked = l;
    }
    if let Some(op) = args["opacity"].as_f64() {
        node.opacity = (op as f32).clamp(0.0, 1.0);
    }
    if let Some(bm) = args["blend_mode"].as_str() {
        node.blend_mode = parse_blend_mode(bm)?;
    }
    if let Some(clip) = args["clip_to_below"].as_bool() {
        node.clip_to_below = clip;
    }
    apply_layer_filters_from_args(&mut node.filters, args);
    apply_poster_text_style_from_args(&mut node.text_style, args);
    apply_layer_mask_action(node, args);

    let dx = args["dx"].as_f64().unwrap_or(0.0) as f32;
    let dy = args["dy"].as_f64().unwrap_or(0.0) as f32;
    if dx.abs() > 1e-4 || dy.abs() > 1e-4 {
        node.translate(dx, dy);
    }
    if args.get("x").is_some()
        || args.get("y").is_some()
        || args.get("width").is_some()
        || args.get("height").is_some()
    {
        let [bx, by, bw, bh] = node.bounds();
        let nx = args["x"].as_f64().map(|v| v as f32).unwrap_or(bx);
        let ny = args["y"].as_f64().map(|v| v as f32).unwrap_or(by);
        let nw = args["width"].as_f64().map(|v| v as f32).unwrap_or(bw);
        let nh = args["height"].as_f64().map(|v| v as f32).unwrap_or(bh);
        node.set_bounds(nx, ny, nw, nh);
    }

    match &mut node.kind {
        NodeKind::Rect { radius, fill, stroke, .. } => {
            if let Some(r) = args["radius"].as_f64() {
                *radius = (r as f32).max(0.0);
            }
            if let Some(p) = new_paint {
                *fill = p;
            }
            if let Some(st) = parse_stroke_from_args(args, stroke.as_ref())? {
                *stroke = st;
            }
        }
        NodeKind::Ellipse { fill, stroke, .. } => {
            if let Some(p) = new_paint {
                *fill = p;
            }
            if let Some(st) = parse_stroke_from_args(args, stroke.as_ref())? {
                *stroke = st;
            }
        }
        NodeKind::Path { points, closed, fill, stroke } => {
            if let Some(d) = args["d"].as_str().filter(|s| !s.trim().is_empty()) {
                let (pts, cl) = parse_svg_path_d(d);
                ensure!(!pts.is_empty(), "SVG path `d` produced zero anchor points");
                *points = pts;
                *closed = args["closed"].as_bool().unwrap_or(cl);
            } else if let Some(cl) = args["closed"].as_bool() {
                *closed = cl;
            }
            if let Some(p) = new_paint {
                *fill = p;
            }
            if let Some(st) = parse_stroke_from_args(args, stroke.as_ref())? {
                *stroke = st;
            }
        }
        NodeKind::Line { stroke, .. } => {
            if let Some(Some(st)) = parse_stroke_from_args(args, Some(stroke))? {
                *stroke = st;
            }
        }
        NodeKind::Text { content, font_size, bold, color, align, .. } => {
            if let Some(c) = args["content"].as_str() {
                *content = c.to_owned();
            }
            if let Some(fsz) = args["font_size"].as_f64() {
                *font_size = (fsz as f32).clamp(6.0, 240.0);
            }
            if let Some(b) = args["bold"].as_bool() {
                *bold = b;
            }
            if let Some(al) = args["align"].as_str() {
                *align = parse_text_align(al)?;
            }
            if let Some(Paint::Solid { color: c }) = new_paint {
                *color = c;
            }
        }
        NodeKind::Raster { .. } | NodeKind::Image { .. } => {}
    }

    let layer_id = doc.layers[idx].id.clone();
    write_doc(&path, &doc)?;
    Ok(json!({
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "layer_id": layer_id,
        "layer": node_summary(idx, &doc.layers[idx]),
    }))
}

fn handle_delete_layer(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let mut doc = read_doc(&path)?;
    let mut removed = Vec::new();
    if let Some(ids) = args["layer_ids"].as_array() {
        let targets: Vec<&str> = ids.iter().filter_map(Value::as_str).collect();
        doc.layers.retain(|n| {
            if targets.contains(&n.id.as_str()) {
                removed.push(n.id.clone());
                false
            } else {
                true
            }
        });
    } else {
        let idx = find_layer_index(&doc, args)?;
        removed.push(doc.layers.remove(idx).id);
    }
    ensure!(!removed.is_empty(), "no matching layers deleted");
    write_doc(&path, &doc)?;
    Ok(json!({
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "deleted_ids": removed,
        "layer_count": doc.layers.len(),
    }))
}

fn handle_reorder_layer(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let mut doc = read_doc(&path)?;
    let idx = find_layer_index(&doc, args)?;
    let last = doc.layers.len().saturating_sub(1);
    let target_idx = if let Some(explicit) = args["index"].as_u64() {
        (explicit as usize).min(last)
    } else {
        match args["position"].as_str().unwrap_or("top") {
            "top" => last,
            "bottom" => 0,
            "up" => (idx + 1).min(last),
            "down" => idx.saturating_sub(1),
            other => bail!("unsupported position `{other}` (expected top|bottom|up|down)"),
        }
    };
    let node = doc.layers.remove(idx);
    let layer_id = node.id.clone();
    doc.layers.insert(target_idx, node);
    write_doc(&path, &doc)?;
    Ok(json!({
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "layer_id": layer_id,
        "new_index": target_idx,
    }))
}

fn handle_align_layers(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let mut doc = read_doc(&path)?;
    let align = args["align"]
        .as_str()
        .ok_or_else(|| anyhow!("align is required"))?;
    let indices: Vec<usize> = if let Some(ids) = args["layer_ids"].as_array() {
        ids.iter()
            .filter_map(Value::as_str)
            .filter_map(|id| doc.layers.iter().position(|n| n.id == id))
            .collect()
    } else if !doc.layers.is_empty() {
        vec![doc.layers.len() - 1]
    } else {
        Vec::new()
    };
    ensure!(!indices.is_empty(), "no matching layers to align");

    let aw = doc.artboard.width;
    let ah = doc.artboard.height;
    match align {
        "distribute_h" | "distribute_v" if indices.len() >= 3 => {
            let horiz = align == "distribute_h";
            let mut sorted: Vec<(usize, [f32; 4])> =
                indices.iter().map(|&i| (i, doc.layers[i].bounds())).collect();
            sorted.sort_by(|a, b| {
                let ka = if horiz { a.1[0] } else { a.1[1] };
                let kb = if horiz { b.1[0] } else { b.1[1] };
                ka.total_cmp(&kb)
            });
            let first = sorted.first().unwrap().1;
            let last = sorted.last().unwrap().1;
            let total_span = if horiz {
                (last[0] + last[2]) - first[0]
            } else {
                (last[1] + last[3]) - first[1]
            };
            let occupied: f32 = sorted
                .iter()
                .map(|(_, b)| if horiz { b[2] } else { b[3] })
                .sum();
            let gap = (total_span - occupied) / (sorted.len() - 1) as f32;
            let mut cursor = if horiz { first[0] } else { first[1] };
            for (idx, b) in sorted {
                if horiz {
                    doc.layers[idx].translate(cursor - b[0], 0.0);
                    cursor += b[2] + gap;
                } else {
                    doc.layers[idx].translate(0.0, cursor - b[1]);
                    cursor += b[3] + gap;
                }
            }
        }
        _ => {
            for &idx in &indices {
                let [x, y, w, h] = doc.layers[idx].bounds();
                let (dx, dy) = match align {
                    "left" => (-x, 0.0),
                    "center_h" => ((aw - w) * 0.5 - x, 0.0),
                    "right" => (aw - w - x, 0.0),
                    "top" => (0.0, -y),
                    "center_v" => (0.0, (ah - h) * 0.5 - y),
                    "bottom" => (0.0, ah - h - y),
                    "center" => ((aw - w) * 0.5 - x, (ah - h) * 0.5 - y),
                    other => bail!("unsupported align `{other}`"),
                };
                doc.layers[idx].translate(dx, dy);
            }
        }
    }

    let first_id = doc.layers[indices[0]].id.clone();
    write_doc(&path, &doc)?;
    Ok(json!({
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "aligned_count": indices.len(),
        "layer_id": first_id,
    }))
}

/// Apply the recipe before any individual stroke overrides, including grain and water.
fn parse_watercolor(stroke: &Value, brush: &mut rust_design::BrushSettings) -> Result<()> {
    if let Some(raw) = stroke.get("watercolor_style") {
        ensure!(brush.preset == BrushPresetId::Watercolor, "watercolor_style requires preset watercolor");
        let style: rust_design::WatercolorStyle = serde_json::from_value(raw.clone())
            .context("invalid watercolor_style")?;
        style.apply(brush);
    }
    let t = &mut brush.watercolor;
    for (name, slot) in [
        ("backrun_strength", &mut t.backrun_strength),
        ("backrun_scale", &mut t.backrun_scale),
        ("sediment", &mut t.sediment),
        ("wet_edge", &mut t.wet_edge),
        ("capillary", &mut t.capillary),
        ("paper_roughness", &mut t.paper_roughness),
    ] {
        if let Some(raw) = stroke.get(name) {
            ensure!(brush.preset == BrushPresetId::Watercolor, "{name} requires preset watercolor");
            let value = raw.as_f64().with_context(|| format!("{name} must be a number"))?;
            ensure!((0.0..=1.0).contains(&value), "{name} must be in 0..=1");
            *slot = value as f32;
        }
    }
    Ok(())
}

fn parse_flow(stroke: &Value, settings: &mut rust_design::BrushSettings) -> Result<()> {
    let Some(raw) = stroke.get("flow") else { return Ok(()) };
    ensure!(settings.preset == BrushPresetId::FlowLine, "flow requires preset flow_line");
    let fields = raw.as_object().context("flow must be an object")?;
    let shape = match fields.get("shape") {
        Some(v) => serde_json::from_value::<rust_design::FlowShape>(v.clone()).context("invalid flow.shape")?,
        None => rust_design::FlowShape::Leaf,
    };
    let mut profile = shape.profile();
    for (key, value) in fields {
        if key == "shape" { continue; }
        let v = value.as_f64().with_context(|| format!("flow.{key} must be a number"))?;
        match key.as_str() {
            "peak" if (0.0..=1.0).contains(&v) => profile.peak = v as f32,
            "plateau" if (0.0..=1.0).contains(&v) => profile.plateau = v as f32,
            "curve" if (0.5..=3.0).contains(&v) => profile.curve = v as f32,
            "ink" if (-1.0..=1.0).contains(&v) => profile.ink = v as f32,
            _ => bail!("unknown or out-of-range flow.{key}"),
        }
    }
    let half = profile.plateau * 0.5;
    ensure!((half..=1.0 - half).contains(&profile.peak), "flow plateau extends past stroke ends");
    settings.flow = profile;
    Ok(())
}

fn parse_nib_turn(stroke: &Value, brush: &mut rust_design::BrushSettings, imported: bool) -> Result<Option<AngleProfile>> {
    let turn = stroke.get("turn_deg");
    let profile = stroke.get("angle_profile");
    if turn.is_none() && profile.is_none() {
        return Ok(None);
    }
    ensure!(!imported && brush.preset.supports_nib_turn(), "this brush does not support nib rotation");
    ensure!(turn.is_none() || profile.is_none(), "use turn_deg or angle_profile, not both");
    if let Some(value) = turn {
        let deg = value.as_f64().context("turn_deg must be a number")?;
        ensure!((-180.0..=180.0).contains(&deg), "turn_deg must be in -180..=180");
        brush.turn_deg = deg as f32;
    }
    profile.map(|value| {
        let keys = serde_json::from_value::<Vec<[f64; 2]>>(value.clone())
            .context("angle_profile must contain [position, degrees] pairs")?;
        AngleProfile::new(keys)
    }).transpose()
}

fn parse_stroke_path(stroke: &Value) -> Result<(Vec<[f32; 2]>, Option<PressureProfile>)> {
    let raw = stroke["points"]
        .as_array()
        .filter(|p| !p.is_empty())
        .ok_or_else(|| anyhow!("points must be a non-empty array"))?;
    let mut points = Vec::with_capacity(raw.len());
    let mut pressures = Vec::new();
    for (i, value) in raw.iter().enumerate() {
        let point = parse_vec2(Some(value))
            .filter(|p| p.iter().all(|v| v.is_finite()))
            .ok_or_else(|| anyhow!("points[{i}] must contain finite x and y"))?;
        let fields = value.as_array().unwrap(); // parse_vec2 verified the array and both coordinates
        ensure!(fields.len() <= 3, "points[{i}] must be [x,y] or [x,y,pressure]");
        if let Some(p) = fields.get(2) {
            pressures.push(p.as_f64().ok_or_else(|| anyhow!("points[{i}] pressure must be numeric"))?);
        }
        points.push(point);
    }
    let profile = if let Some(raw_profile) = stroke.get("pressure_profile") {
        ensure!(pressures.is_empty(), "use either per-point pressure or pressure_profile, not both");
        let keys: Vec<[f64; 2]> = serde_json::from_value(raw_profile.clone())
            .context("pressure_profile must contain [position, pressure] pairs")?;
        Some(PressureProfile::new(keys)?)
    } else if !pressures.is_empty() {
        Some(PressureProfile::from_points(&points, &pressures)?)
    } else {
        None
    };
    Ok((points, profile))
}

fn handle_paint_stroke(
    workspace: &Workspace,
    args: &Value,
    visual_scope: Option<&DesignVisualScope>,
) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let existed = path.is_file();
    let mut doc = if existed {
        read_doc(&path)?
    } else {
        DesignDocument::from_template(DesignTemplate::BlankSvg512)
    };
    let strokes = args["strokes"]
        .as_array()
        .filter(|arr| !arr.is_empty())
        .ok_or_else(|| anyhow!("strokes must be a non-empty array"))?;
    let prepared_preview = match preview::PreviewOptions::parse(args.get("preview"))? {
        Some(opts) => Some(preview::prepare_before(&doc, strokes, opts)?),
        None => None,
    };

    // Find target raster layer or create a fresh one on top
    let raster_idx = if let Some(id) = args["layer_id"].as_str().filter(|s| !s.trim().is_empty()) {
        doc.layers
            .iter()
            .position(|n| n.id == id && n.is_raster())
            .ok_or_else(|| anyhow!("raster layer `{id}` not found"))?
    } else if let Some(name) = args["layer_name"].as_str().filter(|s| !s.trim().is_empty()) {
        if let Some(idx) = doc.layers.iter().rposition(|n| n.name == name && n.is_raster()) {
            idx
        } else {
            doc.layers
                .push(DesignNode::new(name, NodeKind::Raster { bitmap: TiledBitmap::new() }));
            doc.layers.len() - 1
        }
    } else if let Some(idx) = doc.layers.iter().rposition(|n| n.is_raster()) {
        idx
    } else {
        doc.layers.push(DesignNode::new(
            "AI 手绘位图层",
            NodeKind::Raster { bitmap: TiledBitmap::new() },
        ));
        doc.layers.len() - 1
    };

    let layer_id = doc.layers[raster_idx].id.clone();
    let call_alpha_lock = args["alpha_lock"].as_bool().unwrap_or(false);
    let mut total_segments = 0usize;
    let mut raw_animated_strokes: Vec<Value> = Vec::new();
    let installed_brushes = load_installed_brushes();
    if let NodeKind::Raster { bitmap } = &mut doc.layers[raster_idx].kind {
        for (stroke_index, stroke) in strokes.iter().enumerate() {
            let color = stroke["color"]
                .as_str()
                .and_then(Rgba8::from_hex)
                .unwrap_or_else(|| Rgba8::rgb(29, 158, 117));
            let preset_raw = stroke["preset"].as_str().unwrap_or("");
            let matched_imported = if !preset_raw.is_empty() && BrushPresetId::from_name(preset_raw).is_none() {
                find_installed_brush(&installed_brushes, preset_raw)
            } else {
                None
            };
            let preset = BrushPresetId::from_name(preset_raw).unwrap_or(BrushPresetId::InkPen);
            let mut settings = matched_imported
                .map(|b| b.settings)
                .unwrap_or_else(|| preset.default_settings());
            if matched_imported.is_none() {
                parse_watercolor(stroke, &mut settings)
                    .with_context(|| format!("invalid strokes[{stroke_index}]"))?;
            }
            if let Some(r) = stroke["radius"].as_f64() {
                settings.radius = (r as f32).clamp(1.0, 128.0);
            }
            if let Some(h) = stroke["hardness"].as_f64() {
                settings.hardness = (h as f32).clamp(0.0, 1.0);
            }
            if let Some(o) = stroke["opacity"].as_f64() {
                settings.opacity = (o as f32).clamp(0.05, 1.0);
            }
            if let Some(ang) = stroke["angle_deg"].as_f64() {
                settings.angle_deg = (ang as f32).clamp(-90.0, 90.0);
            }
            if let Some(sp) = stroke["spacing"].as_f64() {
                settings.spacing = (sp as f32).clamp(0.08, 2.0);
            }
            if let Some(t) = stroke["taper"].as_bool() {
                settings.taper = t;
            }
            if let Some(rn) = stroke["roundness"].as_f64() {
                settings.roundness = (rn as f32).clamp(0.15, 1.0);
            }
            if let Some(g) = stroke["grain"].as_f64() {
                settings.grain = (g as f32).clamp(0.0, 1.0);
            }
            if let Some(sc) = stroke["scatter"].as_f64() {
                settings.scatter = (sc as f32).clamp(0.0, 2.5);
            }
            if let Some(wm) = stroke["wet_mix"].as_f64() {
                settings.wet_mix = (wm as f32).clamp(0.0, 1.0);
            }
            if let Some(hj) = stroke["hue_jitter"].as_f64() {
                settings.hue_jitter = (hj as f32).clamp(0.0, 30.0);
            }
            if let Some(vj) = stroke["value_jitter"].as_f64() {
                settings.value_jitter = (vj as f32).clamp(0.0, 0.35);
            }
            if let Some(de) = stroke["dry_edge"].as_f64() {
                settings.dry_edge = (de as f32).clamp(0.0, 1.0);
            }
            if let Some(wl) = stroke["water_load"].as_f64() {
                settings.water_load = (wl as f32).clamp(0.0, 1.0);
            }
            if let Some(pd) = stroke["pigment_depletion"].as_f64() {
                settings.pigment_depletion = (pd as f32).clamp(0.0, 1.0);
            }
            let alpha_lock = stroke["alpha_lock"].as_bool().unwrap_or(call_alpha_lock);
            let erase = stroke["erase"].as_bool().unwrap_or(
                matched_imported
                    .map(|b| b.is_eraser)
                    .unwrap_or(preset == BrushPresetId::SoftEraser),
            );
            let (pts, pressure) = parse_stroke_path(stroke)
                .with_context(|| format!("invalid strokes[{stroke_index}]"))?;
            // Explicit pressure replaces a preset's automatic taper, unless requested together.
            if pressure.is_some() && stroke.get("taper").is_none() {
                settings.taper = false;
            }
            parse_flow(stroke, &mut settings)
                .with_context(|| format!("invalid strokes[{stroke_index}]"))?;
            let angles = parse_nib_turn(stroke, &mut settings, matched_imported.is_some())
                .with_context(|| format!("invalid strokes[{stroke_index}]"))?;
            bitmap.stroke_path_with_profiles(
                &pts, &settings, matched_imported, color, erase, alpha_lock, pressure.as_ref(), angles.as_ref(),
            );
            total_segments += pts.len().saturating_sub(1).max(1);
            let is_smudge = matched_imported
                .map(|b| b.is_smudge)
                .unwrap_or(matches!(
                    preset,
                    BrushPresetId::SmudgeBlender | BrushPresetId::CleanWater
                ));
            let compact_pts = compact_anim_points(&pts, 16);
            raw_animated_strokes.push(json!({
                "layer_id": layer_id,
                "points": compact_pts,
                "color": color.to_hex(),
                "radius": settings.radius,
                "opacity": settings.opacity,
                "smudge": is_smudge,
                "erase": erase,
            }));
        }
        bitmap.prune_empty_tiles();
    }

    let animated_strokes = sample_animated_strokes(raw_animated_strokes, 256);
    let tiles_count = match &doc.layers[raster_idx].kind {
        NodeKind::Raster { bitmap } => bitmap.tiles.len(),
        _ => 0,
    };
    let layer_name = doc.layers[raster_idx].name.clone();
    write_doc(&path, &doc)?;
    let mut out = json!({
        "created": !existed,
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "layer_id": layer_id,
        "layer_name": layer_name,
        "segments_painted": total_segments,
        "tiles_allocated": tiles_count,
        "animated_strokes": animated_strokes,
    });
    if let Some(note) = args["note"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        out["note"] = json!(note);
    }
    if let Some(prepared) = prepared_preview {
        let preview_meta = preview::finalize_preview(workspace, &path, &doc, prepared, visual_scope)?;
        out["preview"] = preview_meta;
    }
    Ok(out)
}

fn compact_anim_points(pts: &[[f32; 2]], max_pts: usize) -> Vec<[f32; 2]> {
    if pts.len() <= max_pts || max_pts < 2 {
        return pts.to_vec();
    }
    let last = pts.len() - 1;
    (0..max_pts)
        .map(|i| {
            let idx = (i * last + (max_pts - 1) / 2) / (max_pts - 1);
            pts[idx.min(last)]
        })
        .collect()
}

fn sample_animated_strokes(strokes: Vec<Value>, max_strokes: usize) -> Vec<Value> {
    let n = strokes.len();
    if n <= max_strokes || max_strokes < 2 {
        return strokes;
    }
    let last = n - 1;
    let mut keep = vec![false; n];
    for i in 0..max_strokes {
        let idx = (i * last + (max_strokes - 1) / 2) / (max_strokes - 1);
        keep[idx.min(last)] = true;
    }
    strokes
        .into_iter()
        .enumerate()
        .filter_map(|(i, v)| keep[i].then_some(v))
        .collect()
}

fn handle_export_png(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let src = resolve_design_path(workspace, raw_path, true)?;
    let doc = read_doc(&src)?;
    let scale = args["scale"].as_f64().unwrap_or(2.0).clamp(0.5, 4.0) as f32;
    let out_path = if let Some(out_raw) = args["output_path"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
    {
        resolve_design_path(workspace, out_raw, false)?
    } else {
        src.with_extension("png")
    };
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = export_png(&doc, scale)?;
    fs::write(&out_path, &bytes)
        .with_context(|| format!("failed to write PNG {}", display_path(&out_path)))?;
    Ok(json!({
        "source_path": relative_or_display(workspace, &src),
        "output_path": relative_or_display(workspace, &out_path),
        "abs_output_path": display_path(&out_path).replace('\\', "/"),
        "scale": scale,
        "pixel_width": (doc.artboard.width * scale).round() as u32,
        "pixel_height": (doc.artboard.height * scale).round() as u32,
        "bytes": bytes.len(),
    }))
}

fn handle_focus_view(workspace: &Workspace, args: &Value) -> Result<Value> {
    let mut resolved_path = None;
    let mut resolved_layer_id = args["layer_id"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned);
    if let Some(raw_path) = args["path"].as_str().filter(|s| !s.trim().is_empty()) {
        let p = resolve_design_path(workspace, raw_path, true)?;
        if resolved_layer_id.is_none()
            && let Some(lname) = args["layer_name"].as_str().filter(|s| !s.trim().is_empty())
            && let Ok(doc) = read_doc(&p)
        {
            resolved_layer_id = doc
                .layers
                .iter()
                .rposition(|n| n.name == lname)
                .map(|i| doc.layers[i].id.clone());
        }
        resolved_path = Some(display_path(&p).replace('\\', "/"));
    }
    let center = parse_vec2(args.get("center")).map(|[x, y]| json!([x, y]));
    let focus_rect = args
        .get("focus_rect")
        .and_then(Value::as_array)
        .filter(|a| a.len() == 4)
        .and_then(|a| {
            let x = a[0].as_f64()?;
            let y = a[1].as_f64()?;
            let w = a[2].as_f64()?;
            let h = a[3].as_f64()?;
            (w > 0.0 && h > 0.0).then(|| json!([x, y, w, h]))
        });
    Ok(json!({
        "focused": true,
        "path": resolved_path,
        "layer_id": resolved_layer_id,
        "tool": args["tool"],
        "zoom": args["zoom"],
        "center": center,
        "focus_rect": focus_rect,
        "inspector_tab": args["inspector_tab"],
        "show_left_panel": args["show_left_panel"],
        "show_inspector": args["show_inspector"],
        "message": args["message"],
    }))
}

fn ensure_named_raster_layer(doc: &mut DesignDocument, name: &str) -> usize {
    if let Some(idx) = doc.layers.iter().rposition(|n| n.name == name) {
        idx
    } else {
        doc.layers.push(DesignNode::new(
            name,
            NodeKind::Raster {
                bitmap: TiledBitmap::new(),
            },
        ));
        doc.layers.len() - 1
    }
}

fn handle_coach_step(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let action = args["action"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("action is required"))?;
    ensure!(
        matches!(
            action,
            "start_lesson" | "show_demo" | "practice" | "critique" | "next_step"
        ),
        "unsupported coach action `{action}`"
    );

    let mut doc = if path.is_file() {
        read_doc(&path)?
    } else {
        let mut d = DesignDocument::from_template(DesignTemplate::BlankSvg512);
        d.artboard.width = 640.0;
        d.artboard.height = 640.0;
        d.artboard.background = Rgba8::rgb(248, 247, 243);
        d.artboard.name = "绘画私教画板".into();
        d
    };

    let demo_name = args["demo_layer_name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("AI 示范层");
    let practice_name = args["practice_layer_name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("学员练习层");
    let critique_name = args["critique_layer_name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("AI 红笔批注层");

    let demo_idx = ensure_named_raster_layer(&mut doc, demo_name);
    let practice_idx = ensure_named_raster_layer(&mut doc, practice_name);
    let critique_idx = ensure_named_raster_layer(&mut doc, critique_name);

    let demo_opacity = args["demo_opacity"]
        .as_f64()
        .map(|v| (v as f32).clamp(0.0, 1.0))
        .unwrap_or(match action {
            "start_lesson" | "show_demo" => 1.0,
            _ => 0.0,
        });

    match action {
        "start_lesson" | "show_demo" => {
            doc.layers[demo_idx].visible = true;
            doc.layers[demo_idx].opacity = demo_opacity.max(0.05);
            doc.layers[demo_idx].locked = true;
            doc.layers[practice_idx].visible = true;
            doc.layers[practice_idx].locked = false;
            doc.layers[critique_idx].visible = false;
        }
        "practice" => {
            doc.layers[demo_idx].visible = demo_opacity > 0.01;
            doc.layers[demo_idx].opacity = if demo_opacity > 0.01 { demo_opacity } else { 1.0 };
            doc.layers[demo_idx].locked = true;
            doc.layers[practice_idx].visible = true;
            doc.layers[practice_idx].locked = false;
            doc.layers[critique_idx].visible = false;
        }
        "critique" => {
            doc.layers[demo_idx].visible = demo_opacity > 0.01;
            if demo_opacity > 0.01 {
                doc.layers[demo_idx].opacity = demo_opacity;
            }
            doc.layers[practice_idx].visible = true;
            doc.layers[critique_idx].visible = true;
            doc.layers[critique_idx].opacity = 1.0;
        }
        "next_step" => {
            doc.layers[critique_idx].visible = false;
            doc.layers[practice_idx].visible = true;
            doc.layers[practice_idx].locked = false;
        }
        _ => {}
    }

    let demo_layer_id = doc.layers[demo_idx].id.clone();
    let practice_layer_id = doc.layers[practice_idx].id.clone();
    let critique_layer_id = doc.layers[critique_idx].id.clone();
    write_doc(&path, &doc)?;

    Ok(json!({
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "action": action,
        "step_title": args["step_title"].as_str().unwrap_or("绘画私教练习"),
        "instruction": args["instruction"].as_str().unwrap_or(""),
        "demo_layer_id": demo_layer_id,
        "practice_layer_id": practice_layer_id,
        "critique_layer_id": critique_layer_id,
        "demo_layer_name": demo_name,
        "practice_layer_name": practice_name,
        "critique_layer_name": critique_name,
        "demo_opacity": demo_opacity,
        "recommended_tool": args["recommended_tool"],
        "recommended_preset": args["recommended_preset"],
        "recommended_color": args["recommended_color"],
        "recommended_radius": args["recommended_radius"],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn flow_line_dispatch_and_validation() {
        let dir = tempdir().unwrap();
        let ws = Workspace::new(dir.path().to_path_buf()).unwrap();
        let args = json!({"path":"flow.qdesign", "strokes":[{
            "points":[[20,40],[420,40]], "preset":"flow_line", "radius":16,
            "flow":{"shape":"drop", "peak":0.75, "plateau":0.08, "ink":-0.5},
            "angle_profile":[[0,0],[1,90]], "pressure_profile":[[0,1],[1,1]]
        }]});
        let schema = schema::tool_definitions().into_iter().find(|v| v["name"] == "design__paint_stroke").unwrap();
        assert!(jsonschema::validator_for(&schema["inputSchema"]).unwrap().is_valid(&args));
        let out = dispatch(&ws, "design__paint_stroke", &args).unwrap();
        let doc = read_doc(&dir.path().join("flow.qdesign")).unwrap();
        let layer = doc.find_node(out["layer_id"].as_str().unwrap()).unwrap();
        let NodeKind::Raster { bitmap } = &layer.kind else { panic!("expected raster") };
        assert_eq!(bitmap.alpha_at(120., 50.), 0);
        assert!(bitmap.alpha_at(320., 50.) > 0);
        assert!(bitmap.alpha_at(320., 40.) < bitmap.alpha_at(120., 40.));
        let mut brush = BrushPresetId::FlowLine.default_settings();
        for bad in [json!({"shape":"x"}), json!({"plateau":0.8,"peak":0.1}),
                    json!({"ink":1.01}), json!({"curve":0}), json!({"typo":0})] {
            assert!(parse_flow(&json!({"flow":bad}), &mut brush).is_err());
        }
        assert!(parse_flow(&json!({"flow":{}}), &mut Default::default()).is_err());
    }

    #[test]
    fn nib_turn_dispatch_and_validation() {
        let dir = tempdir().unwrap();
        let ws = Workspace::new(dir.path().to_path_buf()).unwrap();
        let path = "turn.qdesign";
        let args = json!({"path":path,"strokes":[{
            "points":[[20,40],[220,40]], "radius":14, "roundness":0.2,
            "taper":false, "angle_profile":[[0,0],[0.5,90],[1,0]]
        }]});
        let schema = schema::tool_definitions().into_iter().find(|v| v["name"] == "design__paint_stroke").unwrap();
        assert!(jsonschema::validator_for(&schema["inputSchema"]).unwrap().is_valid(&args));
        let out = dispatch(&ws, "design__paint_stroke", &args).unwrap();
        let doc = read_doc(&dir.path().join(path)).unwrap();
        let layer = doc.layers.iter().find(|l| l.id == out["layer_id"].as_str().unwrap()).unwrap();
        let NodeKind::Raster { bitmap } = &layer.kind else { panic!("expected raster") };
        assert!(bitmap.alpha_at(120., 49.) > 0);
        assert_eq!(bitmap.alpha_at(30., 49.), 0);
        let mut settings = BrushPresetId::CharcoalPencil.default_settings();
        for bad in [json!({"turn_deg":181}), json!({"angle_profile":[]}),
                    json!({"turn_deg":45,"angle_profile":[[0,0]]})] {
            assert!(parse_nib_turn(&bad, &mut settings, false).is_err());
        }
        parse_nib_turn(&json!({"turn_deg":-90}), &mut settings, false).unwrap();
        assert_eq!(settings.turn_deg, -90.0);
    }

    #[test]
    fn pressure_strokes_survive_dispatch_batch_and_reload() {
        let dir = tempdir().unwrap();
        let ws = Workspace::new(dir.path().to_path_buf()).unwrap();
        let path = "pressure.qdesign";
        let args = json!({"path":path,"strokes":[{
            "points":[[20,40,0],[70,40,1],[220,40,0]], "radius":12
        }]});
        let schema = schema::tool_definitions().into_iter().find(|v| v["name"] == "design__paint_stroke").unwrap();
        assert!(jsonschema::validator_for(&schema["inputSchema"]).unwrap().is_valid(&args));
        let out = dispatch(&ws, "design__paint_stroke", &args).unwrap();
        let direct = read_doc(&dir.path().join(path)).unwrap();
        let layer = |doc: &DesignDocument| {
            doc.layers.iter().find(|l| l.id == out["layer_id"].as_str().unwrap()).unwrap().kind.clone()
        };
        let NodeKind::Raster { bitmap } = layer(&direct) else { panic!("expected raster") };
        assert!(bitmap.alpha_at(70., 48.) > 150);
        assert_eq!(bitmap.alpha_at(210., 48.), 0);
        let batch = json!({"path":path, "auto_focus":false, "ops":[{
            "tool":"paint_stroke", "layer_id":out["layer_id"], "strokes":[{
                "points":[[20,80],[220,80]], "radius":12, "pressure_profile":[[0,0],[0.25,1],[1,0]]
            }]
        }]});
        dispatch(&ws, "design__exec_batch", &batch).unwrap();
        let saved = read_doc(&dir.path().join(path)).unwrap();
        let NodeKind::Raster { bitmap } = layer(&saved) else { panic!("expected raster") };
        for x in 0..240 {
            assert_eq!(bitmap.alpha_at(x as f32, 48.), bitmap.alpha_at(x as f32, 88.));
        }
        assert!(bitmap.alpha_at(70., 88.) > 150);
    }

    #[test]
    fn pressure_rejects_ambiguous_or_invalid_input() {
        for stroke in [
            json!({"points":[[0,0],[2,2,1]]}),
            json!({"points":[[0,0,1.1]]}),
            json!({"points":[[0,0,0.5]],"pressure_profile":[[0,1]]}),
            json!({"points":[[0,0]],"pressure_profile":[[0.7,1],[0.2,0]]}),
            json!({"points":[[0,0]],"pressure_profile":[]}),
        ] {
            assert!(parse_stroke_path(&stroke).is_err(), "{stroke}");
        }
        assert!(parse_stroke_path(&json!({"points":[[0,0],[1,1]]})).unwrap().1.is_none());
    }
    #[test]
    fn design_plugin_manifest_and_handlers_validate() {
        let pkg = package().expect("design builtin plugin must load cleanly");
        assert_eq!(pkg.manifest.id, "design");
        assert_eq!(pkg.manifest.library.as_deref(), Some("design"));
        assert!(pkg.manifest.tools.contains(&"design__compose_svg".to_owned()));
        assert!(pkg.manifest.tools.contains(&"design__paint_stroke".to_owned()));
        assert!(pkg.manifest.tools.contains(&"design__focus_view".to_owned()));
    }

    #[test]
    fn ai_can_compose_edit_align_paint_and_export_design_end_to_end() {
        let dir = tempdir().expect("temp workspace");
        let ws = Workspace::new(dir.path().to_path_buf()).expect("workspace");

        // 1. Compose full SVG artwork
        let composed = dispatch(
            &ws,
            "design__compose_svg",
            &json!({
                "path": "designs/ai-badge.qdesign",
                "mode": "create",
                "name": "AI 徽标原型",
                "svg": r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 300">
                    <rect x="20" y="20" width="360" height="260" rx="24" fill="#0F766E" data-qa-name="底卡"/>
                    <text x="48" y="96" font-size="28" font-weight="700" fill="#FFFFFF" data-qa-name="主标题">AI 驱动绘图</text>
                </svg>"##
            }),
        )
        .expect("compose_svg");
        assert_eq!(composed["layer_count"], 2);

        // 2. Add a Bezier curve layer + update its fill & align center
        let added = dispatch(
            &ws,
            "design__add_layer",
            &json!({
                "path": "designs/ai-badge.qdesign",
                "kind": "path",
                "name": "装饰波浪",
                "d": "M 40 200 C 120 140 280 260 360 190",
                "stroke": "#FDE68A",
                "stroke_width": 6.0
            }),
        )
        .expect("add_layer");
        let wave_id = added["layer_id"].as_str().unwrap().to_owned();

        let updated = dispatch(
            &ws,
            "design__update_layer",
            &json!({
                "path": "designs/ai-badge.qdesign",
                "layer_id": wave_id,
                "opacity": 0.9,
                "blend_mode": "screen"
            }),
        )
        .expect("update_layer");
        assert_eq!(updated["layer"]["blend_mode"], "screen");

        let aligned = dispatch(
            &ws,
            "design__align_layers",
            &json!({
                "path": "designs/ai-badge.qdesign",
                "layer_ids": [wave_id],
                "align": "center_h"
            }),
        )
        .expect("align_layers");
        assert_eq!(aligned["aligned_count"], 1);

        // 3. Paint Krita-style tiled raster highlight
        let painted = dispatch(
            &ws,
            "design__paint_stroke",
            &json!({
                "path": "designs/ai-badge.qdesign",
                "strokes": [{
                    "points": [[80.0, 120.0], [160.0, 150.0], [260.0, 130.0]],
                    "color": "#38BDF8",
                    "radius": 14.0,
                    "hardness": 0.5
                }]
            }),
        )
        .expect("paint_stroke");
        assert!(painted["tiles_allocated"].as_u64().unwrap() >= 1);

        // 4. Inspect & export @2x PNG
        let inspected = dispatch(
            &ws,
            "design__inspect",
            &json!({ "path": "designs/ai-badge.qdesign", "include_svg": true }),
        )
        .expect("inspect");
        assert_eq!(inspected["layer_count"], 4);
        assert!(inspected["svg"].as_str().unwrap().contains("<svg"));

        let png = dispatch(
            &ws,
            "design__export_png",
            &json!({ "path": "designs/ai-badge.qdesign", "scale": 2.0 }),
        )
        .expect("export_png");
        assert_eq!(png["pixel_width"], 800);
        assert_eq!(png["pixel_height"], 600);
        assert!(dir.path().join("designs/ai-badge.png").is_file());
    }

    #[tokio::test]
    async fn design_plugin_mounts_in_agent_library_and_pushes_live_studio_actions() {
        use codex_workspace_mcp::plugin_host::{
            PackagePlugin, PermissionMode, Plugin, PluginContext, PluginRuntime, ROOT, ToolCatalog,
            agent_libraries_catalog, poll_studio_actions,
        };
        struct Services(Arc<ToolCatalog>);
        impl Plugin for Services {
            fn id(&self) -> &str {
                "test-design-services"
            }
            fn start(&self, ctx: &PluginContext<'_>) -> anyhow::Result<()> {
                ctx.provide("tools", self.0.clone())?;
                ctx.provide("skill-packages", self.0.packages.clone())
            }
        }
        let runtime = PluginRuntime::new();
        let tools = Arc::new(ToolCatalog::default());
        let scope = runtime.mount(ROOT, Services(tools.clone())).unwrap();
        runtime
            .mount(scope, PackagePlugin(package().unwrap()))
            .unwrap();

        let defs = tools
            .packages
            .tools(&std::collections::BTreeSet::from(["design".to_owned()]));
        let libraries = agent_libraries_catalog(&defs, &tools.packages.catalog());
        assert_eq!(libraries["design"]["compose_svg"], "design__compose_svg");
        assert_eq!(libraries["design"]["paint_stroke"], "design__paint_stroke");
        assert_eq!(libraries["design"]["focus_view"], "design__focus_view");
        assert!(tools.packages.allows("design__inspect", PermissionMode::ReadOnly, false));
        assert!(!tools.packages.allows("design__compose_svg", PermissionMode::ReadOnly, false));
        assert!(tools.packages.allows(
            "design__compose_svg",
            PermissionMode::WorkspaceWrite,
            false
        ));

        let dir = tempdir().unwrap();
        let ws = Arc::new(Workspace::new(dir.path().to_path_buf()).unwrap());
        let (base_seq, _) = poll_studio_actions("design", 0);
        tools
            .execute(
                ws.clone(),
                "design__create_document",
                json!({ "path": "live/logo.svg", "template": "vector_leaf_icon" }),
            )
            .await
            .unwrap();
        tools
            .execute(
                ws.clone(),
                "design__focus_view",
                json!({ "path": "live/logo.svg", "tool": "pen", "message": "AI 聚焦" }),
            )
            .await
            .unwrap();

        let (latest, actions) = poll_studio_actions("design", base_seq);
        assert!(latest > base_seq);
        let doc_act = actions
            .iter()
            .find(|a| a["action"] == "doc_updated")
            .expect("doc_updated studio action must be emitted");
        let doc_path = doc_act["params"]["path"]
            .as_str()
            .expect("doc_updated path must be a string");
        assert!(
            Path::new(doc_path).is_absolute() && Path::new(doc_path).is_file(),
            "doc_updated must broadcast canonical absolute path, got: {doc_path}"
        );
        let focus_act = actions
            .iter()
            .find(|a| a["action"] == "focus_view" && a["params"]["tool"] == "pen")
            .expect("focus_view studio action must be emitted");
        let focus_path = focus_act["params"]["path"]
            .as_str()
            .expect("focus_view path must be a string");
        assert!(
            Path::new(focus_path).is_absolute() && Path::new(focus_path).is_file(),
            "focus_view must overwrite relative args.path with resolved absolute path, got: {focus_path}"
        );

        // Interactive Drawing Coach loop: show_demo -> practice (retract demo) -> critique
        let coach_demo = tools
            .execute(
                ws.clone(),
                "design__coach_step",
                json!({
                    "path": "live/sketch_lesson.qdesign",
                    "action": "show_demo",
                    "step_title": "第 1 步：铺明暗交界线",
                    "instruction": "用炭笔轻压中重两头虚，再用涂抹擦笔往暗部揉开"
                }),
            )
            .await
            .unwrap();
        assert!(coach_demo["demo_layer_id"].as_str().is_some());
        assert!(coach_demo["practice_layer_id"].as_str().is_some());
        assert!(coach_demo["critique_layer_id"].as_str().is_some());

        let coach_practice = tools
            .execute(
                ws.clone(),
                "design__coach_step",
                json!({
                    "path": "live/sketch_lesson.qdesign",
                    "action": "practice",
                    "step_title": "第 1 步：铺明暗交界线",
                    "demo_opacity": 0.0,
                    "recommended_tool": "brush",
                    "recommended_preset": "smudge_blender",
                    "recommended_color": "#2B2F36",
                    "recommended_radius": 14.0
                }),
            )
            .await
            .unwrap();
        assert_eq!(coach_practice["action"], "practice");
        let (_, coach_actions) = poll_studio_actions("design", latest);
        assert!(
            coach_actions
                .iter()
                .any(|a| a["action"] == "coach_step" && a["params"]["action"] == "practice"),
            "coach_step studio action must be broadcast"
        );
        runtime.shutdown().unwrap();
    }

    #[test]
    fn pro_photo_tools_liquify_curves_hsl_retouch_and_perspective_work_end_to_end() {
        let dir = tempdir().unwrap();
        let ws = Workspace::new(dir.path().to_path_buf()).unwrap();
        let mut raw = rust_design::RgbaImageBuf::new(96, 96);
        for y in 0..96u32 {
            for x in 0..96u32 {
                let px = if (28..68).contains(&x) && (24..72).contains(&y) {
                    [215, 168, 138, 255]
                } else {
                    [220, 224, 232, 255]
                };
                raw.set_pixel(x, y, px);
            }
        }
        std::fs::write(dir.path().join("portrait.png"), raw.to_png_bytes().unwrap()).unwrap();

        dispatch(
            &ws,
            "design__import_image",
            &json!({ "path": "edit.qdesign", "image_path": "portrait.png" }),
        )
        .unwrap();
        dispatch(
            &ws,
            "design__build_mask",
            &json!({ "path": "edit.qdesign", "fg_rect": [28.0, 24.0, 40.0, 48.0] }),
        )
        .unwrap();
        let split = dispatch(
            &ws,
            "design__extract_subject",
            &json!({ "path": "edit.qdesign", "subject_name": "人像主体" }),
        )
        .unwrap();
        assert_eq!(split["total_layers"], 2);

        let liq = dispatch(
            &ws,
            "design__liquify",
            &json!({
                "path": "edit.qdesign",
                "ops": [{ "mode": "push", "points": [[40.0, 50.0], [46.0, 50.0]], "radius": 18.0, "strength": 0.6 }],
                "freeze_background": true
            }),
        )
        .unwrap();
        assert_eq!(liq["ops_applied"], 1);

        let retouch = dispatch(
            &ws,
            "design__frequency_separation",
            &json!({ "path": "edit.qdesign", "radius": 8, "smooth_strength": 0.7, "texture_preserve": 0.9 }),
        )
        .unwrap();
        assert_eq!(retouch["auto_skin_mask"], true);

        let grade = dispatch(
            &ws,
            "design__color_grade_pro",
            &json!({
                "path": "edit.qdesign",
                "preset": "film_warm",
                "hsl": { "orange": { "luminance": 0.15 } },
                "scope": "subject"
            }),
        )
        .unwrap();
        assert_eq!(grade["applied_curves"], true);
        assert_eq!(grade["applied_hsl"], true);

        let persp = dispatch(
            &ws,
            "design__perspective_warp",
            &json!({ "path": "edit.qdesign", "mode": "keystone", "vertical": 0.15, "auto_crop": true }),
        )
        .unwrap();
        assert_eq!(persp["width"], 96);
        assert_eq!(persp["height"], 96);
    }

    #[test]
    fn installed_brushes_cache_reuses_arc_and_invalidates_on_change() {
        let dir = tempfile::tempdir().unwrap();
        let first = load_installed_brushes_from_cached(dir.path());
        let second = load_installed_brushes_from_cached(dir.path());
        assert!(Arc::ptr_eq(&first, &second), "unchanged dir must reuse cached Arc");

        // Write a tiny valid GIMP .gbr v2 brush (4x4 alpha mask) to trigger invalidation.
        let mut gbr = Vec::new();
        let name = b"CacheTestTip\0";
        let header_size = 28u32 + name.len() as u32;
        gbr.extend_from_slice(&header_size.to_be_bytes());
        gbr.extend_from_slice(&2u32.to_be_bytes());
        gbr.extend_from_slice(&4u32.to_be_bytes());
        gbr.extend_from_slice(&4u32.to_be_bytes());
        gbr.extend_from_slice(&1u32.to_be_bytes());
        gbr.extend_from_slice(b"GIMP");
        gbr.extend_from_slice(&25u32.to_be_bytes());
        gbr.extend_from_slice(name);
        gbr.extend_from_slice(&[255u8; 16]);
        std::fs::write(dir.path().join("cache_test.gbr"), &gbr).unwrap();

        let third = load_installed_brushes_from_cached(dir.path());
        assert!(!Arc::ptr_eq(&second, &third), "new brush file must invalidate cache");
        assert_eq!(third.len(), 1);
        assert_eq!(third[0].name, "cache test");

        let fourth = load_installed_brushes_from_cached(dir.path());
        assert!(Arc::ptr_eq(&third, &fourth), "post-refresh call must hit cache");
    }

    #[test]
    fn watercolor_recipe_and_stroke_overrides_reach_the_saved_layer() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let mut args = json!({
            "path": "water.qdesign", "layer_name": "wash",
            "strokes": [{
                "preset": "watercolor", "watercolor_style": "traditional",
                "points": [[40, 80], [240, 80]], "color": "#174883",
                "radius": 31, "water_load": 1.0, "grain": 0.84,
                "backrun_strength": 0.95, "backrun_scale": 0.12, "sediment": 0.8,
                "wet_edge": 0.92, "capillary": 0.7, "paper_roughness": 0.28
            }]
        });
        let response = dispatch(&ws, "design__paint_stroke", &args).unwrap();
        let saved = read_doc(&dir.path().join("water.qdesign")).unwrap();
        let layer = saved.layers.iter().find(|n| n.id == response["layer_id"]).unwrap();
        let NodeKind::Raster { bitmap } = &layer.kind else { panic!("expected raster") };
        let mut brush = BrushPresetId::Watercolor.default_settings();
        rust_design::WatercolorStyle::Traditional.apply(&mut brush);
        brush.radius = 31.;
        brush.water_load = 1.;
        brush.grain = 0.84;
        brush.watercolor = rust_design::WatercolorTexture {
            backrun_strength: 0.95, backrun_scale: 0.12, sediment: 0.8,
            wet_edge: 0.92, capillary: 0.7, paper_roughness: 0.28,
        };
        let mut expected = TiledBitmap::new();
        expected.stroke_path_with_brush(&[[40., 80.], [240., 80.]], &brush, Rgba8::rgb(23, 72, 131), false);
        assert!(bitmap == &expected);
        for (field, invalid) in [("capillary", json!(1.01)), ("watercolor_style", json!("unknown"))] {
            let old = args["strokes"][0][field].take();
            args["strokes"][0][field] = invalid;
            let err = dispatch(&ws, "design__paint_stroke", &args).unwrap_err();
            assert!(format!("{err:#}").contains(field));
            args["strokes"][0][field] = old;
        }
    }

    #[test]
    fn paint_stroke_uniformly_samples_large_batch_and_tags_layer_id() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let strokes: Vec<Value> = (0..320)
            .map(|i| {
                let y = 10.0 + (i as f32) * 1.5;
                json!({
                    "points": [[10.0, y], [50.0, y], [90.0, y], [130.0, y]],
                    "color": "#2B2F36",
                    "radius": 4.0,
                    "opacity": 0.8
                })
            })
            .collect();
        let res = dispatch(
            &ws,
            "design__paint_stroke",
            &json!({
                "path": "multi_brush.qdesign",
                "strokes": strokes
            }),
        )
        .unwrap();
        let layer_id = res["layer_id"].as_str().unwrap();
        let anim = res["animated_strokes"].as_array().unwrap();
        assert_eq!(anim.len(), 256, "large batch should be uniformly sampled to 256 strokes");
        assert_eq!(anim.first().unwrap()["layer_id"].as_str(), Some(layer_id));
        assert_eq!(anim.last().unwrap()["layer_id"].as_str(), Some(layer_id));
        // Uniform sampling must retain both the first stroke (y=10) and final stroke (y=488.5).
        let first_y = anim.first().unwrap()["points"][0][1].as_f64().unwrap();
        let last_y = anim.last().unwrap()["points"][0][1].as_f64().unwrap();
        assert!((first_y - 10.0).abs() < 0.01);
        assert!((last_y - (10.0 + 319.0 * 1.5)).abs() < 0.01);

        let focused = dispatch(
            &ws,
            "design__focus_view",
            &json!({
                "path": "multi_brush.qdesign",
                "zoom": 2.2,
                "center": [380.0, 210.0],
                "focus_rect": [260.0, 100.0, 240.0, 220.0]
            }),
        )
        .unwrap();
        assert_eq!(focused["center"], json!([380.0, 210.0]));
        assert_eq!(focused["focus_rect"], json!([260.0, 100.0, 240.0, 220.0]));

        // Schema must not lock `design__paint_stroke` preset to a closed enum so installed Krita/PS brushes work.
        let defs = schema::tool_definitions();
        let paint_def = defs
            .iter()
            .find(|d| d["name"] == "design__paint_stroke")
            .expect("paint_stroke schema");
        let preset_schema = &paint_def["inputSchema"]["properties"]["strokes"]["items"]["properties"]["preset"];
        assert_eq!(preset_schema["type"], "string");
        assert!(
            preset_schema.get("enum").is_none(),
            "preset schema must allow installed Krita/PS brush names"
        );
    }

    #[tokio::test]
    async fn paint_stroke_preview_renders_before_after_ref_compare_and_registers_artifact() {
        let dir = tempfile::tempdir().unwrap();
        let state_dir = tempfile::tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();

        // Create a simple reference image inside workspace.
        let mut ref_img = image::RgbaImage::from_pixel(256, 256, image::Rgba([240, 236, 226, 255]));
        for y in 80..176 {
            for x in 80..176 {
                ref_img.put_pixel(x, y, image::Rgba([60, 65, 72, 255]));
            }
        }
        ref_img.save(dir.path().join("ref_sphere.png")).unwrap();

        let visual = VisualContext {
            identity: json!({"task_id": "design-preview-task", "request_id": 1, "runtime": "single_agent"}),
            turn: Some(1),
            ..VisualContext::default()
        };
        let scope = DesignVisualScope {
            state_root: state_dir.path().to_path_buf(),
            visual,
        };

        // 1. Default `preview: true` -> side-by-side BEFORE | AFTER + durable visual_artifact.
        let res = dispatch_with_scope(
            &ws,
            "design__paint_stroke",
            &json!({
                "path": "sphere.qdesign",
                "strokes": [{
                    "preset": "charcoal_pencil",
                    "points": [[180.0, 200.0], [260.0, 240.0], [320.0, 210.0]],
                    "color": "#262A30",
                    "radius": 10.0,
                    "opacity": 0.7
                }],
                "preview": true
            }),
            Some(&scope),
        )
        .unwrap();
        let preview = &res["preview"];
        assert_eq!(preview["mode"], "before_after");
        assert_eq!(preview["panels"], json!(["BEFORE", "AFTER"]));
        assert_eq!(preview["inline_visual"], json!(true));
        let artifact_id = preview["artifact_id"].as_str().expect("artifact_id");
        let (_, png_bytes) =
            codex_workspace_mcp::plugin_host::visual_artifacts::read(state_dir.path(), "design-preview-task", artifact_id)
                .expect("stored preview PNG");
        let decoded = image::load_from_memory(&png_bytes).expect("valid PNG");
        assert!(decoded.width() > decoded.height(), "side-by-side strip should be wider than tall");

        // 2. Compare against workspace reference + grid + save_path.
        let ref_res = dispatch_with_scope(
            &ws,
            "design__paint_stroke",
            &json!({
                "path": "sphere.qdesign",
                "strokes": [{
                    "preset": "smudge_blender",
                    "points": [[200.0, 210.0], [270.0, 230.0]],
                    "color": "#262A30",
                    "radius": 14.0,
                    "opacity": 0.5
                }],
                "preview": {
                    "mode": "compare",
                    "reference_path": "ref_sphere.png",
                    "grid": true,
                    "max_size": 256,
                    "save_path": "previews/step2.png"
                }
            }),
            Some(&scope),
        )
        .unwrap();
        assert_eq!(ref_res["preview"]["mode"], "ref_compare");
        assert_eq!(ref_res["preview"]["panels"], json!(["REF", "AFTER"]));
        assert_eq!(ref_res["preview"]["saved_path"], "previews/step2.png");
        assert!(dir.path().join("previews/step2.png").is_file());
    }

    #[test]
    fn charcoal_taper_feathers_ends_and_alpha_lock_clips_to_painted_silhouette() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();

        // 1. Single charcoal stroke across x=40..160 at y=64 -> endpoints must be softer than midpoint.
        dispatch(
            &ws,
            "design__paint_stroke",
            &json!({
                "path": "taper.qdesign",
                "layer_name": "炭笔排线",
                "strokes": [{
                    "preset": "charcoal_pencil",
                    "points": [[40.0, 64.0], [100.0, 64.0], [160.0, 64.0]],
                    "color": "#20242A",
                    "radius": 6.0,
                    "opacity": 0.45
                }]
            }),
        )
        .unwrap();
        let doc = read_doc(&dir.path().join("taper.qdesign")).unwrap();
        let pm = rust_design::render_document_pixmap(&doc, 1.0).unwrap();
        let luma_at = |x: u32, y: u32| -> u32 {
            let idx = (y as usize * pm.width() as usize + x as usize) * 4;
            let d = pm.data();
            d[idx] as u32 + d[idx + 1] as u32 + d[idx + 2] as u32
        };
        // Higher luma = lighter (closer to white background); ends must be noticeably lighter than midpoint.
        let start_luma = luma_at(40, 64);
        let mid_luma = luma_at(100, 64);
        let end_luma = luma_at(160, 64);
        assert!(
            start_luma > mid_luma + 30 && end_luma > mid_luma + 30,
            "tapered charcoal endpoints should be lighter than midpoint (start={start_luma}, mid={mid_luma}, end={end_luma})"
        );

        // 2. Alpha lock: paint a clean warm disc on a dedicated layer, then sweep dark charcoal across it with alpha_lock=true.
        dispatch(
            &ws,
            "design__paint_stroke",
            &json!({
                "path": "taper.qdesign",
                "layer_name": "锁透明球体",
                "strokes": [{
                    "preset": "ink_pen",
                    "points": [[200.0, 200.0]],
                    "color": "#F5F2EB",
                    "radius": 24.0,
                    "hardness": 1.0,
                    "opacity": 1.0
                }]
            }),
        )
        .unwrap();
        dispatch(
            &ws,
            "design__paint_stroke",
            &json!({
                "path": "taper.qdesign",
                "layer_name": "锁透明球体",
                "alpha_lock": true,
                "strokes": [{
                    "preset": "charcoal_pencil",
                    "points": [[150.0, 200.0], [250.0, 200.0]],
                    "color": "#111111",
                    "radius": 12.0,
                    "opacity": 0.9
                }]
            }),
        )
        .unwrap();
        let doc2 = read_doc(&dir.path().join("taper.qdesign")).unwrap();
        let locked_layer = doc2
            .layers
            .iter()
            .find(|n| n.name == "锁透明球体")
            .expect("locked layer");
        let rust_design::NodeKind::Raster { bitmap } = &locked_layer.kind else {
            panic!("expected raster");
        };
        let alpha_at = |x: i32, y: i32| -> u8 {
            let tx = x.div_euclid(64);
            let ty = y.div_euclid(64);
            let lx = x.rem_euclid(64) as usize;
            let ly = y.rem_euclid(64) as usize;
            bitmap
                .tiles
                .get(&(tx, ty))
                .map(|t| t[(ly * 64 + lx) * 4 + 3])
                .unwrap_or(0)
        };
        let r_at = |x: i32, y: i32| -> u8 {
            let tx = x.div_euclid(64);
            let ty = y.div_euclid(64);
            let lx = x.rem_euclid(64) as usize;
            let ly = y.rem_euclid(64) as usize;
            bitmap.tiles[&(tx, ty)][(ly * 64 + lx) * 4]
        };
        // Inside the disc (200, 200) must be darkened by charcoal; outside (160, 200) & (240, 200) must remain alpha == 0!
        assert!(alpha_at(200, 200) > 200);
        assert!(r_at(200, 200) < 160, "inside alpha-locked silhouette must accept dark charcoal");
        assert_eq!(alpha_at(160, 200), 0, "alpha_lock must prevent spilling outside left silhouette");
        assert_eq!(alpha_at(240, 200), 0, "alpha_lock must prevent spilling outside right silhouette");
    }

    #[test]
    fn dynamic_art_textbook_tools_draw_structure_paint_region_and_record_step() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::new(dir.path().to_path_buf()).unwrap();
        dispatch(
            &ws,
            "design__create_document",
            &json!({ "path": "lesson.qdesign", "width": 320, "height": 320, "background": "#F5F2EB" }),
        )
        .unwrap();

        let st = dispatch(
            &ws,
            "design__draw_structure",
            &json!({
                "path": "lesson.qdesign",
                "guides": [
                    { "kind": "ellipse", "cx": 160, "cy": 160, "rx": 80, "ry": 80 },
                    { "kind": "arrow", "from": [40, 40], "to": [95, 95], "color": "#DC2626" },
                    { "kind": "ticks", "from": [160, 80], "to": [160, 240], "divisions": 2 }
                ]
            }),
        )
        .unwrap();
        assert_eq!(st["guides_drawn"], 3);
        assert_eq!(st["layer_name"], "结构辅助层");

        let step1 = dispatch(
            &ws,
            "design__record_step",
            &json!({
                "path": "lesson.qdesign",
                "title": "01 结构起形",
                "principle": "先定球体轮廓、1/2中线与左上45度光源方向。"
            }),
        )
        .unwrap();
        assert_eq!(step1["step_count"], 1);

        // Paint sphere base silhouette + alpha-locked charcoal hatch sphere form in one call.
        let reg = dispatch(
            &ws,
            "design__paint_region",
            &json!({
                "path": "lesson.qdesign",
                "layer_name": "球体主体",
                "regions": [
                    {
                        "shape": { "kind": "ellipse", "cx": 160, "cy": 160, "rx": 80, "ry": 80 },
                        "style": "charcoal_tone",
                        "grain": 0.0,
                        "feather_px": 1.0,
                        "shading": { "kind": "flat", "color": "#F5F2EB", "opacity": 1.0 }
                    },
                    {
                        "shape": { "kind": "rect", "x": 60, "y": 60, "width": 200, "height": 200 },
                        "style": "charcoal_hatch",
                        "hatch_angle_deg": -45.0,
                        "spacing": 4.5,
                        "stroke_width": 2.0,
                        "alpha_lock": true,
                        "shading": {
                            "kind": "sphere_form",
                            "center": [160, 160],
                            "rx": 80,
                            "ry": 80,
                            "light_dir": [-0.65, -0.65, 0.4],
                            "midtone_color": "#74706A",
                            "core_shadow_color": "#232120",
                            "opacity": 0.92
                        }
                    }
                ]
            }),
        )
        .unwrap();
        assert_eq!(reg["regions_painted"], 2);
        assert!(reg["pixels_touched"].as_u64().unwrap() > 10_000);

        let step2 = dispatch(
            &ws,
            "design__record_step",
            &json!({
                "path": "lesson.qdesign",
                "title": "02 球体五大调块面",
                "principle": "以30度交叉炭笔排线块面铺出灰面、明暗交界线与暗部反光。"
            }),
        )
        .unwrap();
        assert_eq!(step2["step_count"], 2);

        let inspected = dispatch(&ws, "design__inspect", &json!({ "path": "lesson.qdesign" })).unwrap();
        assert_eq!(inspected["steps"].as_array().unwrap().len(), 2);
        assert_eq!(inspected["steps"][1]["title"], "02 球体五大调块面");

        // Export PNG and feed it back through `design__analyze_reference` -> `design__paint_region`
        // (verifying full spatial-plane extraction -> curve-smoothed region painting round-trip).
        let exp = dispatch(
            &ws,
            "design__export_png",
            &json!({ "path": "lesson.qdesign", "output_path": "lesson_ref.png", "scale": 1.0 }),
        )
        .unwrap();
        assert!(exp["bytes"].as_u64().unwrap() > 1000);

        let analyzed = dispatch(
            &ws,
            "design__analyze_reference",
            &json!({
                "image_path": "lesson_ref.png",
                "path": "lesson.qdesign",
                "levels": 4,
                "detail": "medium",
                "max_planes": 32
            }),
        )
        .unwrap();
        let planes = analyzed["planes"].as_array().unwrap();
        assert!(
            !planes.is_empty(),
            "analyze_reference should extract geometric tonal planes"
        );
        let first_plane = &planes[0];
        let repainted = dispatch(
            &ws,
            "design__paint_region",
            &json!({
                "path": "lesson.qdesign",
                "layer_name": "解构复绘层",
                "note": "用解构几何分面与曲线削角复绘暗部块面",
                "regions": [{
                    "shape": {
                        "kind": "polygon",
                        "points": first_plane["points"],
                        "holes": first_plane.get("holes").cloned().unwrap_or_else(|| json!([])),
                        "smooth": first_plane["suggested_smooth"]
                    },
                    "style": "charcoal_hatch",
                    "hatch_angle_deg": first_plane["suggested_hatch_angle_deg"],
                    "feather_px": first_plane["suggested_feather_px"],
                    "shading": { "kind": "flat", "color": "#2E2C2A", "opacity": 0.65 }
                }]
            }),
        )
        .unwrap();
        assert!(repainted["pixels_touched"].as_u64().unwrap() > 200);

        // 3D Modeling -> 2D Painterly Rendering round-trip (`design__render_3d_scene`).
        let rendered_3d = dispatch(
            &ws,
            "design__render_3d_scene",
            &json!({
                "path": "asaro_3d.qdesign",
                "width": 320,
                "height": 400,
                "title": "3D 阿萨罗分面头像",
                "style": "charcoal_planar",
                "note": "建立3D阿萨罗分面头骨与左上45°主光，转绘为可编辑炭笔图层",
                "objects": [
                    { "kind": "asaro_head", "position": [0, 0, 0] }
                ]
            }),
        )
        .unwrap();
        assert!(rendered_3d["faces"].as_u64().unwrap() > 400);
        assert!(rendered_3d["steps_recorded"].as_u64().unwrap() >= 3);
        let exp3d = dispatch(
            &ws,
            "design__export_png",
            &json!({ "path": "asaro_3d.qdesign", "scale": 1.0 }),
        )
        .unwrap();
        assert!(exp3d["bytes"].as_u64().unwrap() > 6_000);

        // Stateful Blender-style procedural 3D modeling session:
        // init -> add blockout -> sculpt + slice + subdivide -> shade realistic + callouts -> export OBJ!
        let m_init = dispatch(
            &ws,
            "design__model3d_init",
            &json!({
                "path": "sculpt_demo.qdesign",
                "width": 320,
                "height": 400,
                "title": "过程式3D雕像",
                "style": "clay_wireframe",
                "note": "初始化3D白模工作台"
            }),
        )
        .unwrap();
        assert_eq!(m_init["created"], true);

        let m_add = dispatch(
            &ws,
            "design__model3d_add",
            &json!({
                "path": "sculpt_demo.qdesign",
                "name": "石膏主块",
                "kind": "asaro_head",
                "auto_frame": true,
                "step_title": "01 白模起大形",
                "note": "放入阿萨罗基础头骨块"
            }),
        )
        .unwrap();
        assert_eq!(m_add["object_count"], 1);
        assert_eq!(m_add["step_count"], 1);

        let m_mod = dispatch(
            &ws,
            "design__model3d_modify",
            &json!({
                "path": "sculpt_demo.qdesign",
                "target": "石膏主块",
                "ops": [
                    { "op": "sculpt", "brush": "indent", "center": [0.22, 0.12, 0.45], "radius": 0.16, "strength": 0.04, "mirror_x": true },
                    { "op": "subdivide", "levels": 1 }
                ],
                "step_title": "02 对称雕刻与细分高模",
                "note": "对称压深眼窝并执行 Catmull-Clark 细分"
            }),
        )
        .unwrap();
        assert!(m_mod["faces"].as_u64().unwrap() > 1500);
        assert_eq!(m_mod["step_count"], 2);

        let m_scene = dispatch(
            &ws,
            "design__model3d_scene",
            &json!({
                "path": "sculpt_demo.qdesign",
                "style": "charcoal_realistic",
                "shadow_catcher": true,
                "callouts": [
                    { "from_3d": [0.35, 0.05, 0.35], "to_2d": [0.85, 0.25], "label": "明暗交界线" }
                ],
                "step_title": "03 写实炭笔铺调与教学批注",
                "note": "切换写实炭笔模式并加上墙面投影与红线批注"
            }),
        )
        .unwrap();
        assert_eq!(m_scene["callout_count"], 1);
        assert_eq!(m_scene["step_count"], 3);

        let m_obj = dispatch(
            &ws,
            "design__model3d_export_obj",
            &json!({ "path": "sculpt_demo.qdesign" }),
        )
        .unwrap();
        assert!(m_obj["bytes"].as_u64().unwrap() > 10_000);
        assert!(m_obj["output_path"].as_str().unwrap().ends_with(".obj"));

        // Verify `design__ruler_view` renders crisp true-artboard pixel rulers for full & zoomed comparisons
        let ref_img = image::RgbaImage::from_fn(320, 380, |x, y| {
            let luma = if ((x as i32 - 160).pow(2) + (y as i32 - 170).pow(2)) < 90 * 90 {
                210
            } else {
                245
            };
            image::Rgba([luma, luma - 5, luma - 10, 255])
        });
        ref_img.save(ws.root().join("portrait_ref.png")).unwrap();

        let rv_ref = dispatch(
            &ws,
            "design__ruler_view",
            &json!({
                "mode": "ref_only",
                "reference_path": "portrait_ref.png",
                "width": 640,
                "height": 760,
                "grid": true,
                "output_path": "ref_ruler.png"
            }),
        )
        .unwrap();
        assert_eq!(rv_ref["mode"], "ref_only");
        assert_eq!(rv_ref["ruler_step_x"], json!([50, 10]));
        assert!(ws.root().join("ref_ruler.png").exists());

        let rv_zoom = dispatch(
            &ws,
            "design__ruler_view",
            &json!({
                "mode": "ref_compare",
                "path": "sculpt_demo.qdesign",
                "reference_path": "portrait_ref.png",
                "rect": [180, 140, 220, 180],
                "grid": true,
                "output_path": "zoom_ruler.png"
            }),
        )
        .unwrap();
        assert_eq!(rv_zoom["mode"], "ref_compare");
        assert_eq!(rv_zoom["ruler_step_x"], json!([20, 5]));
        assert_eq!(rv_zoom["panels"], json!(["REF", "CANVAS"]));
        assert!(ws.root().join("zoom_ruler.png").exists());
    }

    #[test]
    fn proto_tools_manage_screens_links_annotations_and_html_export() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();

        let created = dispatch(
            &ws,
            "design__create_document",
            &json!({
                "path": "app_flow.qdesign",
                "template": "mobile_prototype_flow"
            }),
        )
        .unwrap();
        assert_eq!(created["created"], true);

        let added = dispatch(
            &ws,
            "design__proto_add_screen",
            &json!({
                "path": "app_flow.qdesign",
                "id": "screen_settings",
                "name": "04 设置页",
                "description": "个人偏好与通知设置"
            }),
        )
        .unwrap();
        assert_eq!(added["screen_count"], 4);
        assert_eq!(added["screen"]["id"], "screen_settings");

        let linked = dispatch(
            &ws,
            "design__proto_link",
            &json!({
                "path": "app_flow.qdesign",
                "source_layer_id": "s2_task_card_2",
                "target_screen_id": "screen_settings",
                "label": "进入设置"
            }),
        )
        .unwrap();
        assert_eq!(linked["linked"], true);
        assert_eq!(linked["link_count"], 6);

        let ann = dispatch(
            &ws,
            "design__proto_annotate",
            &json!({
                "path": "app_flow.qdesign",
                "title": "设置项实时生效",
                "body": "切换开关后无需点击保存按钮，立即落盘。",
                "target_layer_id": "s2_task_card_2"
            }),
        )
        .unwrap();
        assert_eq!(ann["annotated"], true);
        assert_eq!(ann["annotation"]["number"], 4);

        let inspected = dispatch(
            &ws,
            "design__inspect",
            &json!({ "path": "app_flow.qdesign" }),
        )
        .unwrap();
        assert_eq!(inspected["screens"].as_array().unwrap().len(), 4);
        assert_eq!(inspected["links"].as_array().unwrap().len(), 6);
        assert_eq!(inspected["annotations"].as_array().unwrap().len(), 4);

        let exported = dispatch(
            &ws,
            "design__proto_export_html",
            &json!({ "path": "app_flow.qdesign" }),
        )
        .unwrap();
        assert_eq!(exported["exported"], true);
        let html = fs::read_to_string(ws.root().join("app_flow_prototype.html")).unwrap();
        assert!(html.contains("04 设置页"));
        assert!(html.contains("设置项实时生效"));
    }
}
