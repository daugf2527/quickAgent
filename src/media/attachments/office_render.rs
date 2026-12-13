//! Python/Office rendering, PPTX slide extraction, and DOCX picture export helpers.

use super::{MAX_BYTES, MAX_PICTURES, doc_index, vision_copy};
use crate::server::agent_service::AgentServiceState;
use anyhow::{Context, Result, ensure};
use base64::Engine;
use serde_json::{Value, json};
use std::path::{Path as FsPath, PathBuf};

pub(super) const RENDER_PDF_PAGE_PY: &str = r#"import shutil, subprocess, sys
pdf_path, page_str = sys.argv[1], sys.argv[2]
page_num = int(page_str)
if shutil.which('pdftoppm'):
    r = subprocess.run(['pdftoppm', '-f', page_str, '-l', page_str, '-singlefile', '-scale-to', '2048', '-png', pdf_path], stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=30, check=True)
    sys.stdout.buffer.write(r.stdout)
    sys.exit(0)
try:
    import fitz
    with fitz.open(pdf_path) as doc:
        if page_num < 1 or page_num > len(doc):
            raise ValueError(f'PDF page {page_num} out of range (1..{len(doc)})')
        page = doc[page_num - 1]
        rect = page.rect
        max_dim = max(rect.width, rect.height, 1.0)
        scale = min(2048.0 / max_dim, 3.0)
        pix = page.get_pixmap(matrix=fitz.Matrix(scale, scale), alpha=False)
        sys.stdout.buffer.write(pix.tobytes('png'))
        sys.exit(0)
except ImportError:
    pass
try:
    import io, pypdfium2 as pdfium
    doc = pdfium.PdfDocument(pdf_path)
    if page_num < 1 or page_num > len(doc):
        raise ValueError(f'PDF page {page_num} out of range (1..{len(doc)})')
    page = doc[page_num - 1]
    w, h = page.get_size()
    scale = min(2048.0 / max(w, h, 1.0), 3.0)
    pil_img = page.render(scale=scale).to_pil()
    buf = io.BytesIO()
    pil_img.save(buf, format='PNG')
    sys.stdout.buffer.write(buf.getvalue())
    sys.exit(0)
except ImportError:
    pass
print('PDF 页面渲染需要安装 Poppler (pdftoppm) 或 Python PyMuPDF (pip install pymupdf)', file=sys.stderr)
sys.exit(1)
"#;

fn configure_hidden_command(cmd: &mut std::process::Command) {
    crate::platform::configure_bg_command(cmd);
}

