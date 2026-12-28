#!/usr/bin/env python3
"""
render_14ju_figures.py — 纯工具：直调 QuickAgent 内置 23 套水电十四局参数化 CAD 母版渲染接口
（含 GB/T 14689 图框、标题栏与电建徽标）或裁切项目原生蓝图 PDF 页为高清白底插图（.jpg <=120KB + .dwg），
统一落盘 <RUN_DIR>/figures/ 并生成 manifest.json 供第 1/4 章与 Word 导出无缝嵌入。

严格兼容 Python 3.7+（10.83.252.3 环境）。零文字模板拼装。
"""
from __future__ import annotations

import argparse
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request

DEFAULT_ENDPOINTS = [
    "http://127.0.0.1:9002/agent/cad-templates/render",
    "http://127.0.0.1:19002/agent/cad-templates/render",
]
DEFAULT_WS_ROOT = pathlib.Path("/home/user10/v2-deploy/quickagent-web/isolated/workspace")

KNOWN_CAD_TEMPLATE_IDS = {
    "a3_blank_1to75",
    "a2_blank_1to100",
    "tunnel_arch_support",
    "tunnel_circular_lining",
    "cavern_bench_sequence",
    "vertical_shaft_support",
    "tunnel_blast_design",
    "anchor_bolt_detail",
    "tunnel_steel_arch_pipe_shed",
    "tunnel_rock_slope_portal",
    "cavern_monitoring_layout",
    "tunnel_mep_utilities",
    "cavern_crane_beam_blast",
    "tunnel_longitudinal_profile",
    "grouting_ring_layout",
    "inclined_shaft_raise_bore",
    "tunnel_concrete_lining_stage",
    "site_general_and_gantt",
    "vertical_shaft_blast",
    "cavern_bench_blast",
    "tunnel_plug_blocks",
    "process_flowchart",
    "grouting_pid_diagram",
}


def safe_slug(raw: str) -> str:
    s = re.sub(r"[^\w\u4e00-\u9fff-]+", "_", (raw or "fig").strip()).strip("_")
    return s[:48] or "fig"


def find_workspace_root(explicit: str = "") -> pathlib.Path:
    if explicit:
        return pathlib.Path(explicit)
    env_ws = os.environ.get("QUICKAGENT_WORKSPACE", "").strip()
    if env_ws:
        return pathlib.Path(env_ws)
    return DEFAULT_WS_ROOT


def post_render_cad(payload: dict, endpoints: list) -> dict:
    body = json.dumps(payload, ensure_ascii=False).encode("utf-8")
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    last_err = None
    for url in endpoints:
        req = urllib.request.Request(
            url,
            data=body,
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        try:
            with opener.open(req, timeout=45) as resp:
                data = json.loads(resp.read().decode("utf-8"))
                if data.get("ok"):
                    return data
                last_err = f"{url} returned ok=false: {data}"
        except Exception as exc:
            last_err = f"{url}: {exc}"
    raise RuntimeError(f"CAD template render failed on all endpoints: {last_err}")


def compress_jpg_if_needed(jpg_path: pathlib.Path, max_kb: int = 120) -> None:
    if not jpg_path.is_file() or jpg_path.stat().st_size <= max_kb * 1024:
        return
    try:
        from PIL import Image  # type: ignore

        with Image.open(str(jpg_path)) as im:
            rgb = im.convert("RGB")
            w, h = rgb.size
            max_side = 1100
            if max(w, h) > max_side:
                scale = float(max_side) / float(max(w, h))
                rgb = rgb.resize((max(1, int(w * scale)), max(1, int(h * scale))), Image.LANCZOS)
            for q in (78, 65, 52, 42):
                rgb.save(str(jpg_path), format="JPEG", quality=q, optimize=True)
                if jpg_path.stat().st_size <= max_kb * 1024:
                    break
    except Exception:
        pass


def crop_pdf_page_to_jpg(pdf_path: pathlib.Path, page: int, out_jpg: pathlib.Path, dpi: int = 140) -> None:
    if not pdf_path.is_file():
        raise FileNotFoundError(f"PDF not found: {pdf_path}")
    out_jpg.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as td:
        prefix = pathlib.Path(td) / "crop"
        cmd = [
            "pdftoppm",
            "-jpeg",
            "-jpegopt",
            "quality=78",
            "-r",
            str(dpi),
            "-f",
            str(max(1, int(page))),
            "-l",
            str(max(1, int(page))),
            "-scale-to",
            "1200",
            str(pdf_path),
            str(prefix),
        ]
        res = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=60)
        if res.returncode != 0:
            raise RuntimeError(f"pdftoppm failed: {res.stderr.decode('utf-8', 'ignore')[:240]}")
        matches = sorted(pathlib.Path(td).glob("crop-*.jpg"))
        if not matches:
            raise RuntimeError(f"pdftoppm produced no output for {pdf_path} page {page}")
        shutil.copy2(str(matches[0]), str(out_jpg))
    compress_jpg_if_needed(out_jpg, max_kb=120)


