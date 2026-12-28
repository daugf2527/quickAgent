#!/usr/bin/env python3
"""CAD Viewer & Structural Parser local HTTP service for quickAgent bundled plugin `cad-viewer`.

Pure Python standard library implementation (Python 3.8+ compatible, zero pip dependencies, no `cgi`).
Exposes:
  GET  /health
  GET  /
  GET  /api/drawings
  POST /api/drawings                          (multipart/form-data or application/json base64)
  GET  /api/drawings/{id}
  GET  /api/drawings/{id}/svg                 (?theme=dark|light|color|bw)
  GET  /api/drawings/{id}/raster.jpg
  GET  /api/drawings/{id}/export.pdf          (?inline=1 | ?download=1)
  GET  /api/drawings/{id}/source
  POST /api/drawings/{id}/search
  POST /api/drawings/{id}/ocr
  POST /api/drawings/{id}/sync-workspace
  GET  /api/workspace-svg                     (?path=<rel_or_abs>&theme=dark|light)
  GET  /api/workspace-raster.jpg              (?path=<rel_or_abs>)
  GET  /api/workspace-inspect                 (?path=<rel_or_abs>)
  GET  /api/workspace-export.pdf              (?path=<rel_or_abs>)
  GET  /api/workspace-source                  (?path=<rel_or_abs>)
  POST /api/workspace-search
"""

from __future__ import annotations

import base64
import hashlib
from functools import lru_cache
import json
import os
import re
import secrets
import shutil
import signal
import subprocess
import sys
import threading
import time
import urllib.parse
from datetime import datetime, timezone
from email.parser import BytesParser
from email.policy import default as email_default_policy
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

PLUGIN_ROOT = Path(__file__).resolve().parent
PAGE_HTML_PATH = PLUGIN_ROOT / "page" / "index.html"

SAFE_DRAWING_ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_-]{3,63}$")
ALLOWED_UPLOAD_EXTS = {".dwg", ".dxf", ".pdf"}
ALLOWED_CAD_EXTS = {".dwg", ".dxf"}

_RENDER_LOCKS_GUARD = threading.Lock()
_RENDER_LOCKS: dict[str, threading.Lock] = {}


def _now_iso() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def _get_lock(key: str) -> threading.Lock:
    with _RENDER_LOCKS_GUARD:
        lock = _RENDER_LOCKS.get(key)
        if lock is None:
            lock = threading.Lock()
            _RENDER_LOCKS[key] = lock
        return lock


def _get_work_dir() -> Path:
    raw = os.environ.get("CAD_VIEWER_WORK_DIR", "").strip()
    if raw:
        p = Path(raw).expanduser()
    else:
        p = Path("./cad_drawings")
    try:
        p.mkdir(parents=True, exist_ok=True)
        return p.resolve()
    except OSError:
        fallback = Path.home() / ".local" / "share" / "quickagent" / "cad-drawings"
        fallback.mkdir(parents=True, exist_ok=True)
        return fallback.resolve()


def _max_upload_bytes() -> int:
    raw = os.environ.get("CAD_VIEWER_MAX_UPLOAD_MB", "100").strip()
    try:
        mb = max(1, min(500, int(raw)))
    except ValueError:
        mb = 100
    return mb * 1024 * 1024


def _cadpeek_timeout_sec() -> int:
    raw = os.environ.get("CAD_VIEWER_TIMEOUT_SEC", "180").strip()
    try:
        return max(15, min(900, int(raw)))
    except ValueError:
        return 180


def _ocr_timeout_sec() -> int:
    raw = os.environ.get("CAD_VIEWER_OCR_TIMEOUT_SEC", "300").strip()
    try:
        return max(30, min(1800, int(raw)))
    except ValueError:
        return 300


def _is_within_dir(base_dir: Path, target: Path) -> bool:
    try:
        base_str = os.path.realpath(str(base_dir))
        target_str = os.path.realpath(str(target))
        return os.path.commonpath([base_str, target_str]) == base_str
    except ValueError:
        return False


def _validate_drawing_id(drawing_id: str) -> bool:
    if not drawing_id or not SAFE_DRAWING_ID_RE.fullmatch(drawing_id):
        return False
    if ".." in drawing_id or "/" in drawing_id or "\\" in drawing_id or "\x00" in drawing_id:
        return False
    return True


def _sanitize_filename(raw_name: str) -> str:
    name = (raw_name or "").replace("\\", "/").split("/")[-1]
    name = re.sub(r"[\x00-\x1f\x7f<>:\"|?*]", "_", name).strip().strip(".")
    if not name:
        return ""
    if len(name) > 180:
        stem, ext = os.path.splitext(name)
        name = stem[:160] + ext[:20]
    return name


def _has_traversal_syntax(raw_path: str) -> bool:
    low = raw_path.lower()
    if ".." in raw_path or "\\" in raw_path or "%2e" in low or "%5c" in low or "%00" in low:
        return True
    decoded = urllib.parse.unquote(raw_path)
    if ".." in decoded or "\\" in decoded or "\x00" in decoded:
        return True
    return False


def _write_json_atomic(path: Path, data: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f"{path.name}.{secrets.token_hex(4)}.tmp")
    tmp.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8")
    os.replace(str(tmp), str(path))


def _resolve_cadpeek_bin() -> str | None:
    env_bin = (os.environ.get("MAIYULAO_CAD_BIN") or os.environ.get("CADPEEK_BIN") or "").strip()
    if env_bin:
        p = Path(env_bin).expanduser()
        if p.is_file() and os.access(str(p), os.X_OK):
            return str(p)
        found = shutil.which(env_bin)
        if found:
            return found
        return None

    candidates = [
        str(Path.home() / ".local" / "bin" / "maiyulao-cad"),
        str(Path.home() / ".local" / "bin" / "cadpeek-rs"),
        shutil.which("maiyulao-cad") or "",
        shutil.which("cadpeek-rs") or "",
        "/opt/agent-joint-runtime/maiyulao-cad",
        "/opt/agent-joint-runtime/cadpeek-rs",
        "/opt/agent-joint-runtime/bin/cadpeek-rs",
    ]
    for cand in candidates:
        if cand and os.path.isfile(cand) and os.access(cand, os.X_OK):
            return cand
    return None


def _resolve_scan_parser_script() -> Path | None:
    env_script = os.environ.get("SCAN_BLUEPRINT_PARSER_SCRIPT", "").strip()
    if env_script:
        p = Path(env_script).expanduser()
        return p if p.is_file() else None

    candidates = [
        Path("/opt/agent-joint-runtime/scan_blueprint_parser.py"),
        PLUGIN_ROOT.parents[1] / "src" / "server" / "builtin_plugins" / "eng_14ju" / "scan_blueprint_parser.py",
        Path("/home/user10/v2-deploy/agent-v2/scan_blueprint_parser.py"),
    ]
    for cand in candidates:
        if cand.is_file():
            return cand
    return None


def _resolve_worker_python() -> str:
    env_py = os.environ.get("PYTHON_BIN", "").strip()
    for cand in (
        env_py,
        "/opt/agent-joint-runtime/python3",
        "/opt/agent-joint-runtime/bin/python3",
        sys.executable,
        shutil.which("python3") or "",
    ):
        if cand and os.path.isfile(cand) and os.access(cand, os.X_OK):
            return cand
    return sys.executable


def _resolve_sync_input_dir(work_dir: Path) -> Path:
    env_dir = os.environ.get("CAD_SYNC_INPUT_DIR", "").strip()
    if env_dir:
        p = Path(env_dir).expanduser()
    else:
        ws_env = os.environ.get("CAD_WORKSPACE_ROOT", "").strip()
        if ws_env:
            first_ws = ws_env.split(os.pathsep)[0].strip()
            p = Path(first_ws).expanduser() / "input"
        else:
            p = work_dir / "workspace_input"
    p.mkdir(parents=True, exist_ok=True)
    return p.resolve()


def _resolve_workspace_roots(work_dir: Path) -> list[Path]:
    roots: list[Path] = []
    seen: set[str] = set()

    def _add(raw_p: str | Path) -> None:
        if not raw_p:
            return
        try:
            p = Path(raw_p).expanduser()
            if p.is_dir():
                real = os.path.realpath(str(p))
                if real not in seen:
                    seen.add(real)
                    roots.append(Path(real))
        except Exception:
            return

    ws_env = os.environ.get("CAD_WORKSPACE_ROOT", "").strip()
    if ws_env:
        for part in ws_env.split(os.pathsep):
            _add(part.strip())

    sync_env = os.environ.get("CAD_SYNC_INPUT_DIR", "").strip()
    if sync_env:
        _add(sync_env)

    _add("/home/user10/v2-deploy/quickagent-web/isolated/workspace")
    _add(work_dir)
    return roots


def _resolve_safe_workspace_cad_file(raw_path: str, work_dir: Path) -> tuple[Path | None, str]:
    """Resolve and strictly confine a workspace CAD path (.dwg/.dxf) inside allowed roots."""
    cleaned = (raw_path or "").strip()
    if not cleaned:
        return None, "缺少 path 参数"
    if "\x00" in cleaned or "\\" in cleaned:
        return None, "非法路径字符"
    if _has_traversal_syntax(cleaned):
        return None, "路径包含非法越权语法"

    roots = _resolve_workspace_roots(work_dir)
    if not roots:
        return None, "未配置可访问的工作区目录"

    candidate: Path | None = None
    if os.path.isabs(cleaned):
        p = Path(cleaned)
        try:
            real_p = Path(os.path.realpath(str(p)))
        except Exception:
            return None, "无法解析目标路径"
        for root in roots:
            if _is_within_dir(root, real_p):
                candidate = real_p
                break
        if candidate is None:
            return None, "目标路径不在允许的工作区范围内"
    else:
        rel = cleaned.lstrip("/")
        for root in roots:
            p = root / rel
            try:
                real_p = Path(os.path.realpath(str(p)))
            except Exception:
                continue
            if not _is_within_dir(root, real_p):
                continue
            if real_p.is_file():
                candidate = real_p
                break
        if candidate is None:
            # Check if first root resolution escapes or simply doesn't exist
            first_real = Path(os.path.realpath(str(roots[0] / rel)))
            if not _is_within_dir(roots[0], first_real):
                return None, "目标路径超出工作区边界"
            return None, "工作区中未找到指定图纸文件"

    if not candidate.is_file():
        return None, "指定的图纸文件不存在"
    ext = candidate.suffix.lower()
    if ext not in ALLOWED_CAD_EXTS:
        return None, "工作区实时预览仅支持 .dwg 和 .dxf 文件"
    return candidate, ""