fn resolve_python() -> (&'static str, &'static [&'static str]) {
    static PYTHON: std::sync::OnceLock<(&'static str, &'static [&'static str])> =
        std::sync::OnceLock::new();
    *PYTHON.get_or_init(|| {
        #[cfg(windows)]
        const CANDIDATES: &[(&str, &[&str])] = &[
            ("python", &[]),
            ("py", &["-3"]),
            ("python3", &[]),
        ];
        #[cfg(not(windows))]
        const CANDIDATES: &[(&str, &[&str])] = &[
            ("python3", &[]),
            ("python", &[]),
        ];
        for &(exe, args) in CANDIDATES {
            let mut probe = std::process::Command::new(exe);
            probe.args(args).arg("--version");
            configure_hidden_command(&mut probe);
            if let Ok(out) = probe.output()
                && out.status.success()
            {
                let ver = String::from_utf8_lossy(&out.stdout);
                let err = String::from_utf8_lossy(&out.stderr);
                if ver.starts_with("Python 3.") || err.starts_with("Python 3.") {
                    return (exe, args);
                }
            }
        }
        CANDIDATES[0]
    })
}

pub(crate) fn python_command() -> std::process::Command {
    let (exe, args) = resolve_python();
    let mut cmd = std::process::Command::new(exe);
    cmd.args(args);
    configure_hidden_command(&mut cmd);
    cmd
}

pub(super) fn run_pptx_script(input: &PathBuf, mode: &str, target: Option<&str>) -> Result<Value> {
    let mut command = python_command();
    command
        .arg("-I")
        .arg("-c")
        .arg(include_str!("read_pptx.py"))
        .arg(input)
        .arg(mode);
    if let Some(target) = target {
        command.arg(target);
    }
    let output = command.output()?;
    ensure!(
        output.status.success(),
        "PPTX 解析失败：{}",
        String::from_utf8_lossy(&output.stderr)
            .chars()
            .take(400)
            .collect::<String>()
    );
    ensure!(
        output.stdout.len() <= 256 * 1024 * 1024,
        "PPTX 提取结果过大"
    );
    Ok(serde_json::from_slice(&output.stdout)?)
}
/// A portable extracted picture: PNG, JPEG or WEBP bytes, with its size.
pub(super) fn portable_picture(
    format: &str,
    data: Vec<u8>,
) -> Result<(String, &'static str, Vec<u8>, u32, u32)> {
    let (ext, media, data) = match format {
        "png" => ("png", "image/png", data),
        "jpg" | "jpeg" => ("jpg", "image/jpeg", data),
        "webp" => ("webp", "image/webp", data),
        "gif" => {
            let decoded = image::load_from_memory_with_format(&data, image::ImageFormat::Gif)?;
            let mut png = Vec::new();
            decoded.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;
            ("png", "image/png", png)
        }
        other => anyhow::bail!("格式 .{other} 暂不能搬运（支持 png、jpg、webp、gif）"),
    };
    ensure!(data.len() <= MAX_BYTES, "图片超过 100 MiB");
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(&data))
        .with_guessed_format()?
        .into_dimensions()?;
    ensure!(
        w > 0 && h > 0 && w <= 8192 && h <= 8192 && u64::from(w) * u64::from(h) <= 64_000_000,
        "图片尺寸超过限制"
    );
    Ok((ext.into(), media, data, w, h))
}
pub(super) fn picture_file_name(id: &str, name: &str, ext: &str) -> String {
    let stem: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ' '))
        .take(40)
        .collect();
    let stem = stem.trim().replace(' ', "_");
    if stem.is_empty() {
        format!("{id}.{ext}")
    } else {
        format!("{id}_{stem}.{ext}")
    }
}
pub(super) async fn render_pptx_page_with_url(render_url: &str, input: &FsPath, page: u64) -> Result<Vec<u8>> {
    ensure!(page > 0 && page <= 10000, "page_index must be between 1 and 10000");
    let bytes = tokio::fs::read(input).await?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .no_proxy()
        .build()?;
    let url = format!("{}/render?page={page}&width=1280", render_url.trim_end_matches('/'));
    let resp = client
        .post(&url)
        .header("content-type", "application/octet-stream")
        .body(bytes)
        .send()
        .await
        .with_context(|| format!("PPTX 页面渲染服务连接失败（{url}）"))?;
    let status = resp.status();
    let body = resp.bytes().await?;
    if !status.is_success() {
        let msg = serde_json::from_slice::<Value>(&body)
            .ok()
            .and_then(|v| v["error"]["message"].as_str().map(str::to_owned))
            .unwrap_or_else(|| String::from_utf8_lossy(&body).chars().take(300).collect());
        anyhow::bail!("PPTX 页面渲染失败（HTTP {status}）：{msg}");
    }
    ensure!(!body.is_empty() && body.len() <= MAX_BYTES, "PPTX 渲染截图超出限制");
    Ok(body.to_vec())
}

fn pptx_render_url() -> String {
    std::env::var("PPT_RENDER_URL")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:8787".to_owned())
}

pub(super) async fn render_pptx_slide_artifact(
    root: &FsPath,
    task: &str,
    reference: &Value,
    input: &FsPath,
    page: u64,
    render_url: &str,
    meta: Option<(String, usize)>,
) -> Result<Value> {
    let rendered = render_pptx_page_with_url(render_url, input, page).await?;
    let root = root.to_path_buf();
    let task = task.to_owned();
    let reference = reference.clone();
    tokio::task::spawn_blocking(move || -> Result<Value> {
        let (png, normalization) = vision_copy(&rendered)?;
        let context = if let Some((receipt, turn)) = meta {
            crate::media::visual_artifacts::VisualContext {
                identity: json!({"task_id":task,"request_id":turn,"node_id":format!("attachment:{receipt}:pptx_page:{page}")}),
                turn: Some(turn),
                ..Default::default()
            }
        } else {
            crate::media::visual_artifacts::VisualContext {
                identity: json!({"task_id":task}),
                ..Default::default()
            }
        };
        let artifact = crate::media::visual_artifacts::save(
            &root,
            &context,
            json!({
                "source": "user_pptx",
                "converted_from": "pptx",
                "attachment": reference,
                "page_index": page,
                "normalization": normalization,
            }),
            &png,
        )?;
        Ok(json!({
            "attachment": reference,
            "page_index": page,
            "artifact_id": artifact["artifact_id"],
            "source_kind": "pptx_rendered_screenshot",
            "notice": format!("这是由用户上传的 PPTX 附件第 {page} 页自动渲染转化生成的整页截图，仅供查看该页的页面样式、配色、版式与视觉风格。"),
            "next": "Call await vision.analyze_images({ artifact_ids: [artifact_id], question }) inside run_js to inspect the visual style, colors, typography and layout of this converted PPTX slide."
        }))
    })
    .await?
}