def render_from_spec(spec_path: pathlib.Path, out_dir: pathlib.Path, ws_root: pathlib.Path, endpoints: list) -> dict:
    spec = json.loads(spec_path.read_text(encoding="utf-8"))
    out_dir.mkdir(parents=True, exist_ok=True)
    raw_tid = str(spec.get("task_id") or os.environ.get("QUICKAGENT_TASK_ID") or "").strip()
    real_task_id = raw_tid if re.match(r"^task_[0-9a-fA-F]{16,}$", raw_tid) else ""
    project = str(spec.get("project") or "水利水电工程").strip()
    subproject = str(spec.get("subproject") or "专项施工方案附图").strip()
    date_cn = str(spec.get("date") or "2026年12月").strip()

    items = spec.get("figures") or []
    if not items:
        raise ValueError("figures_request.json 必须包含非空 figures 数组")

    manifest_entries = []
    errors = []
    for idx, it in enumerate(items, 1):
        fig_no = str(it.get("fig_no") or f"图4.1-{idx}").strip()
        caption = str(it.get("caption") or f"工程示意图{idx}").strip()
        slug = safe_slug(it.get("slug") or f"fig_{idx}_{fig_no}")
        source_type = str(it.get("source") or "cad_template").strip().lower()
        jpg_dst = out_dir / f"{slug}.jpg"
        dwg_dst = out_dir / f"{slug}.dwg"

        try:
            if source_type == "cad_template":
                tpl_id = str(it.get("template_id") or it.get("id") or "").strip()
                if tpl_id not in KNOWN_CAD_TEMPLATE_IDS:
                    raise ValueError(f"未知的十四局 CAD 母版 ID：{tpl_id}")
                raw_fields = dict(it.get("fields") or {})
                title1 = str(raw_fields.get("title1") or caption[:9]).strip()
                title2 = str(raw_fields.get("title2") or caption[9:18] or "施工示意图").strip()
                fields = {
                    "project": str(raw_fields.get("project") or project),
                    "subproject": str(raw_fields.get("subproject") or subproject),
                    "contract": str(raw_fields.get("contract") or "专项方案附图"),
                    "phase": str(raw_fields.get("phase") or "报审稿附图"),
                    "title1": title1,
                    "title2": title2,
                    "date": str(raw_fields.get("date") or date_cn),
                    "drawingNo": str(raw_fields.get("drawingNo") or f"FA-{idx:02d}"),
                    "drawer": str(raw_fields.get("drawer") or "水电十四局"),
                }
                if raw_fields.get("scaleLabel"):
                    fields["scaleLabel"] = str(raw_fields["scaleLabel"])
                params = dict(it.get("params") or {})
                payload = {
                    "id": tpl_id,
                    "fields": fields,
                    "params": params,
                }
                if real_task_id:
                    payload["task_id"] = real_task_id
                res = post_render_cad(payload, endpoints)
                jpg_src = ws_root / res["jpg_path"]
                dwg_src = ws_root / res["dwg_path"]
                if not jpg_src.is_file():
                    raise FileNotFoundError(f"Rendered JPG missing at {jpg_src}")
                shutil.copy2(str(jpg_src), str(jpg_dst))
                compress_jpg_if_needed(jpg_dst, max_kb=120)
                dwg_rel = ""
                if dwg_src.is_file():
                    shutil.copy2(str(dwg_src), str(dwg_dst))
                    dwg_rel = f"figures/{dwg_dst.name}"
                manifest_entries.append({
                    "fig_no": fig_no,
                    "caption": caption,
                    "source": "cad_template",
                    "template_id": tpl_id,
                    "jpg_rel": f"figures/{jpg_dst.name}",
                    "jpg_bytes": jpg_dst.stat().st_size,
                    "dwg_rel": dwg_rel,
                    "audit_ok": bool(res.get("audit_ok")),
                    "entities_created": int(res.get("entities_created") or 0),
                    "markdown_embed": f"![{fig_no} {caption}](figures/{jpg_dst.name})",
                })
            elif source_type == "pdf_crop":
                pdf_raw = str(it.get("pdf_path") or "").strip()
                pdf_p = pathlib.Path(pdf_raw)
                if not pdf_p.is_absolute():
                    pdf_p = ws_root / pdf_raw
                page_no = int(it.get("page") or 1)
                dpi = int(it.get("dpi") or 140)
                crop_pdf_page_to_jpg(pdf_p, page_no, jpg_dst, dpi=dpi)
                manifest_entries.append({
                    "fig_no": fig_no,
                    "caption": caption,
                    "source": "pdf_crop",
                    "pdf_path": str(pdf_p),
                    "page": page_no,
                    "jpg_rel": f"figures/{jpg_dst.name}",
                    "jpg_bytes": jpg_dst.stat().st_size,
                    "dwg_rel": "",
                    "audit_ok": True,
                    "markdown_embed": f"![{fig_no} {caption}](figures/{jpg_dst.name})",
                })
            else:
                raise ValueError(f"不支持的 source 类型：{source_type}（仅支持 cad_template 或 pdf_crop）")
        except Exception as exc:
            errors.append({"fig_no": fig_no, "caption": caption, "error": str(exc)})

    manifest = {
        "ok": len(manifest_entries) > 0 and len(errors) == 0,
        "count": len(manifest_entries),
        "error_count": len(errors),
        "figures": manifest_entries,
        "errors": errors,
    }
    manifest_p = out_dir / "manifest.json"
    manifest_p.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    return manifest