def _validate_upload(filename: str, payload: bytes) -> tuple[bool, str, str]:
    clean_name = _sanitize_filename(filename)
    if not clean_name:
        return False, "文件名无效", ""
    ext = Path(clean_name).suffix.lower()
    if ext not in ALLOWED_UPLOAD_EXTS:
        return False, "仅支持上传 .dwg、.dxf 或 .pdf 格式的工程图纸", ""
    if not payload:
        return False, "上传文件内容为空", ""
    max_bytes = _max_upload_bytes()
    if len(payload) > max_bytes:
        return False, f"文件大小超出上限（最大 {max_bytes // (1024 * 1024)} MB）", ""
    if ext == ".pdf" and b"%PDF-" not in payload[:1024]:
        return False, "文件头部缺少 %PDF- 标识，不是有效的 PDF 文件", ""
    return True, "", ext.lstrip(".")


def _parse_multipart_form_data(
    content_type: str, body: bytes
) -> tuple[dict[str, str], dict[str, tuple[str, bytes]]]:
    """Pure stdlib RFC 2046 multipart/form-data parser (no deprecated `cgi` module)."""
    header_blob = f"Content-Type: {content_type}\r\nMIME-Version: 1.0\r\n\r\n".encode("latin-1")
    msg = BytesParser(policy=email_default_policy).parsebytes(header_blob + body)
    if not msg.is_multipart():
        raise ValueError("Invalid multipart/form-data payload")
    fields: dict[str, str] = {}
    files: dict[str, tuple[str, bytes]] = {}
    for part in msg.iter_parts():
        disp = part.get("Content-Disposition", "")
        if not disp:
            continue
        name = part.get_param("name", header="content-disposition")
        if not name:
            continue
        filename = part.get_param("filename", header="content-disposition")
        payload = part.get_payload(decode=True) or b""
        if filename is not None:
            if isinstance(filename, tuple):
                filename = filename[2]
            files[str(name)] = (str(filename), payload)
        else:
            charset = part.get_content_charset() or "utf-8"
            fields[str(name)] = payload.decode(charset, errors="replace").strip()
    return fields, files


