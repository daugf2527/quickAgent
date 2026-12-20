//! Built-in AI UI Prototyping & Lanhu Handoff tools:
//! - `design__proto_add_screen`: Add/update multi-screen UI artboards on the infinite prototype canvas
//! - `design__proto_link`: Bind clickable navigation flows between layers and target screens
//! - `design__proto_annotate`: Place numbered Lanhu-style PRD requirement callouts
//! - `design__proto_export_html`: Export a self-contained offline interactive HTML prototype

use super::{read_doc, relative_or_display, resolve_design_path, write_doc};
use codex_workspace_mcp::plugin_host::{Workspace, file_edit::display_path};
use anyhow::{Context, Result, anyhow, bail, ensure};
use rust_design::{
    DesignDocument, DesignTemplate, HandoffUnit, PrdAnnotation, PrototypeLink, Rgba8,
    SemanticCodeTarget, UiScreen, apply_theme_variant, export_interactive_html_prototype,
    extract_design_tokens, generate_css_tokens, generate_design_md, generate_semantic_screen_code,
};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

fn short_uid() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:x}", nanos & 0xFFFF_FFFF)
}

fn ensure_primary_screen_materialized(doc: &mut DesignDocument) {
    if doc.screens.is_empty() {
        doc.screens.push(UiScreen {
            id: "screen_1".to_string(),
            name: if doc.artboard.name.trim().is_empty() {
                "主页面".to_string()
            } else {
                doc.artboard.name.clone()
            },
            x: 0.0,
            y: 0.0,
            width: doc.artboard.width,
            height: doc.artboard.height,
            background: doc.artboard.background,
            description: String::new(),
        });
    }
}