/// A PPTX attachment: its text, tables, charts, style summary and notes page by page;
/// `page_index` renders one slide as a visual screenshot artifact; `slide` / `picture`
/// extracts its embedded pictures as visual artifacts.
#[cfg(test)]
pub(super) async fn read_pptx(
    state: &AgentServiceState,
    task: &str,
    args: &Value,
    input: &PathBuf,
    reference: Value,
    remote: Option<String>,
) -> Result<Value> {
    read_pptx_with_meta(state, task, args, input, reference, remote, None).await
}

pub(super) async fn read_pptx_with_meta(
    state: &AgentServiceState,
    task: &str,
    args: &Value,
    input: &PathBuf,
    reference: Value,
    remote: Option<String>,
    meta: Option<(String, usize)>,
) -> Result<Value> {
    if let Some(page) = args["page_index"].as_u64() {
        return render_pptx_slide_artifact(
            state.workspace.root(),
            task,
            &reference,
            input,
            page,
            &pptx_render_url(),
            meta,
        )
        .await;
    }
    if args.get("page_index").is_some_and(|v| !v.is_null()) {
        anyhow::bail!("page_index must be a positive integer");
    }
    let target = args["picture"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| args["slide"].as_u64().map(|n| n.to_string()));
    let Some(target) = target else {
        if args["mode"]
            .as_str()
            .is_some_and(|m| m.trim().eq_ignore_ascii_case("pictures"))
        {
            anyhow::bail!("PPTX 图片提取需要传入 slide（从 1 开始的页码）或 picture（图片编号，如 \"s1p1\"）");
        }
        let root = state.workspace.root().to_path_buf();
        let attachment_id = reference["attachmentId"]
            .as_str()
            .or_else(|| args["attachment_id"].as_str())
            .context("missing attachment_id")?
            .to_owned();
        let doc_name = reference["name"]
            .as_str()
            .unwrap_or("presentation.pptx")
            .to_owned();
        let args_cloned = args.clone();
        let (parsed, cached) = tokio::task::spawn_blocking(move || {
            doc_index::load_or_parse_attachment(&root, &attachment_id, &doc_name)
        })
        .await??;
        return doc_index::query_document(&parsed, cached, &args_cloned, reference, remote);
    };
    let root = state.workspace.root();
    let script_input = input.clone();
    let listed = tokio::task::spawn_blocking(move || {
        run_pptx_script(&script_input, "pictures", Some(&target))
    })
    .await??;
    let pictures = listed["pictures"].as_array().cloned().unwrap_or_default();
    let mut moved = Vec::new();
    let mut skipped = Vec::new();
    for picture in pictures.iter().take(MAX_PICTURES) {
        let id = picture["id"].as_str().unwrap_or("").to_owned();
        let outcome = async {
            let raw = base64::engine::general_purpose::STANDARD.decode(picture["data"].as_str().unwrap_or(""))?;
            let (ext, media, data, w, h) = portable_picture(picture["format"].as_str().unwrap_or(""), raw)?;
            let name = picture_file_name(&id, picture["name"].as_str().unwrap_or(""), &ext);
            let context=crate::media::visual_artifacts::VisualContext {identity:json!({"task_id":task}),..Default::default()};
            let saved=crate::media::visual_artifacts::save(root,&context,json!({"source":"attachment","attachment":reference,"picture_id":id}),&data)?;
            let remote=crate::server::plugin_io::import_picture(state,task,&name,media,&data).await?;
            let mut result=json!({"id":id,"name":picture["name"],"alt":picture["alt"],"artifact_id":saved["artifact_id"],"width_px":w,"height_px":h,"aspect_ratio":(f64::from(w)/f64::from(h)*1000.0).round()/1000.0,"source_rect_cm":picture["rect_cm"]});
            if let Some(imported)=remote {result["remote_path"]=imported["path"].clone();result["src"]=imported["src"].clone();}
            Ok::<_, anyhow::Error>(result)
        }.await;
        match outcome {
            Ok(done) => moved.push(done),
            Err(error) => {
                skipped.push(json!({"id":id,"name":picture["name"],"reason":format!("{error:#}")}))
            }
        }
    }
    if pictures.len() > MAX_PICTURES {
        skipped.push(json!({"reason":format!("这一页图片超过 {MAX_PICTURES} 张，其余的用 picture 编号逐个搬运")}));
    }
    Ok(
        json!({"attachment":reference,"pictures":moved,"skipped":skipped,"next":"Call await vision.analyze_images({ artifact_ids: [artifact_id], question }) inside run_js to inspect each picture. A connected plugin may also return a usable src. Preserve the aspect ratio when placing it."}),
    )
}