def _run_cadpeek(args: list[str], cwd: Path | None = None, timeout: int | None = None) -> tuple[bool, Any, str, int]:
    cadpeek = _resolve_cadpeek_bin()
    if not cadpeek:
        return False, None, "未找到 cadpeek-rs 可执行程序（请检查 CADPEEK_BIN 环境变量）", 127
    cmd = [cadpeek] + args
    t_out = timeout or _cadpeek_timeout_sec()
    try:
        proc = subprocess.run(
            cmd,
            cwd=str(cwd) if cwd else None,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=t_out,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return False, None, f"cadpeek-rs 执行超时（>{t_out}s）", 124
    except Exception as exc:
        return False, None, f"启动 cadpeek-rs 失败: {exc}", 1

    stdout_s = (proc.stdout or "").strip()
    stderr_s = (proc.stderr or "").strip()
    parsed_json: Any = None
    if stdout_s:
        try:
            parsed_json = json.loads(stdout_s)
        except Exception:
            # Try finding last JSON object in stdout if warnings leaked
            idx = stdout_s.find("{")
            if idx >= 0:
                try:
                    parsed_json = json.loads(stdout_s[idx:])
                except Exception:
                    parsed_json = None

    if proc.returncode != 0:
        err_msg = stderr_s or (parsed_json.get("error") if isinstance(parsed_json, dict) else "") or stdout_s
        err_msg = (err_msg or f"cadpeek-rs exited with code {proc.returncode}")[-1200:]
        return False, parsed_json, err_msg, proc.returncode
    return True, parsed_json, stderr_s, 0


def _table_to_rows(tbl: dict[str, Any]) -> list[list[str]]:
    grid = tbl.get("grid")
    if isinstance(grid, list) and grid and all(isinstance(r, list) for r in grid):
        return [[str(c or "").strip() for c in r] for r in grid]
    rows = tbl.get("rows")
    if isinstance(rows, list) and rows and all(isinstance(r, list) for r in rows):
        return [[str(c or "").strip() for c in r] for r in rows]
    cells = tbl.get("cells")
    if isinstance(cells, list) and cells:
        max_r = 0
        max_c = 0
        for c in cells:
            if isinstance(c, dict):
                r0 = int(c.get("r0", c.get("row", 0)) or 0)
                c0 = int(c.get("c0", c.get("col", 0)) or 0)
                max_r = max(max_r, r0)
                max_c = max(max_c, c0)
        mat = [["" for _ in range(max_c + 1)] for _ in range(max_r + 1)]
        for c in cells:
            if isinstance(c, dict):
                r0 = int(c.get("r0", c.get("row", 0)) or 0)
                c0 = int(c.get("c0", c.get("col", 0)) or 0)
                if 0 <= r0 <= max_r and 0 <= c0 <= max_c:
                    mat[r0][c0] = str(c.get("text") or "").strip()
        return mat
    return []


def _pick_field(fields: dict[str, Any], *keys: str) -> str:
    for k in keys:
        if k in fields and fields[k]:
            return str(fields[k]).strip()
    for fk, fv in fields.items():
        if not fv:
            continue
        fks = str(fk).strip().lower()
        for k in keys:
            if k.lower() in fks:
                return str(fv).strip()
    return ""


def _normalize_inspect(raw_payload: Any) -> dict[str, Any]:
    if not isinstance(raw_payload, dict):
        return {
            "title_block": {},
            "design_notes": [],
            "tables": [],
            "dims": [],
            "texts": [],
            "stats": {},
        }
    ins = raw_payload.get("inspect") if isinstance(raw_payload.get("inspect"), dict) else raw_payload

    # 1. Title block
    tb_raw = ins.get("title_block") if isinstance(ins.get("title_block"), dict) else {}
    tb_fields = tb_raw.get("fields") if isinstance(tb_raw.get("fields"), dict) else {}
    frames_obj = ins.get("frames") if isinstance(ins.get("frames"), dict) else {}
    frame_list = frames_obj.get("frames") if isinstance(frames_obj.get("frames"), list) else []

    drawing_no = str(tb_raw.get("drawing_no") or _pick_field(tb_fields, "图号", "图纸编号", "drawing_no", "编号") or "").strip()
    drawing_title = str(tb_raw.get("drawing_title") or _pick_field(tb_fields, "图名", "图纸名称", "drawing_title", "名称") or "").strip()
    if not drawing_no and frame_list:
        for fr in frame_list:
            if isinstance(fr, dict) and fr.get("drawing_no"):
                drawing_no = str(fr["drawing_no"]).strip()
                break
    if not drawing_title and frame_list:
        for fr in frame_list:
            if isinstance(fr, dict) and fr.get("drawing_title"):
                drawing_title = str(fr["drawing_title"]).strip()
                break

    title_block = {
        "drawing_no": drawing_no,
        "drawing_title": drawing_title,
        "project": str(tb_raw.get("project") or _pick_field(tb_fields, "工程名称", "项目名称", "工程", "project") or "").strip(),
        "company": str(tb_raw.get("company") or _pick_field(tb_fields, "设计单位", "单位", "company") or "").strip(),
        "scale": str(tb_raw.get("scale") or _pick_field(tb_fields, "比例", "scale") or "").strip(),
        "date": str(tb_raw.get("date") or _pick_field(tb_fields, "日期", "出图日期", "date") or "").strip(),
        "stage": str(tb_raw.get("stage") or _pick_field(tb_fields, "阶段", "设计阶段", "stage") or "").strip(),
        "designer": _pick_field(tb_fields, "设计", "制图", "designer"),
        "checker": _pick_field(tb_fields, "校核", "校对", "checker"),
        "reviewer": _pick_field(tb_fields, "审查", "审核", "审定", "reviewer"),
        "fields": {str(k): str(v) for k, v in tb_fields.items() if v is not None and str(v).strip()},
        "grid": tb_raw.get("grid") if isinstance(tb_raw.get("grid"), list) else [],
        "raw_rows": [str(r) for r in (tb_raw.get("raw_rows") or []) if str(r).strip()],
    }

    # 2. Design notes
    design_notes: list[dict[str, Any]] = []
    for item in ins.get("design_notes") or []:
        if isinstance(item, str):
            txt = item.strip()
            if txt:
                lines = [ln.strip() for ln in txt.splitlines() if ln.strip()]
                design_notes.append({"header": lines[0] if lines else "设计说明", "text": txt, "lines": lines})
        elif isinstance(item, dict):
            txt = str(item.get("text") or "").strip()
            raw_lines = item.get("lines") if isinstance(item.get("lines"), list) else []
            lines = [str(ln).strip() for ln in raw_lines if str(ln).strip()]
            if not txt and lines:
                txt = "\n".join(lines)
            if not lines and txt:
                lines = [ln.strip() for ln in txt.splitlines() if ln.strip()]
            if txt or lines:
                design_notes.append(
                    {
                        "header": str(item.get("header") or (lines[0] if lines else "设计说明")).strip(),
                        "text": txt,
                        "lines": lines,
                        "bbox": item.get("bbox"),
                    }
                )

    # 3. Tables (native_tables, grid_tables, stitched_tables, ole_tables)
    tables: list[dict[str, Any]] = []
    for src_key, src_label in (
        ("native_tables", "原生表格"),
        ("grid_tables", "网格表格"),
        ("stitched_tables", "拼接表格"),
        ("ole_tables", "OLE 表格"),
    ):
        for idx, tbl in enumerate(ins.get(src_key) or []):
            if not isinstance(tbl, dict):
                continue
            rows = _table_to_rows(tbl)
            if not rows:
                continue
            title = str(tbl.get("title") or tbl.get("table_title") or f"{src_label} #{idx + 1}").strip()
            tables.append(
                {
                    "source": src_key,
                    "source_label": src_label,
                    "title": title,
                    "row_count": len(rows),
                    "col_count": max((len(r) for r in rows), default=0),
                    "rows": rows,
                    "bbox": tbl.get("bbox"),
                }
            )

    # 4. Dimensions
    dims: list[dict[str, Any]] = []
    for d in ins.get("dims") or []:
        if isinstance(d, dict):
            shown = str(d.get("shown") or d.get("text") or d.get("override") or "").strip()
            measured = d.get("measured_cad")
            if not shown and measured is not None:
                shown = str(measured)
            dims.append(
                {
                    "shown": shown,
                    "measured_cad": measured,
                    "override": str(d.get("override") or "").strip(),
                    "layer": str(d.get("layer") or "").strip(),
                    "handle": str(d.get("handle") or "").strip(),
                    "x": d.get("x"),
                    "y": d.get("y"),
                }
            )

    # 5. Texts (full set when --full is enabled)
    texts_out: list[str] = []
    for t in ins.get("texts") or []:
        if isinstance(t, str) and t.strip():
            texts_out.append(t.strip())
        elif isinstance(t, dict):
            tv = str(t.get("text") or t.get("value") or "").strip()
            if tv:
                texts_out.append(tv)

    # 5b. Callout clusters & unit mismatch warning
    callout_clusters: list[dict[str, Any]] = []
    for c in ins.get("callout_clusters") or []:
        if isinstance(c, dict) and str(c.get("text") or "").strip():
            callout_clusters.append(
                {
                    "text": str(c.get("text") or "").strip(),
                    "parts": c.get("parts") or [],
                    "bbox": c.get("bbox"),
                    "layers": c.get("layers") or [],
                    "has_leader_bar": bool(c.get("has_leader_bar")),
                }
            )
    unit_mismatch_warning = ins.get("unit_mismatch_warning")

    # 6. Stats
    probe = ins.get("probe") if isinstance(ins.get("probe"), dict) else {}
    layers_counts = ins.get("layers_counts") if isinstance(ins.get("layers_counts"), dict) else {}
    entity_types = ins.get("entity_types") if isinstance(ins.get("entity_types"), dict) else {}
    bbox_obj = ins.get("bbox") if isinstance(ins.get("bbox"), dict) else None
    layouts = ins.get("layouts") if isinstance(ins.get("layouts"), list) else []

    stats = {
        "active_layout": str(ins.get("active_layout") or "Model"),
        "visible_entities": int(ins.get("visible_entities") or 0),
        "entity_rows_total": int(ins.get("entity_rows_total") or ins.get("visible_entities") or 0),
        "entity_types": entity_types,
        "layers_counts": layers_counts,
        "layer_count": len(layers_counts),
        "layouts": layouts,
        "frame_count": int(frames_obj.get("frame_count") or len(frame_list) or 0),
        "version_code": str(probe.get("version_code") or ""),
        "tianzheng_suspected": bool(probe.get("tianzheng_suspected")),
        "bbox": bbox_obj,
        "needs_oda_fallback": bool(ins.get("needs_oda_fallback")),
        "oda_fallback_reason": ins.get("oda_fallback_reason"),
        "missing_shx_fonts": ins.get("missing_shx_fonts") or [],
        "unit_mismatch_warning": unit_mismatch_warning,
        "callout_cluster_count": len(callout_clusters),
        "text_count": int(ins.get("texts_total") or len(texts_out)),
        "dim_count": int(ins.get("dims_total") or len(dims)),
        "table_count": len(tables),
        "note_count": len(design_notes),
    }

    return {
        "title_block": title_block,
        "design_notes": design_notes,
        "tables": tables,
        "dims": dims,
        "texts": texts_out,
        "callout_clusters": callout_clusters,
        "unit_mismatch_warning": unit_mismatch_warning,
        "stats": stats,
    }


def _probe_pdf_info(pdf_path: Path) -> dict[str, Any]:
    """Lightweight stdlib + optional poppler (pdfinfo/pdftotext) inspection of an uploaded PDF."""
    page_count = 0
    pages_summary: list[dict[str, Any]] = []
    text_chars = 0
    native_preview = ""

    pdfinfo_bin = shutil.which("pdfinfo")
    if pdfinfo_bin:
        try:
            proc = subprocess.run(
                [pdfinfo_bin, str(pdf_path)],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                encoding="utf-8",
                errors="replace",
                timeout=15,
                check=False,
            )
            if proc.returncode == 0:
                m_pages = re.search(r"^Pages:\s*(\d+)", proc.stdout, re.MULTILINE)
                if m_pages:
                    page_count = int(m_pages.group(1))
        except Exception:
            pass

    if page_count <= 0:
        try:
            raw = pdf_path.read_bytes()
            page_count = max(1, len(re.findall(rb"/Type\s*/Page\b(?!s)", raw)))
        except Exception:
            page_count = 1

    pdftotext_bin = shutil.which("pdftotext")
    if pdftotext_bin:
        try:
            proc = subprocess.run(
                [pdftotext_bin, "-f", "1", "-l", str(min(page_count, 3)), str(pdf_path), "-"],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                encoding="utf-8",
                errors="replace",
                timeout=20,
                check=False,
            )
            if proc.returncode == 0:
                txt = (proc.stdout or "").strip()
                non_ws = re.sub(r"\s+", "", txt)
                text_chars = len(non_ws)
                native_preview = txt[:3000]
        except Exception:
            pass

    avg_chars = round(text_chars / max(1, min(page_count, 3)), 1)
    classification = "native_text" if avg_chars >= 80 else ("low_text_mixed" if avg_chars >= 20 else "scanned_or_vector")
    return {
        "page_count": page_count,
        "sampled_text_chars": text_chars,
        "avg_chars_per_page": avg_chars,
        "classification": classification,
        "is_scanned_likely": classification != "native_text",
        "native_text_preview": native_preview,
        "pages_summary": pages_summary,
    }


def _normalize_svg_theme(raw_theme: str) -> tuple[str, str]:
    """Return (cache_key, cadpeek_theme_flag)."""
    t = (raw_theme or "dark").strip().lower()
    if t in ("light", "white", "print", "color"):
        return "light", "color"
    if t == "bw":
        return "bw", "bw"
    return "dark", "dark"


def _ensure_svg(src_path: Path, cache_dir: Path, raw_theme: str) -> tuple[bool, Path | None, dict[str, Any] | None, str]:
    cache_key, cadpeek_theme = _normalize_svg_theme(raw_theme)
    svg_path = cache_dir / f"preview_{cache_key}.svg"
    meta_path = cache_dir / f"svg_{cache_key}_meta.json"
    lock = _get_lock(f"svg:{svg_path}")
    with lock:
        if svg_path.is_file() and svg_path.stat().st_size > 0:
            meta = None
            if meta_path.is_file():
                try:
                    meta = json.loads(meta_path.read_text(encoding="utf-8"))
                except Exception:
                    meta = None
            return True, svg_path, meta, ""

        cache_dir.mkdir(parents=True, exist_ok=True)
        tmp_svg = cache_dir / f"preview_{cache_key}.{secrets.token_hex(4)}.svg"
        ok, data, err, rc = _run_cadpeek(
            ["svg", str(src_path), "-o", str(tmp_svg), "--theme", cadpeek_theme, "--json"],
            cwd=cache_dir,
        )
        # Compatibility fallback if a mock/custom cadpeek-rs expects `--theme light` instead of `--theme color`
        if not ok and cache_key == "light" and rc == 2:
            ok, data, err, rc = _run_cadpeek(
                ["svg", str(src_path), "-o", str(tmp_svg), "--theme", "light", "--json"],
                cwd=cache_dir,
            )
        if not ok or not tmp_svg.is_file() or tmp_svg.stat().st_size == 0:
            return False, None, None, err or "SVG 渲染未生成有效文件"

        os.replace(str(tmp_svg), str(svg_path))
        meta = data if isinstance(data, dict) else {"ok": True, "out_path": str(svg_path)}
        _write_json_atomic(meta_path, meta)
        return True, svg_path, meta, ""


def _ensure_raster(src_path: Path, cache_dir: Path, file_type: str) -> tuple[bool, Path | None, str]:
    jpg_path = cache_dir / "raster.jpg"
    lock = _get_lock(f"raster:{jpg_path}")
    with lock:
        if jpg_path.is_file() and jpg_path.stat().st_size > 0:
            return True, jpg_path, ""
        cache_dir.mkdir(parents=True, exist_ok=True)
        if file_type == "pdf":
            pdftoppm_bin = shutil.which("pdftoppm")
            if not pdftoppm_bin:
                return False, None, "系统未安装 pdftoppm，无法生成 PDF 光栅预览"
            prefix = cache_dir / f"raster_{secrets.token_hex(4)}"
            try:
                proc = subprocess.run(
                    [pdftoppm_bin, "-jpeg", "-r", "150", "-f", "1", "-l", "1", "-singlefile", str(src_path), str(prefix)],
                    stdin=subprocess.DEVNULL,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    timeout=60,
                    check=False,
                )
            except Exception as exc:
                return False, None, f"pdftoppm 执行失败: {exc}"
            gen = Path(f"{prefix}.jpg")
            if proc.returncode != 0 or not gen.is_file():
                return False, None, "PDF 光栅化失败"
            os.replace(str(gen), str(jpg_path))
            return True, jpg_path, ""

        tmp_jpg = cache_dir / f"raster.{secrets.token_hex(4)}.jpg"
        ok, _data, err, _rc = _run_cadpeek(
            ["crop", str(src_path), "-o", str(tmp_jpg), "--max-px", "1600", "--json"],
            cwd=cache_dir,
        )
        if not ok or not tmp_jpg.is_file() or tmp_jpg.stat().st_size == 0:
            return False, None, err or "光栅预览生成失败"
        os.replace(str(tmp_jpg), str(jpg_path))
        return True, jpg_path, ""


def _ensure_export_pdf(src_path: Path, cache_dir: Path, file_type: str) -> tuple[bool, Path | None, str]:
    if file_type == "pdf":
        return (True, src_path, "") if src_path.is_file() else (False, None, "原始 PDF 不存在")

    pdf_path = cache_dir / "export.pdf"
    lock = _get_lock(f"pdf:{pdf_path}")
    with lock:
        if pdf_path.is_file() and pdf_path.stat().st_size > 0:
            return True, pdf_path, ""
        cache_dir.mkdir(parents=True, exist_ok=True)
        tmp_pdf = cache_dir / f"export.{secrets.token_hex(4)}.pdf"
        ok, _data, err, _rc = _run_cadpeek(
            ["pdf", str(src_path), "-o", str(tmp_pdf), "--json"],
            cwd=cache_dir,
        )
        if not ok or not tmp_pdf.is_file() or tmp_pdf.stat().st_size == 0:
            return False, None, err or "矢量 PDF 导出失败"
        os.replace(str(tmp_pdf), str(pdf_path))
        return True, pdf_path, ""


def _ensure_inspect(src_path: Path, cache_dir: Path) -> tuple[bool, dict[str, Any], str]:
    norm_path = cache_dir / "inspect_norm.json"
    raw_path = cache_dir / "inspect_raw.json"
    lock = _get_lock(f"inspect:{norm_path}")
    with lock:
        if norm_path.is_file() and raw_path.is_file():
            try:
                raw_cached = json.loads(raw_path.read_text(encoding="utf-8"))
                raw_ins = raw_cached.get("inspect") if isinstance(raw_cached.get("inspect"), dict) else raw_cached
                if isinstance(raw_ins, dict) and raw_ins.get("summary_mode") is False:
                    return True, json.loads(norm_path.read_text(encoding="utf-8")), ""
            except Exception:
                pass
        cache_dir.mkdir(parents=True, exist_ok=True)
        ok, data, err, _rc = _run_cadpeek(["inspect", str(src_path), "--full", "--json"], cwd=cache_dir)
        if not ok or not isinstance(data, dict):
            return False, _normalize_inspect({}), err or "cadpeek-rs inspect 解析失败"
        _write_json_atomic(raw_path, data)
        norm = _normalize_inspect(data)
        _write_json_atomic(norm_path, norm)
        return True, norm, ""


def _workspace_cache_dir(work_dir: Path, target_file: Path) -> Path:
    st = target_file.stat()
    sig = f"{os.path.realpath(str(target_file))}|{st.st_size}|{st.st_mtime_ns}"
    key = hashlib.sha256(sig.encode("utf-8")).hexdigest()[:24]
    cdir = work_dir / "_workspace_cache" / key
    cdir.mkdir(parents=True, exist_ok=True)
    return cdir


def _build_drawing_ledger_markdown(meta: dict[str, Any]) -> str:
    inspect = meta.get("inspect") or {}
    tb = inspect.get("title_block") or {}
    stats = inspect.get("stats") or {}
    notes = inspect.get("design_notes") or []
    tables = inspect.get("tables") or []
    dims = inspect.get("dims") or []
    ocr = meta.get("ocr_result") or {}

    lines: list[str] = [
        f"# CAD 图纸结构化解析台账：{meta.get('filename', '')}",
        "",
        "## 1. 图纸基本信息",
        f"- **图纸 ID**：`{meta.get('id', '')}`",
        f"- **原始文件名**：`{meta.get('filename', '')}`",
        f"- **图纸格式**：`{str(meta.get('file_type', '')).upper()}`",
        f"- **文件大小**：{meta.get('size_bytes', 0)} bytes",
        f"- **上传时间**：{meta.get('uploaded_at', '')}",
        f"- **同步时间**：{_now_iso()}",
        "",
        "## 2. 图签与工程概况",
    ]
    tb_pairs = [
        ("图号", tb.get("drawing_no")),
        ("图名", tb.get("drawing_title")),
        ("工程/项目", tb.get("project")),
        ("设计阶段", tb.get("stage")),
        ("比例", tb.get("scale")),
        ("设计单位", tb.get("company")),
        ("设计", tb.get("designer")),
        ("校核", tb.get("checker")),
        ("审查", tb.get("reviewer")),
        ("日期", tb.get("date")),
        ("CAD 版本", stats.get("version_code")),
        ("当前布局", stats.get("active_layout")),
        ("可见实体数", stats.get("visible_entities")),
        ("图层数量", stats.get("layer_count")),
        ("识别图幅数", stats.get("frame_count")),
    ]
    has_tb = False
    for label, val in tb_pairs:
        if val not in (None, "", 0):
            lines.append(f"- **{label}**：{val}")
            has_tb = True
    if not has_tb:
        lines.append("- （未识别到标准图签字段）")

    if stats.get("needs_oda_fallback"):
        lines.append(f"- **兼容提示**：检测到 3D/专有实体（{stats.get('oda_fallback_reason') or '建议人工复核'}）")
    umw = stats.get("unit_mismatch_warning") or inspect.get("unit_mismatch_warning")
    if isinstance(umw, dict) and umw.get("message"):
        lines.append(f"- **单位制告警**：{umw['message']}")

    if meta.get("pdf_info"):
        pi = meta["pdf_info"]
        lines.extend(
            [
                f"- **PDF 页数**：{pi.get('page_count', 0)}",
                f"- **PDF 类型判定**：{pi.get('classification', '')}（均值 {pi.get('avg_chars_per_page', 0)} 字/页）",
            ]
        )

    lines.extend(["", "## 3. 设计说明"])
    if notes:
        for idx, n in enumerate(notes, 1):
            hdr = str(n.get("header") or f"说明 {idx}").strip()
            txt = str(n.get("text") or "").strip()
            lines.append(f"### 3.{idx} {hdr}")
            lines.append(txt or "（无正文）")
            lines.append("")
    else:
        lines.append("（未提取到设计说明条文）")
        lines.append("")

    lines.append("## 4. 提取表格与工程量明细")
    if tables:
        for idx, tbl in enumerate(tables, 1):
            lines.append(f"### 4.{idx} {tbl.get('title') or f'表格 {idx}'}")
            rows = tbl.get("rows") or []
            if rows:
                col_n = max(len(r) for r in rows)
                header = [(rows[0][c] if c < len(rows[0]) else "") for c in range(col_n)]
                lines.append("| " + " | ".join(h.replace("|", "\\|") or " " for h in header) + " |")
                lines.append("| " + " | ".join("---" for _ in range(col_n)) + " |")
                for r in rows[1:80]:
                    cells = [(r[c] if c < len(r) else "").replace("|", "\\|").replace("\n", " ") for c in range(col_n)]
                    lines.append("| " + " | ".join(cells) + " |")
            lines.append("")
    else:
        lines.append("（未提取到结构化表格）")
        lines.append("")

    if dims:
        lines.extend(["## 5. 关键尺寸标注（前 50 项）", "| 标注值 | 测量值 | 图层 | CAD 坐标 (X, Y) |", "| --- | --- | --- | --- |"])
        for d in dims[:50]:
            shown = str(d.get("shown") or "").replace("|", "\\|")
            meas = "" if d.get("measured_cad") is None else str(d.get("measured_cad"))
            layer = str(d.get("layer") or "").replace("|", "\\|")
            coord = f"({d.get('x', '')}, {d.get('y', '')})"
            lines.append(f"| {shown} | {meas} | {layer} | {coord} |")
        lines.append("")

    if isinstance(ocr, dict) and ocr.get("processed_pages"):
        lines.extend(["## 6. 扫描蓝图 AI/OCR 识别摘要", ""])
        for pr in ocr["processed_pages"]:
            md = str(pr.get("markdown") or "").strip()
            if md:
                lines.append(md)
                lines.append("")

    return "\n".join(lines).strip() + "\n"


def _safe_non_overwrite_path(dest_dir: Path, filename: str) -> Path:
    """Return a target path in dest_dir that never overwrites an existing file."""
    clean = _sanitize_filename(filename) or "drawing"
    cand = dest_dir / clean
    if not cand.exists():
        return cand
    stem = Path(clean).stem
    ext = Path(clean).suffix
    stamp = datetime.now(timezone.utc).strftime("%Y%m%d_%H%M%S")
    cand2 = dest_dir / f"{stem}_{stamp}{ext}"
    if not cand2.exists():
        return cand2
    return dest_dir / f"{stem}_{stamp}_{secrets.token_hex(3)}{ext}"


def _merge_ocr_into_inspect(meta: dict[str, Any], ocr_result: dict[str, Any]) -> dict[str, Any]:
    """Project scan_blueprint_parser.py output into the standard inspect schema for unified UI rendering."""
    pages = ocr_result.get("processed_pages") or []
    tb = {
        "drawing_no": "",
        "drawing_title": "",
        "project": "",
        "company": "",
        "scale": "",
        "date": "",
        "stage": "",
        "designer": "",
        "checker": "",
        "reviewer": "",
        "fields": {},
        "raw_rows": [],
    }
    design_notes: list[dict[str, Any]] = []
    tables: list[dict[str, Any]] = []
    cavern_dims_list: list[dict[str, Any]] = []
    support_params_all: list[dict[str, Any]] = []
    texts_out: list[str] = []

    for pr in pages:
        pno = pr.get("page", 1)
        parsed = pr.get("parsed") or {}
        if not tb["drawing_no"] and parsed.get("drawing_no"):
            tb["drawing_no"] = str(parsed["drawing_no"]).strip()
        if not tb["drawing_title"] and parsed.get("drawing_title"):
            tb["drawing_title"] = str(parsed["drawing_title"]).strip()
        if not tb["stage"] and parsed.get("design_stage"):
            tb["stage"] = str(parsed["design_stage"]).strip()
        if not tb["scale"] and parsed.get("scale"):
            tb["scale"] = str(parsed["scale"]).strip()

        notes = parsed.get("technical_notes") or []
        if notes:
            clean_notes = [str(n).strip() for n in notes if str(n).strip()]
            if clean_notes:
                design_notes.append(
                    {
                        "header": f"第 {pno} 页设计技术说明",
                        "text": "\n".join(clean_notes),
                        "lines": clean_notes,
                    }
                )

        cav = parsed.get("cavern_dimensions") or {}
        if isinstance(cav, dict) and any(str(v or "").strip() for v in cav.values()):
            cavern_dims_list.append({"page": pno, **cav})

        sp_list = parsed.get("support_params") or []
        if sp_list:
            rows = [["断面/部位", "围岩类别", "锚杆/锚索", "喷砼/钢筋网", "钢支撑", "灌浆/排水"]]
            for sp in sp_list:
                if isinstance(sp, dict):
                    support_params_all.append({"page": pno, **sp})
                    rows.append(
                        [
                            str(sp.get("section_name") or ""),
                            str(sp.get("rock_class") or ""),
                            str(sp.get("bolt_spec") or ""),
                            str(sp.get("shotcrete_spec") or ""),
                            str(sp.get("steel_arch_spec") or ""),
                            str(sp.get("grouting_or_drainage") or ""),
                        ]
                    )
            if len(rows) > 1:
                tables.append(
                    {
                        "source": "ocr_support",
                        "source_label": "AI 识别支护参数",
                        "title": f"第 {pno} 页支护参数表",
                        "row_count": len(rows),
                        "col_count": 6,
                        "rows": rows,
                    }
                )

        qty_list = parsed.get("quantities_table") or []
        if qty_list:
            rows = [["表名", "项目", "规格", "单位", "数量", "备注"]]
            for q in qty_list:
                if isinstance(q, dict):
                    rows.append(
                        [
                            str(q.get("table_title") or ""),
                            str(q.get("item") or ""),
                            str(q.get("spec") or ""),
                            str(q.get("unit") or ""),
                            str(q.get("quantity") or ""),
                            str(q.get("remark") or ""),
                        ]
                    )
            if len(rows) > 1:
                tables.append(
                    {
                        "source": "ocr_quantities",
                        "source_label": "AI 识别工程量",
                        "title": f"第 {pno} 页工程量/坐标表",
                        "row_count": len(rows),
                        "col_count": 6,
                        "rows": rows,
                    }
                )

        raw_txt = str(parsed.get("raw_text") or "").strip()
        if raw_txt:
            texts_out.append(f"[第 {pno} 页] {raw_txt}")

    if tb["drawing_no"]:
        tb["fields"]["图号"] = tb["drawing_no"]
    if tb["drawing_title"]:
        tb["fields"]["图名"] = tb["drawing_title"]
    if tb["stage"]:
        tb["fields"]["设计阶段"] = tb["stage"]
    if tb["scale"]:
        tb["fields"]["比例"] = tb["scale"]

    pdf_info = meta.get("pdf_info") or {}
    return {
        "title_block": tb,
        "design_notes": design_notes,
        "tables": tables,
        "dims": [],
        "texts": texts_out,
        "cavern_dimensions": cavern_dims_list,
        "support_params": support_params_all,
        "stats": {
            "active_layout": f"PDF ({pdf_info.get('page_count', len(pages))} 页)",
            "visible_entities": 0,
            "entity_rows_total": 0,
            "entity_types": {},
            "layers_counts": {},
            "layer_count": 0,
            "layouts": [],
            "frame_count": int(ocr_result.get("total_pages") or pdf_info.get("page_count") or len(pages)),
            "version_code": "PDF",
            "text_count": len(texts_out),
            "dim_count": len(cavern_dims_list),
            "table_count": len(tables),
            "note_count": len(design_notes),
        },
    }


def _load_drawing_record(work_dir: Path, drawing_id: str) -> tuple[Path, dict[str, Any]] | None:
    if not _validate_drawing_id(drawing_id):
        return None
    ddir = work_dir / drawing_id
    if not _is_within_dir(work_dir, ddir) or not ddir.is_dir():
        return None
    meta_path = ddir / "meta.json"
    if not meta_path.is_file():
        return None
    try:
        return ddir, json.loads(meta_path.read_text(encoding="utf-8"))
    except Exception:
        return None


def _summarize_drawing(meta: dict[str, Any]) -> dict[str, Any]:
    inspect = meta.get("inspect") or {}
    tb = inspect.get("title_block") or {}
    stats = inspect.get("stats") or {}
    pdf_info = meta.get("pdf_info") or {}
    return {
        "id": meta.get("id", ""),
        "filename": meta.get("filename", ""),
        "file_type": meta.get("file_type", ""),
        "size_bytes": meta.get("size_bytes", 0),
        "uploaded_at": meta.get("uploaded_at", ""),
        "preview_mode": meta.get("preview_mode", ""),
        "title_summary": {
            "drawing_no": tb.get("drawing_no") or "",
            "drawing_title": tb.get("drawing_title") or "",
            "project": tb.get("project") or "",
            "scale": tb.get("scale") or "",
        },
        "stats_summary": {
            "visible_entities": stats.get("visible_entities", 0),
            "layer_count": stats.get("layer_count", 0),
            "table_count": stats.get("table_count", 0),
            "note_count": stats.get("note_count", 0),
            "page_count": pdf_info.get("page_count", 0) if meta.get("file_type") == "pdf" else stats.get("frame_count", 0),
        },
        "synced_to_workspace": bool(meta.get("synced_to_workspace")),
        "synced_at": meta.get("synced_at") or "",
        "ocr_status": meta.get("ocr_status") or ("idle" if meta.get("file_type") == "pdf" else "n/a"),
    }


@lru_cache(maxsize=256)
def _source_digest(path: Path, mtime_ns: int, size: int) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _list_drawings(work_dir: Path) -> list[dict[str, Any]]:
    items: list[dict[str, Any]] = []
    if not work_dir.is_dir():
        return items
    for entry in work_dir.iterdir():
        if not entry.is_dir() or entry.name.startswith("_") or not _validate_drawing_id(entry.name):
            continue
        meta_path = entry / "meta.json"
        if not meta_path.is_file():
            continue
        try:
            meta = json.loads(meta_path.read_text(encoding="utf-8"))
        except Exception:
            continue
        summary = _summarize_drawing(meta)
        if meta.get("file_type") in ("dwg", "dxf"):
            source = entry / ("source." + meta["file_type"])
            try:
                if source.is_file() and _is_within_dir(work_dir, source):
                    stat = source.stat()
                    summary["source_sha256"] = meta.get("source_sha256") or _source_digest(
                        source, stat.st_mtime_ns, stat.st_size
                    )
            except OSError:
                pass
        items.append(summary)
    items.sort(key=lambda x: x.get("uploaded_at") or "", reverse=True)
    return items


def _source_content_type(file_type: str) -> str:
    if file_type == "pdf":
        return "application/pdf"
    if file_type == "dxf":
        return "image/vnd.dxf"
    return "application/acad"


def _search_pdf_text(drawing_dir: Path, meta: dict[str, Any], query: str, use_regex: bool, limit: int) -> dict[str, Any]:
    """Search extracted OCR / native text of a PDF drawing."""
    corpus: list[tuple[str, str]] = []
    ocr = meta.get("ocr_result") or {}
    for pr in ocr.get("processed_pages") or []:
        pno = pr.get("page", 1)
        md = str(pr.get("markdown") or "")
        for line in md.splitlines():
            s = line.strip()
            if s:
                corpus.append((f"OCR-P{pno}", s))
    if not corpus:
        src = drawing_dir / str(meta.get("stored_filename") or "")
        pdftotext_bin = shutil.which("pdftotext")
        if pdftotext_bin and src.is_file():
            try:
                proc = subprocess.run(
                    [pdftotext_bin, str(src), "-"],
                    stdin=subprocess.DEVNULL,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    text=True,
                    encoding="utf-8",
                    errors="replace",
                    timeout=20,
                    check=False,
                )
                if proc.returncode == 0:
                    for idx, line in enumerate((proc.stdout or "").splitlines(), 1):
                        s = line.strip()
                        if s:
                            corpus.append((f"PDF-L{idx}", s))
            except Exception:
                pass
        else:
            prev = str((meta.get("pdf_info") or {}).get("native_text_preview") or "")
            for idx, line in enumerate(prev.splitlines(), 1):
                s = line.strip()
                if s:
                    corpus.append((f"PDF-L{idx}", s))

    hits: list[dict[str, Any]] = []
    if use_regex:
        try:
            pat = re.compile(query, re.IGNORECASE)
        except re.error as exc:
            return {"ok": False, "error": f"无效的正则表达式: {exc}", "hits": [], "hit_count": 0}
        for src_tag, line in corpus:
            if pat.search(line):
                hits.append({"source": src_tag, "text": line[:300], "x": None, "y": None, "layer": "PDF"})
    else:
        q_low = query.lower()
        for src_tag, line in corpus:
            if q_low in line.lower():
                hits.append({"source": src_tag, "text": line[:300], "x": None, "y": None, "layer": "PDF"})

    total = len(hits)
    limited = hits[:limit]
    return {
        "ok": True,
        "drawing_id": meta.get("id", ""),
        "query": query,
        "active_layout": "PDF",
        "hit_count": total,
        "returned_hits": len(limited),
        "truncated": total > limit,
        "hits": limited,
    }


def _process_uploaded_drawing(
    drawing_id: str,
    drawing_dir: Path,
    src_path: Path,
    clean_name: str,
    file_type: str,
    size_bytes: int,
) -> dict[str, Any]:
    uploaded_at = _now_iso()
    warnings: list[str] = []
    inspect_norm: dict[str, Any] = _normalize_inspect({})
    preview_mode = "pdf" if file_type == "pdf" else "svg"
    svg_dark_ready = False
    svg_light_ready = False
    raster_ready = False
    svg_bbox = None
    svg_dims = None
    pdf_info: dict[str, Any] | None = None

    if file_type in ("dwg", "dxf"):
        ok_ins, inspect_norm, err_ins = _ensure_inspect(src_path, drawing_dir)
        if not ok_ins and err_ins:
            warnings.append(f"结构化解析降级：{err_ins}")

        ok_dark, _p_dark, meta_dark, err_dark = _ensure_svg(src_path, drawing_dir, "dark")
        if ok_dark:
            svg_dark_ready = True
            if isinstance(meta_dark, dict):
                svg_bbox = meta_dark.get("bbox")
                if meta_dark.get("width") and meta_dark.get("height"):
                    svg_dims = {"width": meta_dark["width"], "height": meta_dark["height"]}
        else:
            warnings.append(f"深色 SVG 渲染失败：{err_dark}")

        ok_light, _p_light, meta_light, err_light = _ensure_svg(src_path, drawing_dir, "light")
        if ok_light:
            svg_light_ready = True
            if svg_bbox is None and isinstance(meta_light, dict):
                svg_bbox = meta_light.get("bbox")
                if meta_light.get("width") and meta_light.get("height"):
                    svg_dims = {"width": meta_light["width"], "height": meta_light["height"]}
        else:
            warnings.append(f"浅色 SVG 渲染失败：{err_light}")

        if not svg_dark_ready and not svg_light_ready:
            ok_ras, _p_ras, err_ras = _ensure_raster(src_path, drawing_dir, file_type)
            if ok_ras:
                raster_ready = True
                preview_mode = "raster"
            else:
                preview_mode = "unavailable"
                warnings.append(f"光栅降级预览失败：{err_ras}")
    else:
        pdf_info = _probe_pdf_info(src_path)
        preview_mode = "pdf"
        inspect_norm["stats"] = {
            "active_layout": f"PDF ({pdf_info.get('page_count', 1)} 页)",
            "visible_entities": 0,
            "entity_rows_total": 0,
            "entity_types": {},
            "layers_counts": {},
            "layer_count": 0,
            "layouts": [],
            "frame_count": pdf_info.get("page_count", 1),
            "version_code": "PDF",
            "text_count": pdf_info.get("sampled_text_chars", 0),
            "dim_count": 0,
            "table_count": 0,
            "note_count": 0,
        }
        if pdf_info.get("native_text_preview"):
            inspect_norm["texts"] = [
                ln.strip() for ln in str(pdf_info["native_text_preview"]).splitlines() if ln.strip()
            ][:100]

    meta: dict[str, Any] = {
        "id": drawing_id,
        "filename": clean_name,
        "stored_filename": src_path.name,
        "source_sha256": _source_digest(src_path, src_path.stat().st_mtime_ns, size_bytes),
        "file_type": file_type,
        "size_bytes": size_bytes,
        "uploaded_at": uploaded_at,
        "preview_mode": preview_mode,
        "svg_dark_ready": svg_dark_ready,
        "svg_light_ready": svg_light_ready,
        "raster_ready": raster_ready,
        "svg_bbox": svg_bbox,
        "svg_dims": svg_dims,
        "pdf_info": pdf_info,
        "ocr_status": "idle" if file_type == "pdf" else "n/a",
        "ocr_result": None,
        "inspect": inspect_norm,
        "warnings": warnings,
        "synced_to_workspace": False,
        "synced_at": "",
        "synced_files": None,
    }
    _write_json_atomic(drawing_dir / "meta.json", meta)
    return meta


class CadViewerHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, format: str, *args: Any) -> None:
        return

    def _send_json(self, status: int, payload: Any, head_only: bool = False) -> None:
        raw = json.dumps(payload, ensure_ascii=False).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(raw)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        if not head_only:
            self.wfile.write(raw)

    def _send_bytes(
        self,
        status: int,
        content_type: str,
        payload: bytes,
        extra_headers: dict[str, str] | None = None,
        head_only: bool = False,
    ) -> None:
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(payload)))
        self.send_header("Cache-Control", "no-store")
        if extra_headers:
            for k, v in extra_headers.items():
                self.send_header(k, v)
        self.end_headers()
        if not head_only and payload:
            self.wfile.write(payload)

    def _read_body(self) -> tuple[bytes | None, str]:
        max_body = _max_upload_bytes() + 12 * 1024 * 1024
        if self.headers.get("Transfer-Encoding", "").lower() == "chunked":
            chunks: list[bytes] = []
            total = 0
            while True:
                line = self.rfile.readline(64)
                if not line:
                    break
                size_str = line.split(b";", 1)[0].strip()
                try:
                    size = int(size_str, 16)
                except ValueError:
                    return None, "无效的 chunked 请求体"
                if size == 0:
                    self.rfile.readline(64)
                    break
                total += size
                if total > max_body:
                    return None, "请求体超出允许上限"
                chunks.append(self.rfile.read(size))
                self.rfile.read(2)
            return b"".join(chunks), ""

        length_hdr = self.headers.get("Content-Length")
        if not length_hdr:
            return b"", ""
        try:
            length = int(length_hdr)
        except ValueError:
            return None, "无效的 Content-Length"
        if length < 0 or length > max_body:
            return None, "请求体大小超出允许上限"
        return self.rfile.read(length), ""

    def do_HEAD(self) -> None:
        self._handle_get_or_head(head_only=True)

    def do_GET(self) -> None:
        self._handle_get_or_head(head_only=False)

    def _handle_get_or_head(self, head_only: bool) -> None:
        parsed = urllib.parse.urlsplit(self.path)
        raw_path = parsed.path
        if _has_traversal_syntax(raw_path):
            self._send_json(HTTPStatus.BAD_REQUEST, {"error": "非法路径请求"}, head_only=head_only)
            return

        path = urllib.parse.unquote(raw_path)
        query = urllib.parse.parse_qs(parsed.query)
        work_dir = _get_work_dir()

        if path in ("/health", "/api/health"):
            cadpeek = _resolve_cadpeek_bin()
            scan_script = _resolve_scan_parser_script()
            drawings = _list_drawings(work_dir)
            payload = {
                "ok": True,
                "service": "cad-viewer",
                "version": "1.0.0",
                "cadpeek_available": cadpeek is not None,
                "cadpeek_bin": cadpeek,
                "scan_parser_available": scan_script is not None,
                "ocr_api_url_configured": bool(os.environ.get("OCR_API_URL", "").strip()),
                "work_dir": str(work_dir),
                "sync_input_dir": str(_resolve_sync_input_dir(work_dir)),
                "workspace_roots_count": len(_resolve_workspace_roots(work_dir)),
                "drawing_count": len(drawings),
            }
            self._send_json(HTTPStatus.OK, payload, head_only=head_only)
            return

        if path in ("/", "/index.html"):
            if PAGE_HTML_PATH.is_file():
                self._send_bytes(
                    HTTPStatus.OK,
                    "text/html; charset=utf-8",
                    PAGE_HTML_PATH.read_bytes(),
                    head_only=head_only,
                )
            else:
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "page/index.html missing"}, head_only=head_only)
            return

        # --- Workspace Read-Only Seamless Preview Endpoints ---
        if path == "/api/workspace-svg":
            ws_path = (query.get("path") or [""])[0]
            theme = (query.get("theme") or ["dark"])[0]
            target, err = _resolve_safe_workspace_cad_file(ws_path, work_dir)
            if target is None:
                status = HTTPStatus.NOT_FOUND if "未找到" in err or "不存在" in err else HTTPStatus.BAD_REQUEST
                self._send_json(status, {"error": err}, head_only=head_only)
                return
            cdir = _workspace_cache_dir(work_dir, target)
            ok, svg_path, svg_meta, serr = _ensure_svg(target, cdir, theme)
            if not ok or svg_path is None:
                self._send_json(HTTPStatus.BAD_GATEWAY, {"error": serr or "工作区图纸 SVG 渲染失败"}, head_only=head_only)
                return
            extra = {}
            if isinstance(svg_meta, dict) and svg_meta.get("bbox"):
                extra["X-CAD-BBox"] = json.dumps(svg_meta["bbox"])
            self._send_bytes(
                HTTPStatus.OK,
                "image/svg+xml; charset=utf-8",
                svg_path.read_bytes(),
                extra_headers=extra,
                head_only=head_only,
            )
            return

        if path == "/api/workspace-raster.jpg":
            ws_path = (query.get("path") or [""])[0]
            target, err = _resolve_safe_workspace_cad_file(ws_path, work_dir)
            if target is None:
                status = HTTPStatus.NOT_FOUND if "未找到" in err or "不存在" in err else HTTPStatus.BAD_REQUEST
                self._send_json(status, {"error": err}, head_only=head_only)
                return
            cdir = _workspace_cache_dir(work_dir, target)
            ok, jpg_path, jerr = _ensure_raster(target, cdir, target.suffix.lstrip(".").lower())
            if not ok or jpg_path is None:
                self._send_json(HTTPStatus.BAD_GATEWAY, {"error": jerr or "光栅预览失败"}, head_only=head_only)
                return
            self._send_bytes(HTTPStatus.OK, "image/jpeg", jpg_path.read_bytes(), head_only=head_only)
            return

        if path == "/api/workspace-inspect":
            ws_path = (query.get("path") or [""])[0]
            target, err = _resolve_safe_workspace_cad_file(ws_path, work_dir)
            if target is None:
                status = HTTPStatus.NOT_FOUND if "未找到" in err or "不存在" in err else HTTPStatus.BAD_REQUEST
                self._send_json(status, {"error": err}, head_only=head_only)
                return
            cdir = _workspace_cache_dir(work_dir, target)
            ok_ins, inspect_norm, ierr = _ensure_inspect(target, cdir)
            svg_meta = None
            for k in ("dark", "light"):
                mp = cdir / f"svg_{k}_meta.json"
                if mp.is_file():
                    try:
                        svg_meta = json.loads(mp.read_text(encoding="utf-8"))
                        break
                    except Exception:
                        pass
            payload = {
                "ok": ok_ins,
                "source": "workspace",
                "workspace_path": ws_path,
                "filename": target.name,
                "file_type": target.suffix.lstrip(".").lower(),
                "size_bytes": target.stat().st_size,
                "preview_mode": "svg",
                "svg_bbox": svg_meta.get("bbox") if isinstance(svg_meta, dict) else None,
                "inspect": inspect_norm,
                "warnings": [ierr] if (not ok_ins and ierr) else [],
            }
            self._send_json(HTTPStatus.OK, payload, head_only=head_only)
            return

        if path == "/api/workspace-export.pdf":
            ws_path = (query.get("path") or [""])[0]
            target, err = _resolve_safe_workspace_cad_file(ws_path, work_dir)
            if target is None:
                status = HTTPStatus.NOT_FOUND if "未找到" in err or "不存在" in err else HTTPStatus.BAD_REQUEST
                self._send_json(status, {"error": err}, head_only=head_only)
                return
            cdir = _workspace_cache_dir(work_dir, target)
            ok, pdf_path, perr = _ensure_export_pdf(target, cdir, target.suffix.lstrip(".").lower())
            if not ok or pdf_path is None:
                self._send_json(HTTPStatus.BAD_GATEWAY, {"error": perr or "PDF 导出失败"}, head_only=head_only)
                return
            dl_name = f"{target.stem}.pdf"
            enc_name = urllib.parse.quote(dl_name, safe="")
            disp = "inline" if (query.get("inline") or [""])[0] in ("1", "true") else "attachment"
            self._send_bytes(
                HTTPStatus.OK,
                "application/pdf",
                pdf_path.read_bytes(),
                extra_headers={"Content-Disposition": f"{disp}; filename=\"drawing.pdf\"; filename*=UTF-8''{enc_name}"},
                head_only=head_only,
            )
            return

        if path == "/api/workspace-source":
            ws_path = (query.get("path") or [""])[0]
            target, err = _resolve_safe_workspace_cad_file(ws_path, work_dir)
            if target is None:
                status = HTTPStatus.NOT_FOUND if "未找到" in err or "不存在" in err else HTTPStatus.BAD_REQUEST
                self._send_json(status, {"error": err}, head_only=head_only)
                return
            enc_name = urllib.parse.quote(target.name, safe="")
            ftype = target.suffix.lstrip(".").lower()
            self._send_bytes(
                HTTPStatus.OK,
                _source_content_type(ftype),
                target.read_bytes(),
                extra_headers={
                    "Content-Disposition": f"attachment; filename=\"drawing.{ftype}\"; filename*=UTF-8''{enc_name}"
                },
                head_only=head_only,
            )
            return

        # --- Uploaded Drawings Endpoints ---
        if path == "/api/drawings":
            drawings = _list_drawings(work_dir)
            self._send_json(HTTPStatus.OK, {"drawings": drawings, "total": len(drawings)}, head_only=head_only)
            return

        m_single = re.fullmatch(r"/api/drawings/([^/]+)", path)
        if m_single:
            drawing_id = m_single.group(1)
            if not _validate_drawing_id(drawing_id):
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": "无效的 drawing_id"}, head_only=head_only)
                return
            rec = _load_drawing_record(work_dir, drawing_id)
            if rec is None:
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "图纸记录不存在"}, head_only=head_only)
                return
            _, meta = rec
            self._send_json(HTTPStatus.OK, meta, head_only=head_only)
            return

        m_svg = re.fullmatch(r"/api/drawings/([^/]+)/svg", path)
        if m_svg:
            drawing_id = m_svg.group(1)
            if not _validate_drawing_id(drawing_id):
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": "无效的 drawing_id"}, head_only=head_only)
                return
            rec = _load_drawing_record(work_dir, drawing_id)
            if rec is None:
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "图纸记录不存在"}, head_only=head_only)
                return
            ddir, meta = rec
            if meta.get("file_type") not in ("dwg", "dxf"):
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": "仅 DWG/DXF 图纸支持矢量 SVG 预览"}, head_only=head_only)
                return
            src_path = ddir / str(meta.get("stored_filename") or "")
            if not _is_within_dir(work_dir, src_path) or not src_path.is_file():
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "原始图纸文件缺失"}, head_only=head_only)
                return
            theme = (query.get("theme") or ["dark"])[0]
            ok, svg_path, svg_meta, serr = _ensure_svg(src_path, ddir, theme)
            if not ok or svg_path is None:
                self._send_json(HTTPStatus.BAD_GATEWAY, {"error": serr or "SVG 渲染失败"}, head_only=head_only)
                return
            extra = {}
            if isinstance(svg_meta, dict) and svg_meta.get("bbox"):
                extra["X-CAD-BBox"] = json.dumps(svg_meta["bbox"])
            self._send_bytes(
                HTTPStatus.OK,
                "image/svg+xml; charset=utf-8",
                svg_path.read_bytes(),
                extra_headers=extra,
                head_only=head_only,
            )
            return

        m_ras = re.fullmatch(r"/api/drawings/([^/]+)/raster\.jpg", path)
        if m_ras:
            drawing_id = m_ras.group(1)
            if not _validate_drawing_id(drawing_id):
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": "无效的 drawing_id"}, head_only=head_only)
                return
            rec = _load_drawing_record(work_dir, drawing_id)
            if rec is None:
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "图纸记录不存在"}, head_only=head_only)
                return
            ddir, meta = rec
            src_path = ddir / str(meta.get("stored_filename") or "")
            if not _is_within_dir(work_dir, src_path) or not src_path.is_file():
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "原始图纸文件缺失"}, head_only=head_only)
                return
            ok, jpg_path, jerr = _ensure_raster(src_path, ddir, str(meta.get("file_type") or "dwg"))
            if not ok or jpg_path is None:
                self._send_json(HTTPStatus.BAD_GATEWAY, {"error": jerr or "光栅预览图生成失败"}, head_only=head_only)
                return
            self._send_bytes(HTTPStatus.OK, "image/jpeg", jpg_path.read_bytes(), head_only=head_only)
            return

        m_pdf = re.fullmatch(r"/api/drawings/([^/]+)/export\.pdf", path)
        if m_pdf:
            drawing_id = m_pdf.group(1)
            if not _validate_drawing_id(drawing_id):
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": "无效的 drawing_id"}, head_only=head_only)
                return
            rec = _load_drawing_record(work_dir, drawing_id)
            if rec is None:
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "图纸记录不存在"}, head_only=head_only)
                return
            ddir, meta = rec
            src_path = ddir / str(meta.get("stored_filename") or "")
            if not _is_within_dir(work_dir, src_path) or not src_path.is_file():
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "原始图纸文件缺失"}, head_only=head_only)
                return
            ftype = str(meta.get("file_type") or "")
            ok, pdf_path, perr = _ensure_export_pdf(src_path, ddir, ftype)
            if not ok or pdf_path is None:
                self._send_json(HTTPStatus.BAD_GATEWAY, {"error": perr or "矢量 PDF 导出失败"}, head_only=head_only)
                return
            orig_stem = Path(str(meta.get("filename") or drawing_id)).stem
            dl_name = _sanitize_filename(f"{orig_stem}.pdf") or "drawing.pdf"
            enc_name = urllib.parse.quote(dl_name, safe="")
            force_dl = (query.get("download") or [""])[0].lower() in ("1", "true", "yes")
            force_inline = (query.get("inline") or [""])[0].lower() in ("1", "true", "yes")
            if force_dl:
                disp = "attachment"
            elif force_inline or ftype == "pdf":
                disp = "inline"
            else:
                disp = "attachment"
            self._send_bytes(
                HTTPStatus.OK,
                "application/pdf",
                pdf_path.read_bytes(),
                extra_headers={
                    "Content-Disposition": f"{disp}; filename=\"drawing.pdf\"; filename*=UTF-8''{enc_name}",
                    "Accept-Ranges": "bytes",
                },
                head_only=head_only,
            )
            return

        m_src = re.fullmatch(r"/api/drawings/([^/]+)/source", path)
        if m_src:
            drawing_id = m_src.group(1)
            if not _validate_drawing_id(drawing_id):
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": "无效的 drawing_id"}, head_only=head_only)
                return
            rec = _load_drawing_record(work_dir, drawing_id)
            if rec is None:
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "图纸记录不存在"}, head_only=head_only)
                return
            ddir, meta = rec
            src_path = ddir / str(meta.get("stored_filename") or "")
            if not _is_within_dir(work_dir, src_path) or not src_path.is_file():
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "原始图纸文件缺失"}, head_only=head_only)
                return
            ftype = str(meta.get("file_type") or "dwg")
            dl_name = _sanitize_filename(str(meta.get("filename") or src_path.name)) or f"{drawing_id}.{ftype}"
            enc_name = urllib.parse.quote(dl_name, safe="")
            self._send_bytes(
                HTTPStatus.OK,
                _source_content_type(ftype),
                src_path.read_bytes(),
                extra_headers={
                    "Content-Disposition": f"attachment; filename=\"source.{ftype}\"; filename*=UTF-8''{enc_name}",
                },
                head_only=head_only,
            )
            return

        self._send_json(HTTPStatus.NOT_FOUND, {"error": f"未知接口: {path}"}, head_only=head_only)

    def do_POST(self) -> None:
        parsed = urllib.parse.urlsplit(self.path)
        raw_path = parsed.path
        if _has_traversal_syntax(raw_path):
            self._send_json(HTTPStatus.BAD_REQUEST, {"error": "非法路径请求"})
            return

        path = urllib.parse.unquote(raw_path)
        work_dir = _get_work_dir()

        # 1. Upload drawing
        if path == "/api/drawings":
            self._handle_upload(work_dir)
            return

        # 2. Workspace CAD search
        if path == "/api/workspace-search":
            body, err = self._read_body()
            if body is None:
                self._send_json(HTTPStatus.REQUEST_ENTITY_TOO_LARGE, {"error": err})
                return
            try:
                req = json.loads(body.decode("utf-8")) if body else {}
            except Exception as exc:
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": f"无效的 JSON 请求体: {exc}"})
                return
            ws_path = str(req.get("path") or "")
            target, perr = _resolve_safe_workspace_cad_file(ws_path, work_dir)
            if target is None:
                status = HTTPStatus.NOT_FOUND if "未找到" in perr or "不存在" in perr else HTTPStatus.BAD_REQUEST
                self._send_json(status, {"error": perr})
                return
            q = str(req.get("query") or req.get("pattern") or req.get("q") or "").strip()
            if not q:
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": "请输入搜索关键词"})
                return
            use_regex = bool(req.get("regex"))
            limit = max(1, min(300, int(req.get("limit") or 100)))
            cmd = ["search", str(target), q, "--limit", str(limit), "--json"]
            if use_regex:
                cmd.insert(3, "--regex")
            ok, data, serr, _rc = _run_cadpeek(cmd)
            if not ok or not isinstance(data, dict):
                self._send_json(HTTPStatus.BAD_GATEWAY, {"error": serr or "图内搜索失败"})
                return
            data.setdefault("query", q)
            data["workspace_path"] = ws_path
            self._send_json(HTTPStatus.OK, data)
            return

        # 3. Drawing search
        m_search = re.fullmatch(r"/api/drawings/([^/]+)/search", path)
        if m_search:
            drawing_id = m_search.group(1)
            if not _validate_drawing_id(drawing_id):
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": "无效的 drawing_id"})
                return
            rec = _load_drawing_record(work_dir, drawing_id)
            if rec is None:
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "图纸记录不存在"})
                return
            ddir, meta = rec
            body, err = self._read_body()
            if body is None:
                self._send_json(HTTPStatus.REQUEST_ENTITY_TOO_LARGE, {"error": err})
                return
            try:
                req = json.loads(body.decode("utf-8")) if body else {}
            except Exception as exc:
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": f"无效的 JSON 请求体: {exc}"})
                return
            q = str(req.get("query") or req.get("pattern") or req.get("q") or "").strip()
            if not q:
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": "请输入搜索关键词"})
                return
            use_regex = bool(req.get("regex"))
            try:
                limit = max(1, min(300, int(req.get("limit") or 100)))
            except (TypeError, ValueError):
                limit = 100

            if meta.get("file_type") == "pdf":
                res = _search_pdf_text(ddir, meta, q, use_regex, limit)
                code = HTTPStatus.OK if res.get("ok") else HTTPStatus.BAD_REQUEST
                self._send_json(code, res)
                return

            src_path = ddir / str(meta.get("stored_filename") or "")
            if not _is_within_dir(work_dir, src_path) or not src_path.is_file():
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "原始图纸文件缺失"})
                return
            cmd = ["search", str(src_path), q, "--limit", str(limit), "--json"]
            if use_regex:
                cmd.insert(3, "--regex")
            ok, data, serr, _rc = _run_cadpeek(cmd, cwd=ddir)
            if not ok or not isinstance(data, dict):
                self._send_json(HTTPStatus.BAD_GATEWAY, {"error": serr or "cadpeek-rs search 执行失败"})
                return
            data["drawing_id"] = drawing_id
            data.setdefault("query", q)
            data["svg_bbox"] = meta.get("svg_bbox")
            self._send_json(HTTPStatus.OK, data)
            return

        # 4. PDF OCR trigger
        m_ocr = re.fullmatch(r"/api/drawings/([^/]+)/ocr", path)
        if m_ocr:
            drawing_id = m_ocr.group(1)
            if not _validate_drawing_id(drawing_id):
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": "无效的 drawing_id"})
                return
            rec = _load_drawing_record(work_dir, drawing_id)
            if rec is None:
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "图纸记录不存在"})
                return
            ddir, meta = rec
            if meta.get("file_type") != "pdf":
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": "仅 PDF 图纸支持触发扫描蓝图 AI/OCR 识别"})
                return
            script = _resolve_scan_parser_script()
            if script is None:
                self._send_json(
                    HTTPStatus.SERVICE_UNAVAILABLE,
                    {"error": "未找到 scan_blueprint_parser.py（请检查 SCAN_BLUEPRINT_PARSER_SCRIPT 环境变量）"},
                )
                return
            body, err = self._read_body()
            if body is None:
                self._send_json(HTTPStatus.REQUEST_ENTITY_TOO_LARGE, {"error": err})
                return
            req: dict[str, Any] = {}
            if body:
                try:
                    req = json.loads(body.decode("utf-8"))
                except Exception:
                    req = {}

            backend = str(req.get("backend") or "auto").strip().lower()
            if backend not in ("auto", "ocr", "vlm"):
                backend = "auto"
            force_ocr = bool(req.get("force_ocr"))
            pages_spec = str(req.get("pages") or "").strip()

            src_path = ddir / str(meta.get("stored_filename") or "")
            ocr_dir = ddir / "ocr"
            ocr_dir.mkdir(parents=True, exist_ok=True)
            out_json = ocr_dir / "parsed_result.json"

            cmd = [
                _resolve_worker_python(),
                str(script),
                "--pdf",
                str(src_path),
                "--work-dir",
                str(ocr_dir),
                "--backend",
                backend,
                "--out-json",
                str(out_json),
            ]
            if pages_spec and re.fullmatch(r"[0-9,\-\s]+", pages_spec):
                cmd.extend(["--pages", pages_spec])
            if force_ocr:
                cmd.append("--force-ocr")
            ocr_api_url = os.environ.get("OCR_API_URL", "").strip()
            if ocr_api_url:
                cmd.extend(["--ocr-api-url", ocr_api_url])

            meta["ocr_status"] = "running"
            _write_json_atomic(ddir / "meta.json", meta)

            t0 = time.perf_counter()
            t_out = _ocr_timeout_sec()
            try:
                proc = subprocess.run(
                    cmd,
                    cwd=str(ddir),
                    stdin=subprocess.DEVNULL,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    text=True,
                    encoding="utf-8",
                    errors="replace",
                    timeout=t_out,
                    check=False,
                )
            except subprocess.TimeoutExpired:
                meta["ocr_status"] = "failed"
                meta["ocr_error"] = f"蓝图 OCR 解析超时（>{t_out}s）"
                _write_json_atomic(ddir / "meta.json", meta)
                self._send_json(HTTPStatus.GATEWAY_TIMEOUT, {"error": meta["ocr_error"]})
                return
            except Exception as exc:
                meta["ocr_status"] = "failed"
                meta["ocr_error"] = f"启动蓝图解析脚本失败: {exc}"
                _write_json_atomic(ddir / "meta.json", meta)
                self._send_json(HTTPStatus.INTERNAL_SERVER_ERROR, {"error": meta["ocr_error"]})
                return

            if proc.returncode != 0 or not out_json.is_file():
                err_tail = ((proc.stderr or "").strip() or (proc.stdout or "").strip() or f"exit={proc.returncode}")[-1000:]
                meta["ocr_status"] = "failed"
                meta["ocr_error"] = f"扫描蓝图识别失败: {err_tail}"
                _write_json_atomic(ddir / "meta.json", meta)
                self._send_json(HTTPStatus.BAD_GATEWAY, {"error": meta["ocr_error"]})
                return

            ocr_result = json.loads(out_json.read_text(encoding="utf-8"))
            meta["ocr_status"] = "completed"
            meta["ocr_error"] = ""
            meta["ocr_elapsed_sec"] = round(time.perf_counter() - t0, 2)
            meta["ocr_result"] = ocr_result
            meta["inspect"] = _merge_ocr_into_inspect(meta, ocr_result)
            _write_json_atomic(ddir / "meta.json", meta)
            self._send_json(HTTPStatus.OK, meta)
            return

        # 5. Sync drawing & structured markdown ledger to workspace input/
        m_sync = re.fullmatch(r"/api/drawings/([^/]+)/sync-workspace", path)
        if m_sync:
            drawing_id = m_sync.group(1)
            if not _validate_drawing_id(drawing_id):
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": "无效的 drawing_id"})
                return
            rec = _load_drawing_record(work_dir, drawing_id)
            if rec is None:
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "图纸记录不存在"})
                return
            ddir, meta = rec
            src_path = ddir / str(meta.get("stored_filename") or "")
            if not _is_within_dir(work_dir, src_path) or not src_path.is_file():
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "原始图纸文件缺失"})
                return

            sync_dir = _resolve_sync_input_dir(work_dir)
            orig_name = _sanitize_filename(str(meta.get("filename") or src_path.name)) or src_path.name
            dst_drawing = _safe_non_overwrite_path(sync_dir, orig_name)
            shutil.copy2(str(src_path), str(dst_drawing))

            ledger_name = f"{Path(orig_name).stem}_图纸解析台账.md"
            dst_ledger = _safe_non_overwrite_path(sync_dir, ledger_name)
            ledger_md = _build_drawing_ledger_markdown(meta)
            dst_ledger.write_text(ledger_md, encoding="utf-8")

            synced_at = _now_iso()
            meta["synced_to_workspace"] = True
            meta["synced_at"] = synced_at
            meta["synced_files"] = {
                "sync_dir": str(sync_dir),
                "drawing_path": str(dst_drawing),
                "drawing_filename": dst_drawing.name,
                "ledger_path": str(dst_ledger),
                "ledger_filename": dst_ledger.name,
            }
            _write_json_atomic(ddir / "meta.json", meta)
            self._send_json(
                HTTPStatus.OK,
                {
                    "ok": True,
                    "drawing_id": drawing_id,
                    "synced_to_workspace": True,
                    "synced_at": synced_at,
                    "synced_files": meta["synced_files"],
                },
            )
            return

        self._send_json(HTTPStatus.NOT_FOUND, {"error": f"未知 POST 接口: {path}"})

    def _handle_upload(self, work_dir: Path) -> None:
        body, err = self._read_body()
        if body is None:
            self._send_json(HTTPStatus.REQUEST_ENTITY_TOO_LARGE, {"error": err})
            return

        ctype = self.headers.get("Content-Type", "").strip()
        filename = ""
        file_bytes = b""

        if ctype.lower().startswith("multipart/form-data"):
            try:
                fields, files = _parse_multipart_form_data(ctype, body)
            except Exception as exc:
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": f"解析 multipart 上传失败: {exc}"})
                return
            file_tuple = files.get("file") or (next(iter(files.values())) if files else None)
            if not file_tuple:
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": "缺少上传文件字段 `file`"})
                return
            filename, file_bytes = file_tuple
            if fields.get("filename"):
                filename = fields["filename"]
        elif ctype.lower().startswith("application/json") or (not ctype and body.lstrip().startswith(b"{")):
            try:
                data = json.loads(body.decode("utf-8"))
            except Exception as exc:
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": f"解析 JSON 上传失败: {exc}"})
                return
            if not isinstance(data, dict):
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": "JSON 请求体必须是对象"})
                return
            filename = str(data.get("filename") or "")
            b64_raw = str(data.get("content_base64") or data.get("file_base64") or "")
            if not b64_raw:
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": "缺少 `content_base64` 字段"})
                return
            if "," in b64_raw and b64_raw.strip().lower().startswith("data:"):
                b64_raw = b64_raw.split(",", 1)[1]
            try:
                file_bytes = base64.b64decode(b64_raw, validate=True)
            except Exception as exc:
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": f"content_base64 解码失败: {exc}"})
                return
        else:
            self._send_json(
                HTTPStatus.UNSUPPORTED_MEDIA_TYPE,
                {"error": "请使用 multipart/form-data 或 application/json (content_base64) 上传 .dwg/.dxf/.pdf"},
            )
            return

        ok_val, val_err, file_type = _validate_upload(filename, file_bytes)
        if not ok_val:
            status = HTTPStatus.REQUEST_ENTITY_TOO_LARGE if "超出上限" in val_err else HTTPStatus.BAD_REQUEST
            self._send_json(status, {"error": val_err})
            return

        clean_name = _sanitize_filename(filename)
        drawing_id = f"cad_{datetime.now(timezone.utc).strftime('%Y%m%d_%H%M%S')}_{secrets.token_hex(4)}"
        drawing_dir = work_dir / drawing_id
        drawing_dir.mkdir(parents=True, exist_ok=True)

        stored_name = f"source.{file_type}"
        src_path = drawing_dir / stored_name
        src_path.write_bytes(file_bytes)

        meta = _process_uploaded_drawing(
            drawing_id=drawing_id,
            drawing_dir=drawing_dir,
            src_path=src_path,
            clean_name=clean_name,
            file_type=file_type,
            size_bytes=len(file_bytes),
        )
        self._send_json(HTTPStatus.CREATED, meta)


class CadViewerHTTPServer(ThreadingHTTPServer):
    allow_reuse_address = True
    daemon_threads = True


def _parse_bind() -> tuple[str, int]:
    bind_env = os.environ.get("BIND", "").strip()
    if bind_env and ":" in bind_env:
        host, port_s = bind_env.rsplit(":", 1)
        return host.strip("[]") or "127.0.0.1", int(port_s)
    port_s = os.environ.get("PORT", "18766").strip()
    return "127.0.0.1", int(port_s)


def main() -> None:
    host, port = _parse_bind()
    _get_work_dir()
    server = CadViewerHTTPServer((host, port), CadViewerHandler)

    def _shutdown_handler(signum: int, _frame: Any) -> None:
        threading.Thread(target=server.shutdown, daemon=True).start()

    signal.signal(signal.SIGTERM, _shutdown_handler)
    signal.signal(signal.SIGINT, _shutdown_handler)
    try:
        server.serve_forever(poll_interval=0.25)
    finally:
        server.server_close()


if __name__ == "__main__":
    main()