pub(super) fn handle_proto_add_screen(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let mut doc = if path.is_file() {
        read_doc(&path)?
    } else {
        DesignDocument::from_template(DesignTemplate::MobileAppScreen)
    };

    let name = args["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("新页面")
        .to_string();
    let width = args["width"]
        .as_f64()
        .map(|v| (v as f32).clamp(120.0, 4096.0))
        .unwrap_or(doc.artboard.width.max(390.0));
    let height = args["height"]
        .as_f64()
        .map(|v| (v as f32).clamp(120.0, 4096.0))
        .unwrap_or(doc.artboard.height.max(844.0));
    let background = match args["background"].as_str() {
        Some(hex) if !hex.trim().is_empty() => {
            Rgba8::from_hex(hex).ok_or_else(|| anyhow!("invalid background color `{hex}`"))?
        }
        _ => doc.artboard.background,
    };
    let description = args["description"].as_str().unwrap_or("").trim().to_string();

    ensure_primary_screen_materialized(&mut doc);

    let requested_id = args["id"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    if let Some(id) = requested_id.as_deref()
        && let Some(existing) = doc.screens.iter_mut().find(|s| s.id == id)
    {
        existing.name = name;
        if let Some(x) = args["x"].as_f64() {
            existing.x = x as f32;
        }
        if let Some(y) = args["y"].as_f64() {
            existing.y = y as f32;
        }
        if args.get("width").and_then(Value::as_f64).is_some() {
            existing.width = width;
        }
        if args.get("height").and_then(Value::as_f64).is_some() {
            existing.height = height;
        }
        if args.get("background").and_then(Value::as_str).is_some() {
            existing.background = background;
        }
        if args.get("description").and_then(Value::as_str).is_some() {
            existing.description = description;
        }
        let updated = existing.clone();
        write_doc(&path, &doc)?;
        return Ok(json!({
            "updated": true,
            "path": relative_or_display(workspace, &path),
            "abs_path": display_path(&path).replace('\\', "/"),
            "screen": updated,
            "screen_count": doc.screens.len(),
        }));
    }

    let gap = args["gap"].as_f64().unwrap_or(80.0).clamp(16.0, 400.0) as f32;
    let default_x = doc
        .screens
        .iter()
        .map(|s| s.x + s.width)
        .fold(0.0f32, f32::max)
        + gap;
    let x = args["x"].as_f64().map(|v| v as f32).unwrap_or(default_x);
    let y = args["y"].as_f64().map(|v| v as f32).unwrap_or(0.0);
    let id = requested_id.unwrap_or_else(|| format!("screen_{}", doc.screens.len() + 1));

    let screen = UiScreen {
        id,
        name,
        x,
        y,
        width,
        height,
        background,
        description,
    };
    doc.screens.push(screen.clone());
    write_doc(&path, &doc)?;

    Ok(json!({
        "created": true,
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "screen": screen,
        "screen_count": doc.screens.len(),
    }))
}

pub(super) fn handle_proto_link(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    ensure!(path.is_file(), "design file does not exist: {raw_path}");
    let mut doc = read_doc(&path)?;

    if args["delete"].as_bool().unwrap_or(false) {
        let link_id = args["link_id"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let src_id = args["source_layer_id"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let before = doc.links.len();
        doc.links.retain(|l| {
            if let Some(id) = link_id {
                l.id != id
            } else if let Some(src) = src_id {
                l.source_layer_id != src
            } else {
                true
            }
        });
        let removed = before.saturating_sub(doc.links.len());
        write_doc(&path, &doc)?;
        return Ok(json!({
            "deleted": removed,
            "path": relative_or_display(workspace, &path),
            "abs_path": display_path(&path).replace('\\', "/"),
            "link_count": doc.links.len(),
        }));
    }

    let source_layer_id = if let Some(id) = args["source_layer_id"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        ensure!(
            doc.layers.iter().any(|n| n.id == id),
            "source_layer_id `{id}` not found"
        );
        id.to_string()
    } else if let Some(name) = args["source_layer_name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        doc.layers
            .iter()
            .rev()
            .find(|n| n.name == name)
            .map(|n| n.id.clone())
            .ok_or_else(|| anyhow!("source_layer_name `{name}` not found"))?
    } else {
        bail!("source_layer_id or source_layer_name is required");
    };

    ensure_primary_screen_materialized(&mut doc);

    let target_screen_id = if let Some(id) = args["target_screen_id"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        ensure!(
            doc.screens.iter().any(|s| s.id == id),
            "target_screen_id `{id}` not found"
        );
        id.to_string()
    } else if let Some(name) = args["target_screen_name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        doc.screens
            .iter()
            .find(|s| s.name == name)
            .map(|s| s.id.clone())
            .ok_or_else(|| anyhow!("target_screen_name `{name}` not found"))?
    } else {
        bail!("target_screen_id or target_screen_name is required");
    };

    let label = args["label"].as_str().unwrap_or("").trim().to_string();
    let transition = args["transition"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("push")
        .to_string();

    // Replace existing link from the same source layer so each interactive hotspot has a clear target.
    doc.links.retain(|l| l.source_layer_id != source_layer_id);
    let link = PrototypeLink {
        id: format!("link_{}_{}", doc.links.len() + 1, short_uid()),
        source_layer_id,
        target_screen_id,
        label,
        transition,
    };
    doc.links.push(link.clone());
    write_doc(&path, &doc)?;

    Ok(json!({
        "linked": true,
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "link": link,
        "link_count": doc.links.len(),
    }))
}

pub(super) fn handle_proto_annotate(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    ensure!(path.is_file(), "design file does not exist: {raw_path}");
    let mut doc = read_doc(&path)?;

    if args["delete"].as_bool().unwrap_or(false) {
        let ann_id = args["annotation_id"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let number = args["number"].as_u64().map(|v| v as u32);
        let before = doc.annotations.len();
        doc.annotations.retain(|a| {
            if let Some(id) = ann_id {
                a.id != id
            } else if let Some(num) = number {
                a.number != num
            } else {
                true
            }
        });
        let removed = before.saturating_sub(doc.annotations.len());
        write_doc(&path, &doc)?;
        return Ok(json!({
            "deleted": removed,
            "path": relative_or_display(workspace, &path),
            "abs_path": display_path(&path).replace('\\', "/"),
            "annotation_count": doc.annotations.len(),
        }));
    }

    let title = args["title"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("title is required"))?
        .to_string();
    let body = args["body"].as_str().unwrap_or("").trim().to_string();

    let target_layer_id = if let Some(id) = args["target_layer_id"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(id.to_string())
    } else if let Some(name) = args["target_layer_name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        doc.layers
            .iter()
            .rev()
            .find(|n| n.name == name)
            .map(|n| n.id.clone())
    } else {
        None
    };

    let (default_x, default_y) = if let Some(lid) = target_layer_id.as_deref()
        && let Some(node) = doc.layers.iter().find(|n| n.id == lid)
    {
        let [bx, by, bw, _] = node.bounds();
        (bx + bw - 6.0, by + 6.0)
    } else {
        (40.0, 40.0)
    };
    let x = args["x"].as_f64().map(|v| v as f32).unwrap_or(default_x);
    let y = args["y"].as_f64().map(|v| v as f32).unwrap_or(default_y);
    let screen_id = args["screen_id"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| Some(doc.screen_for_point(x, y).id));

    let next_num = doc
        .annotations
        .iter()
        .map(|a| a.number)
        .max()
        .unwrap_or(0)
        + 1;
    let ann = PrdAnnotation {
        id: format!("prd_{}_{}", next_num, short_uid()),
        number: next_num,
        x,
        y,
        title,
        body,
        target_layer_id,
        screen_id,
    };
    doc.annotations.push(ann.clone());
    write_doc(&path, &doc)?;

    Ok(json!({
        "annotated": true,
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "annotation": ann,
        "annotation_count": doc.annotations.len(),
    }))
}

pub(super) fn handle_proto_export_html(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    ensure!(path.is_file(), "design file does not exist: {raw_path}");
    let doc = read_doc(&path)?;

    let out_path = if let Some(out) = args["output_path"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        resolve_design_path(workspace, out, false)?
    } else {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("prototype");
        path.with_file_name(format!("{stem}_prototype.html"))
    };

    let html = export_interactive_html_prototype(&doc);
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create dir {}", display_path(parent)))?;
    }
    std::fs::write(&out_path, html.as_bytes())
        .with_context(|| format!("failed to write {}", display_path(&out_path)))?;

    Ok(json!({
        "exported": true,
        "output_path": relative_or_display(workspace, &out_path),
        "abs_output_path": display_path(&out_path).replace('\\', "/"),
        "screen_count": doc.effective_screens().len(),
        "link_count": doc.links.len(),
        "annotation_count": doc.annotations.len(),
        "bytes": html.len(),
    }))
}

pub(super) fn handle_proto_design_system(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    ensure!(path.is_file(), "design file does not exist: {raw_path}");
    let doc = read_doc(&path)?;

    let unit = args["unit"]
        .as_str()
        .and_then(HandoffUnit::from_name)
        .unwrap_or(HandoffUnit::Px);
    let tokens = extract_design_tokens(&doc);
    let screen_w = doc
        .effective_screens()
        .first()
        .map(|s| s.width)
        .unwrap_or(doc.artboard.width);
    let css_tokens = generate_css_tokens(&tokens, unit, screen_w);
    let design_md = generate_design_md(&doc);

    let mut written_md: Option<String> = None;
    let mut written_css: Option<String> = None;

    if args["write_design_md"].as_bool().unwrap_or(true) {
        let md_path = if let Some(out) = args["output_path"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            resolve_design_path(workspace, out, false)?
        } else {
            path.with_file_name("DESIGN.md")
        };
        if let Some(parent) = md_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&md_path, design_md.as_bytes())?;
        written_md = Some(relative_or_display(workspace, &md_path));
    }

    if args["write_css_tokens"].as_bool().unwrap_or(false) {
        let css_path = path.with_file_name("design-tokens.css");
        std::fs::write(&css_path, css_tokens.as_bytes())?;
        written_css = Some(relative_or_display(workspace, &css_path));
    }

    Ok(json!({
        "tokens": tokens,
        "unit": unit.label(),
        "design_md_path": written_md,
        "css_tokens_path": written_css,
        "design_md": design_md,
        "css_tokens": css_tokens,
    }))
}

pub(super) fn handle_proto_export_code(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    ensure!(path.is_file(), "design file does not exist: {raw_path}");
    let doc = read_doc(&path)?;

    let target = args["target"]
        .as_str()
        .and_then(SemanticCodeTarget::from_name)
        .unwrap_or(SemanticCodeTarget::ReactTailwind);
    let screens = doc.effective_screens();
    let screen = if let Some(sid) = args["screen_id"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        screens
            .iter()
            .find(|s| s.id == sid || s.name == sid)
            .cloned()
            .ok_or_else(|| anyhow!("screen `{sid}` not found"))?
    } else {
        screens
            .into_iter()
            .next()
            .ok_or_else(|| anyhow!("no screen found in document"))?
    };

    let code = generate_semantic_screen_code(&doc, &screen, target);
    let out_path = if let Some(out) = args["output_path"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        resolve_design_path(workspace, out, false)?
    } else {
        path.with_file_name(format!("{}.{}", screen.id, target.ext()))
    };
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&out_path, code.as_bytes())?;

    Ok(json!({
        "exported": true,
        "screen_id": screen.id,
        "screen_name": screen.name,
        "target": target,
        "output_path": relative_or_display(workspace, &out_path),
        "abs_output_path": display_path(&out_path).replace('\\', "/"),
        "code": code,
    }))
}

pub(super) fn handle_proto_theme_variant(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    ensure!(path.is_file(), "design file does not exist: {raw_path}");
    let mut doc = read_doc(&path)?;

    let theme = args["theme"].as_str().unwrap_or("dark").trim().to_ascii_lowercase();
    let dark = theme != "light";
    apply_theme_variant(&mut doc, dark);

    let out_path = if let Some(out) = args["output_path"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        resolve_design_path(workspace, out, true)?
    } else {
        path.clone()
    };
    write_doc(&out_path, &doc)?;

    Ok(json!({
        "theme": if dark { "dark" } else { "light" },
        "path": relative_or_display(workspace, &out_path),
        "abs_path": display_path(&out_path).replace('\\', "/"),
        "screen_count": doc.effective_screens().len(),
    }))
}

/// Bind or update the procedural generator script ("Design-as-Code" DNA) stored inside a `.qdesign` file.
pub(super) fn handle_attach_source_script(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    ensure!(path.is_file(), "design file does not exist: {raw_path}");
    ensure!(
        path.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("qdesign")),
        "source script can only be embedded into a .qdesign document (got `{raw_path}`)"
    );
    let mut doc = read_doc(&path)?;

    let raw_script_path = args["script_path"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let (code, normalized_script_path) = if let Some(inline_code) = args["code"].as_str() {
        let sp = raw_script_path
            .map(|p| {
                resolve_design_path(workspace, p, false)
                    .map(|abs| relative_or_display(workspace, &abs).replace('\\', "/"))
                    .unwrap_or_else(|_| p.replace('\\', "/"))
            });
        (inline_code.to_string(), sp)
    } else if let Some(sp_raw) = raw_script_path {
        let abs = resolve_design_path(workspace, sp_raw, false)?;
        ensure!(abs.is_file(), "script_path does not exist: {sp_raw}");
        let content = std::fs::read_to_string(&abs)
            .map_err(|e| anyhow!("failed to read script `{}`: {e}", display_path(&abs)))?;
        let rel = relative_or_display(workspace, &abs).replace('\\', "/");
        (content, Some(rel))
    } else {
        bail!("either `script_path` or `code` must be provided");
    };

    ensure!(!code.trim().is_empty(), "source script code must not be empty");

    let language = args["language"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| {
            normalized_script_path
                .as_deref()
                .map(rust_design::SourceScript::infer_language)
                .unwrap_or_else(|| "js".to_string())
        });

    let run_command = args["run_command"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            normalized_script_path
                .as_deref()
                .and_then(|p| rust_design::SourceScript::infer_run_command(p, &language))
        });

    let note = args["note"].as_str().unwrap_or("").trim().to_string();
    let line_count = code.lines().count();
    let bytes = code.len();

    doc.source_script = Some(rust_design::SourceScript {
        language: language.clone(),
        path: normalized_script_path.clone(),
        run_command: run_command.clone(),
        code,
        note: note.clone(),
    });
    write_doc(&path, &doc)?;

    Ok(json!({
        "attached": true,
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "language": language,
        "script_path": normalized_script_path,
        "run_command": run_command,
        "line_count": line_count,
        "bytes": bytes,
        "note": note,
    }))
}

/// Retrieve (and optionally extract back to disk) the procedural generator script stored inside a `.qdesign` file.
pub(super) fn handle_get_source_script(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    ensure!(path.is_file(), "design file does not exist: {raw_path}");
    let doc = read_doc(&path)?;

    let Some(script) = doc.source_script else {
        return Ok(json!({
            "attached": false,
            "path": relative_or_display(workspace, &path),
            "message": "该 .qdesign 尚未绑定过程源码脚本；可通过 design__attach_source_script 绑定 .js/.py 绘图脚本。",
        }));
    };

    let mut extracted_to: Option<String> = None;
    if let Some(extract_raw) = args["extract_to"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let dst = resolve_design_path(workspace, extract_raw, false)?;
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&dst, script.code.as_bytes())?;
        extracted_to = Some(relative_or_display(workspace, &dst).replace('\\', "/"));
    }

    let workspace_file_exists = script
        .path
        .as_deref()
        .and_then(|p| resolve_design_path(workspace, p, false).ok())
        .is_some_and(|p| p.is_file());

    Ok(json!({
        "attached": true,
        "path": relative_or_display(workspace, &path),
        "language": script.language,
        "script_path": script.path,
        "workspace_file_exists": workspace_file_exists,
        "run_command": script.run_command,
        "note": script.note,
        "line_count": script.line_count(),
        "extracted_to": extracted_to,
        "code": script.code,
    }))
}