def selftest() -> int:
    assert "process_flowchart" in KNOWN_CAD_TEMPLATE_IDS
    assert "cavern_crane_beam_blast" in KNOWN_CAD_TEMPLATE_IDS
    assert safe_slug("图4.1-1 施工工艺流程图!") == "图4_1-1_施工工艺流程图"
    assert len(KNOWN_CAD_TEMPLATE_IDS) == 23
    print("render_14ju_figures.py selftest OK (23 Bureau 14 CAD templates registered)")
    return 0


def main() -> None:
    ap = argparse.ArgumentParser(description="Render Bureau 14 CAD templates or crop blueprint PDF pages into figures/")
    ap.add_argument("--spec", help="figures_request.json 路径")
    ap.add_argument("--out-dir", help="输出目录（通常为 <RUN_DIR>/figures）")
    ap.add_argument("--workspace-root", default="", help="QuickAgent workspace 根目录")
    ap.add_argument("--endpoint", default="", help="可选：覆盖 CAD 模板渲染接口 URL")
    ap.add_argument("--selftest", action="store_true", help="离线自检")
    args = ap.parse_args()

    if args.selftest:
        sys.exit(selftest())
    if not args.spec or not args.out_dir:
        raise SystemExit("ERROR: must pass --spec and --out-dir (or --selftest)")

    endpoints = [args.endpoint] if args.endpoint else list(DEFAULT_ENDPOINTS)
    ws_root = find_workspace_root(args.workspace_root)
    manifest = render_from_spec(pathlib.Path(args.spec), pathlib.Path(args.out_dir), ws_root, endpoints)
    print(json.dumps(manifest, ensure_ascii=False, indent=2))
    if manifest["count"] == 0:
        sys.exit(2)


if __name__ == "__main__":
    main()