pub(super) async fn read_docx_pictures(
    state: &AgentServiceState,
    task: &str,
    args: &Value,
    attachment_id: &str,
    input: &FsPath,
    reference: Value,
) -> Result<Value> {
    let root_owned = state.workspace.root().to_path_buf();
    let id_owned = attachment_id.to_owned();
    let doc_name = reference["name"]
        .as_str()
        .unwrap_or("document.docx")
        .to_owned();
    let input_owned = input.to_path_buf();
    let picture_sel = args["picture"].as_str().map(str::to_owned);
    let range_spec = args["range"].as_str().map(str::to_owned);
    let (extracted, total_matched) = tokio::task::spawn_blocking(move || -> Result<_> {
        let (parsed, _) = doc_index::load_or_parse_attachment(&root_owned, &id_owned, &doc_name)?;
        doc_index::extract_docx_pictures(
            &input_owned,
            &parsed,
            picture_sel.as_deref(),
            range_spec.as_deref(),
            MAX_PICTURES,
        )
    })
    .await??;

    let root = state.workspace.root();
    let mut moved = Vec::new();
    let mut skipped = Vec::new();
    for pic in extracted {
        let id = pic.meta.id.clone();
        let outcome = async {
            let (ext, media, data, w, h) = portable_picture(&pic.meta.format, pic.data)?;
            let name = picture_file_name(&id, &pic.meta.name, &ext);
            let context = crate::media::visual_artifacts::VisualContext {
                identity: json!({"task_id": task}),
                ..Default::default()
            };
            let saved = crate::media::visual_artifacts::save(
                root,
                &context,
                json!({
                    "source": "attachment",
                    "converted_from": "docx",
                    "attachment": reference,
                    "picture_id": id,
                    "section_index": pic.meta.section_index,
                }),
                &data,
            )?;
            let remote =
                crate::server::plugin_io::import_picture(state, task, &name, media, &data).await?;
            let mut result = json!({
                "id": id,
                "name": pic.meta.name,
                "alt": pic.meta.alt,
                "section_index": pic.meta.section_index,
                "section_title": pic.meta.section_title,
                "artifact_id": saved["artifact_id"],
                "width_px": w,
                "height_px": h,
                "aspect_ratio": (f64::from(w) / f64::from(h) * 1000.0).round() / 1000.0,
            });
            if let Some(imported) = remote {
                result["remote_path"] = imported["path"].clone();
                result["src"] = imported["src"].clone();
            }
            Ok::<_, anyhow::Error>(result)
        }
        .await;
        match outcome {
            Ok(done) => moved.push(done),
            Err(error) => skipped.push(json!({
                "id": id,
                "name": pic.meta.name,
                "reason": format!("{error:#}")
            })),
        }
    }
    if total_matched > MAX_PICTURES {
        skipped.push(json!({
            "reason": format!("匹配图片共 {total_matched} 张，超过单次上限 {MAX_PICTURES} 张；其余请传 picture 编号（如 \"img13,img14\"）分批提取。")
        }));
    }
    Ok(json!({
        "attachment": reference,
        "mode": "pictures",
        "format": "docx",
        "pictures": moved,
        "skipped": skipped,
        "next": "Call await vision.analyze_images({ artifact_ids: [artifact_id], question }) inside run_js to inspect each picture. A connected plugin may also return a usable src. Preserve the aspect ratio when placing it."
    }))
}
