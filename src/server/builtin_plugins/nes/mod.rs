//! Built-in Pure-Rust NES/Famicom Retro Console plugin (`nes__*`).

use std::{
    collections::BTreeMap,
    future::Future,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::{
    media::visual_artifacts::{self, VisualContext},
    server::{
        builtin_plugins::ToolHandler,
        plugin_protocol::{NativeContributions, NativeTool, ToolPermission},
        skill_packages::{self, Package},
    },
};

pub mod routes {
    pub fn router() -> axum::Router {
        qa_plugin_nes::routes::router()
    }
}

#[derive(Clone, Debug)]
struct NesTaskScope {
    state_root: PathBuf,
    visual: VisualContext,
}

tokio::task_local! {
    static NES_TASK_SCOPE: NesTaskScope;
}

pub(crate) async fn scoped<F: Future>(
    state_root: PathBuf,
    visual: VisualContext,
    f: F,
) -> F::Output {
    NES_TASK_SCOPE
        .scope(NesTaskScope { state_root, visual }, f)
        .await
}

fn current_scope() -> Option<NesTaskScope> {
    NES_TASK_SCOPE.try_with(Clone::clone).ok()
}

pub(crate) fn is_tool(name: &str) -> bool {
    name.starts_with("nes__")
}

pub(super) fn package() -> Result<Package> {
    let handler: ToolHandler = Arc::new(|workspace, name, args| {
        Box::pin(async move {
            let root = workspace.root().to_path_buf();
            execute_tool(&root, &name, args).await
        })
    });
    let definitions: Vec<Value> = serde_json::from_str(include_str!("tools.json"))?;
    let tools = definitions
        .into_iter()
        .map(|definition| {
            let name = definition["name"]
                .as_str()
                .context("NES tool has no name")?
                .to_owned();
            Ok((
                name,
                NativeTool {
                    definition,
                    handler: handler.clone(),
                    permission: ToolPermission::ReadOnly,
                },
            ))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    let root = crate::resources::root();
    skill_packages::load_builtin(
        &root.join("src/server/builtin_plugins/nes"),
        Arc::new(NativeContributions {
            tools,
            frontend_entries: Vec::new(),
            on_unmount: None,
        }),
    )
}

async fn execute_tool(workspace_root: &Path, name: &str, args: Value) -> Result<Value> {
    let console = qa_plugin_nes::console::global_console().clone();
    let ws_root = workspace_root.to_path_buf();
    let tool_name = name.to_owned();
    let scope = current_scope();

    if tool_name == "nes__capture" {
        let (png_bytes, w, h, snap) = tokio::task::spawn_blocking(move || {
            let (_, w, h, raw) = console.latest_raw_frame_rgba();
            let png = qa_plugin_nes::console::encode_rgba_to_png_dims(&raw, w, h)?;
            let snap = console.snapshot();
            Ok::<_, anyhow::Error>((png, w, h, snap))
        })
        .await
        .context("NES capture worker failed")??;
        let mut out = json!({
            "width": w,
            "height": h,
            "frame_count": snap.frame_count,
            "system": snap.system,
            "rom_name": snap.rom_name,
            "loaded": snap.loaded,
            "paused": snap.paused,
        });
        if let Some(scope) = scope
            && !scope.visual.task_id().is_empty()
        {
            let meta = json!({
                "source": "nes.capture",
                "width": w,
                "height": h,
                "frame_count": snap.frame_count,
                "system": snap.system,
                "rom_name": snap.rom_name,
            });
            let artifact = tokio::task::spawn_blocking(move || {
                visual_artifacts::save(&scope.state_root, &scope.visual, meta, &png_bytes)
            })
            .await
            .context("NES artifact save worker failed")??;
            if let Some(id) = artifact["artifact_id"].as_str() {
                out["artifact_id"] = json!(id);
            }
            out["visual_artifact"] = artifact;
        } else {
            out["png_b64"] =
                json!(base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &png_bytes));
        }
        return Ok(out);
    }

    tokio::task::spawn_blocking(move || match tool_name.as_str() {
        "nes__status" => console.apply_action(json!({ "action": "get_state" })),
        "nes__load_demo" => console.apply_action(json!({ "action": "load_demo" })),
        "nes__load_rom" => {
            let raw = args["path"]
                .as_str()
                .context("missing `path` argument")?;
            let p = Path::new(raw);
            let abs = if p.is_absolute() {
                p.to_path_buf()
            } else {
                ws_root.join(p)
            };
            console.apply_action(json!({
                "action": "load_rom",
                "path": abs.to_string_lossy()
            }))
        }
        "nes__press" => {
            let has_buttons = args["buttons"].as_array().is_some();
            let has_mask = args["mask"].as_u64().is_some();
            if !has_buttons && !has_mask {
                bail!("nes__press requires either `buttons` or `mask`");
            }
            let mut payload = args;
            payload["action"] = json!("press");
            console.apply_action(payload)
        }
        "nes__save_state" => {
            let op = args["op"].as_str().unwrap_or("save");
            let slot = args["slot"].as_u64().unwrap_or(0);
            let action = if op == "load" { "load_state" } else { "save_state" };
            console.apply_action(json!({ "action": action, "slot": slot }))
        }
        "nes__set_options" => {
            if args["reset"].as_bool().unwrap_or(false) {
                let _ = console.apply_action(json!({ "action": "reset" }))?;
            }
            if let Some(paused) = args["paused"].as_bool() {
                let _ = console.apply_action(json!({ "action": "pause", "paused": paused }))?;
            }
            let mut payload = args;
            payload["action"] = json!("set_options");
            console.apply_action(payload)
        }
        "nes__read_ram" => {
            let mut payload = args;
            payload["action"] = json!("read_ram");
            console.apply_action(payload)
        }
        "nes__step_frames" => {
            if args["masks"].as_array().is_some() {
                let mut payload = args;
                payload["action"] = json!("step_headless");
                console.apply_action(payload)
            } else {
                let mut payload = args;
                payload["action"] = json!("step_frames");
                console.apply_action(payload)
            }
        }
        "nes__record" => {
            let op = args["op"].as_str().unwrap_or("status");
            match op {
                "start" => {
                    let raw = args["path"]
                        .as_str()
                        .context("missing `path` for nes__record op=start")?;
                    let p = Path::new(raw);
                    let abs = if p.is_absolute() {
                        p.to_path_buf()
                    } else {
                        ws_root.join(p)
                    };
                    let mut payload = args;
                    payload["action"] = json!("start_recording");
                    payload["path"] = json!(abs.to_string_lossy());
                    console.apply_action(payload)
                }
                "stop" => console.apply_action(json!({ "action": "stop_recording" })),
                "status" => console.apply_action(json!({ "action": "recording_status" })),
                other => bail!("unknown nes__record op `{other}` (expected start|stop|status)"),
            }
        }
        "nes__video_record" => {
            let op = args["op"].as_str().unwrap_or("status");
            match op {
                "start" => {
                    let mut payload = json!({
                        "action": "start_video_recording",
                        "include_audio": args["include_audio"].as_bool().unwrap_or(true),
                    });
                    if let Some(raw) = args["path"].as_str() {
                        let p = Path::new(raw);
                        let abs = if p.is_absolute() {
                            p.to_path_buf()
                        } else {
                            ws_root.join(p)
                        };
                        payload["path"] = json!(abs.to_string_lossy());
                    }
                    if let Some(scale) = args["scale"].as_u64() {
                        payload["scale"] = json!(scale);
                    }
                    console.apply_action(payload)
                }
                "stop" => console.apply_action(json!({ "action": "stop_video_recording" })),
                "status" => console.apply_action(json!({ "action": "video_recording_status" })),
                "list" => console.apply_action(json!({ "action": "list_video_recordings" })),
                other => bail!("unknown nes__video_record op `{other}` (expected start|stop|status|list)"),
            }
        }
        other => bail!("unknown NES tool `{other}`"),
    })
    .await
    .context("NES tool worker failed")?
}
