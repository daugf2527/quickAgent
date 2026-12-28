#!/usr/bin/env python3
"""Shield V3 Review local HTTP service for quickAgent bundled plugin `shield-review`.

Pure Python standard library implementation (Python 3.8+ compatible, zero pip dependencies).
Exposes:
  GET  /health
  GET  /
  GET  /api/reviews
  POST /api/reviews                        (multipart/form-data or application/json base64; optional ?async=1)
  GET  /api/reviews/{id}
  GET  /api/reviews/{id}/annotated.docx    (also supports HEAD)
  GET  /api/reviews/{id}/onlyoffice-config (optional ?mode=view|review&public_base_url=...)
  POST /api/reviews/{id}/onlyoffice-callback
"""

from __future__ import annotations

import base64
import hashlib
import hmac
import io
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
import zipfile
from datetime import datetime, timezone
from email.parser import BytesParser
from email.policy import default as email_default_policy
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

PLUGIN_ROOT = Path(__file__).resolve().parent
PAGE_HTML_PATH = PLUGIN_ROOT / "page" / "index.html"

SAFE_REVIEW_ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_-]{3,63}$")
SAFE_HTTP_ORIGIN_RE = re.compile(r"^https?://[A-Za-z0-9._:\[\]-]+$")

STANDARD_REF_RE = re.compile(
    r"(?:GB/T|GB|DL/T|DL|JGJ/T|JGJ|SL/T|SL|NB/T|NB|JTJ|JTG|CJJ/T|CJJ|AQ)\s*\d+(?:\.\d+)?(?:[-—－]\d{4})?"
    r"|《[^《》]{2,36}》"
)

ENGINEERING_TYPES = {
    "auto": "自动识别",
    "UNDERGROUND_CAVERN": "地下洞室与隧洞",
    "DEEP_SHAFT": "深竖井",
    "SURFACE_BUILDING_SCAFFOLD": "地面高支模",
    "OPEN_SLOPE_PIT": "露天边坡/深基坑",
}

TAG_TO_SEVERITY = {
    "【红线否决】": ("redline", "红线否决"),
    "【跨章冲突】": ("high", "高危冲突"),
    "【规范更新】": ("medium", "规范更新"),
    "【缺项补齐】": ("low", "缺项补齐"),
}

_ACTIVE_JOBS_LOCK = threading.Lock()
_ACTIVE_JOBS: dict[str, dict[str, Any]] = {}


def _now_iso() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def _get_work_dir() -> Path:
    raw = os.environ.get("SHIELD_V3_WORK_DIR", "").strip()
    if raw:
        p = Path(raw).expanduser()
    else:
        p = Path.home() / ".local" / "share" / "quickagent" / "shield-review-work"
    p.mkdir(parents=True, exist_ok=True)
    return p.resolve()


def _max_upload_bytes() -> int:
    raw = os.environ.get("SHIELD_V3_MAX_UPLOAD_MB", "80").strip()
    try:
        mb = max(1, min(500, int(raw)))
    except ValueError:
        mb = 80
    return mb * 1024 * 1024


def _review_timeout_sec() -> int:
    raw = os.environ.get("SHIELD_V3_TIMEOUT_SEC", "600").strip()
    try:
        return max(30, min(1800, int(raw)))
    except ValueError:
        return 600


def _is_within_dir(base_dir: Path, target: Path) -> bool:
    try:
        base_str = os.path.realpath(str(base_dir))
        target_str = os.path.realpath(str(target))
        return os.path.commonpath([base_str, target_str]) == base_str
    except ValueError:
        return False


def _validate_review_id(review_id: str) -> bool:
    if not review_id or not SAFE_REVIEW_ID_RE.fullmatch(review_id):
        return False
    if ".." in review_id or "/" in review_id or "\\" in review_id or "\x00" in review_id:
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


def _validate_docx_bytes(filename: str, payload: bytes) -> tuple[bool, str]:
    clean_name = _sanitize_filename(filename)
    if not clean_name or not clean_name.lower().endswith(".docx"):
        return False, "仅支持 .docx 格式的施工方案 Word 文档"
    if not payload:
        return False, "上传文件内容为空"
    if len(payload) > _max_upload_bytes():
        return False, f"文件大小超出上限（最大 {_max_upload_bytes() // (1024 * 1024)} MB）"
    if len(payload) < 4 or payload[:2] != b"PK":
        return False, "文件不是有效的 Word (.docx) OOXML 归档文件"
    try:
        with zipfile.ZipFile(io.BytesIO(payload), "r") as zf:
            names = set(zf.namelist())
            if "word/document.xml" not in names:
                return False, "压缩包缺少 word/document.xml，不是有效的 .docx 文档"
            if zf.testzip() is not None:
                return False, "上传的 .docx 归档已损坏"
    except zipfile.BadZipFile:
        return False, "文件无法作为 .docx (ZIP/OOXML) 打开"
    except Exception as exc:
        return False, f"校验 .docx 文件失败: {exc}"
    return True, ""


def _resolve_shield_script() -> Path | None:
    env_path = os.environ.get("SHIELD_V3_SCRIPT", "").strip()
    if env_path:
        p = Path(env_path).expanduser()
        return p if p.is_file() else None

    candidates = [
        Path("/opt/agent-joint-runtime/universal_shield_v3.py"),
        Path("/app/packages/14ju-excavation-plan/2.1.31/skills/v5-autonomous-engine/scripts/universal_shield_v3.py"),
        PLUGIN_ROOT.parents[2]
        / "agent-v5"
        / "packages"
        / "14ju-excavation-plan"
        / "2.1.31"
        / "skills"
        / "v5-autonomous-engine"
        / "scripts"
        / "universal_shield_v3.py",
        Path(
            "/home/sunsun/work/v2-landing/agent-v5/packages/14ju-excavation-plan/"
            "2.1.31/skills/v5-autonomous-engine/scripts/universal_shield_v3.py"
        ),
    ]
    for cand in candidates:
        if cand.is_file():
            return cand
    return None


def _resolve_worker_python() -> str:
    env_py = os.environ.get("SHIELD_V3_PYTHON", "").strip()
    candidates: list[str] = []
    if env_py:
        candidates.append(env_py)
    candidates.extend(
        [
            "/opt/agent-joint-runtime/python3",
            "/opt/agent-joint-runtime/bin/python3",
            "/home/sunsun/work/14ju-lab/.venv-render/bin/python",
            str(Path.home() / ".venv-html-to-docx" / "bin" / "python3"),
            sys.executable,
            shutil.which("python3") or "",
        ]
    )
    seen: set[str] = set()
    existing: list[str] = []
    for c in candidates:
        if not c or c in seen:
            continue
        seen.add(c)
        if os.path.isfile(c) and os.access(c, os.X_OK):
            existing.append(c)
    for py in existing:
        try:
            proc = subprocess.run(
                [py, "-c", "import lxml"],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                timeout=5,
                check=False,
            )
            if proc.returncode == 0:
                return py
        except Exception:
            continue
    return existing[0] if existing else sys.executable


def _resolve_token_cfg() -> Path | None:
    env_cfg = os.environ.get("SHIELD_V3_TOKEN_CFG", "").strip()
    if env_cfg:
        p = Path(env_cfg).expanduser()
        return p if p.is_file() else None
    for cand in [
        Path.home() / ".config" / "14ju-qianwen-token-plan.json",
        Path("/opt/agent-joint-runtime/token-plan.json"),
    ]:
        if cand.is_file():
            return cand
    return None


def _resolve_xiaozhi_db() -> Path | None:
    if os.environ.get("SHIELD_V3_NO_XIAOZHI", "").strip().lower() in ("1", "true", "yes"):
        return None
    env_db = os.environ.get("SHIELD_V3_XIAOZHI_DB", "").strip()
    if env_db:
        p = Path(env_db).expanduser()
        return p if p.is_file() else None
    for cand in [
        Path("/opt/agent-joint-runtime/xiaozhi_mounted_kb.sqlite"),
        Path.home() / ".local" / "share" / "14ju" / "xiaozhi-mount" / "xiaozhi_mounted_kb.sqlite",
    ]:
        if cand.is_file():
            return cand
    return None


W_NS = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"


def _render_annotated_docx_preview_html(docx_path: Path, title: str) -> str:
    """Parse annotated.docx (document.xml + comments.xml) into an interactive HTML A4 + comment bubble view."""
    import html as _html
    import xml.etree.ElementTree as ET

    comments: dict[str, dict[str, str]] = {}
    blocks_html: list[str] = []

    with zipfile.ZipFile(docx_path, "r") as zf:
        if "word/comments.xml" in zf.namelist():
            croot = ET.fromstring(zf.read("word/comments.xml"))
            for c_el in croot.findall(f".//{W_NS}comment"):
                cid = c_el.attrib.get(f"{W_NS}id") or c_el.attrib.get("id") or ""
                author = c_el.attrib.get(f"{W_NS}author") or "Shield V3 专家审稿"
                cdate = (c_el.attrib.get(f"{W_NS}date") or "")[:19].replace("T", " ")
                paras = []
                for cp in c_el.findall(f".//{W_NS}p"):
                    ptxt = "".join(t.text or "" for t in cp.findall(f".//{W_NS}t"))
                    if ptxt.strip():
                        paras.append(ptxt)
                ctext = "\n".join(paras).strip()
                if cid:
                    comments[cid] = {"id": cid, "author": author, "date": cdate, "text": ctext}

        droot = ET.fromstring(zf.read("word/document.xml"))
        body = droot.find(f"{W_NS}body")
        active_cids: list[str] = []

        def render_p(p_el: ET.Element) -> str:
            nonlocal active_cids
            style_val = ""
            ppr = p_el.find(f"{W_NS}pPr")
            if ppr is not None:
                ps = ppr.find(f"{W_NS}pStyle")
                if ps is not None:
                    style_val = ps.attrib.get(f"{W_NS}val", "")
            parts: list[str] = []
            seen_refs: list[str] = []
            for child in p_el:
                tag = child.tag
                if tag == f"{W_NS}commentRangeStart":
                    cid = child.attrib.get(f"{W_NS}id", "")
                    if cid and cid not in active_cids:
                        active_cids.append(cid)
                elif tag == f"{W_NS}commentRangeEnd":
                    cid = child.attrib.get(f"{W_NS}id", "")
                    if cid in active_cids:
                        active_cids.remove(cid)
                elif tag == f"{W_NS}r":
                    cref = child.find(f"{W_NS}commentReference")
                    if cref is not None:
                        rcid = cref.attrib.get(f"{W_NS}id", "")
                        if rcid and rcid not in seen_refs:
                            seen_refs.append(rcid)
                    rtxt = "".join(t.text or "" for t in child.findall(f".//{W_NS}t"))
                    if rtxt:
                        esc = _html.escape(rtxt)
                        if active_cids:
                            cid_attr = _html.escape(active_cids[-1])
                            parts.append(f'<mark class="cmark" data-cid="{cid_attr}">{esc}</mark>')
                        else:
                            parts.append(esc)
                elif tag == f"{W_NS}hyperlink":
                    htxt = "".join(t.text or "" for t in child.findall(f".//{W_NS}t"))
                    if htxt:
                        parts.append(_html.escape(htxt))
            for rcid in seen_refs:
                if rcid in comments:
                    ecid = _html.escape(rcid)
                    parts.append(f'<sup class="cbadge" data-cid="{ecid}">#{ecid}</sup>')
            inner = "".join(parts).strip()
            if not inner:
                return ""
            low = style_val.lower()
            if "heading1" in low or style_val in ("1", "Heading 1", "标题 1"):
                return f"<h1>{inner}</h1>"
            if "heading2" in low or style_val in ("2", "Heading 2", "标题 2"):
                return f"<h2>{inner}</h2>"
            if "heading3" in low or style_val in ("3", "Heading 3", "标题 3"):
                return f"<h3>{inner}</h3>"
            return f"<p>{inner}</p>"

        if body is not None:
            for child in body:
                if child.tag == f"{W_NS}p":
                    h = render_p(child)
                    if h:
                        blocks_html.append(h)
                elif child.tag == f"{W_NS}tbl":
                    rows_html: list[str] = []
                    for r_idx, tr in enumerate(child.findall(f"{W_NS}tr")):
                        cells_html: list[str] = []
                        cell_tag = "th" if r_idx == 0 else "td"
                        for tc in tr.findall(f"{W_NS}tc"):
                            cp_list = [render_p(p) for p in tc.findall(f"{W_NS}p")]
                            cell_inner = "".join(x for x in cp_list if x) or "&nbsp;"
                            cells_html.append(f"<{cell_tag}>{cell_inner}</{cell_tag}>")
                        if cells_html:
                            rows_html.append("<tr>" + "".join(cells_html) + "</tr>")
                    if rows_html:
                        blocks_html.append('<div class="tbl-wrap"><table>' + "".join(rows_html) + "</table></div>")

    comment_cards: list[str] = []
    for cid, c in sorted(comments.items(), key=lambda kv: int(kv[0]) if kv[0].isdigit() else 999999):
        txt = c["text"]
        tone = "red" if ("红线" in txt or "否决" in txt or "严禁" in txt or "L0" in txt or "L1" in txt) else ("amber" if ("严重" in txt or "HIGH" in txt.upper() or "高危" in txt) else "blue")
        ecid = _html.escape(cid)
        comment_cards.append(
            f'<div class="ccard tone-{tone}" id="comment-{ecid}" data-cid="{ecid}">'
            f'<div class="chead"><span class="cnum">批注 #{ecid}</span><span class="cauthor">{_html.escape(c["author"])}</span></div>'
            f'<div class="cbody">{_html.escape(txt).replace(chr(10), "<br/>")}</div>'
            f'<div class="cmeta">{_html.escape(c["date"])}</div>'
            f"</div>"
        )

    if not comment_cards:
        comment_cards.append('<div class="cempty">该文档暂无 Word 原生批注（word/comments.xml 为空）。</div>')

    safe_title = _html.escape(title)
    doc_body = "\n".join(blocks_html) or "<p>（文档正文为空）</p>"
    comments_body = "\n".join(comment_cards)
    return f"""<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8"/><title>{safe_title}</title>
<style>
*{{box-sizing:border-box}}
body{{margin:0;font-family:"PingFang SC","Microsoft YaHei",system-ui,sans-serif;background:#eef2f7;color:#1e293b;display:grid;grid-template-columns:1fr 370px;height:100vh;overflow:hidden}}
.doc-pane{{overflow-y:auto;padding:24px 28px}}
.paper{{max-width:860px;margin:0 auto;background:#fff;padding:42px 48px;border-radius:8px;box-shadow:0 4px 20px rgba(15,23,42,.08);line-height:1.78;font-size:14px}}
.paper h1{{font-size:20px;margin:22px 0 10px;padding-bottom:6px;border-bottom:2px solid #e2e8f0;color:#0f172a}}
.paper h2{{font-size:16px;margin:18px 0 8px;color:#1e3a8a}}
.paper h3{{font-size:14.5px;margin:14px 0 6px;color:#334155}}
.paper p{{margin:6px 0}}
.tbl-wrap{{overflow-x:auto;margin:12px 0}}
table{{border-collapse:collapse;width:100%;font-size:12.5px}}
th,td{{border:1px solid #cbd5e1;padding:6px 8px;text-align:left;vertical-align:top}}
th{{background:#f1f5f9;font-weight:600}}
.cmark{{background:#fef08a;padding:1px 3px;border-radius:3px;cursor:pointer;border-bottom:2px solid #eab308;transition:background .15s}}
.cmark.active{{background:#fde047;outline:2px solid #dc2626}}
.cbadge{{background:#dc2626;color:#fff;font-size:10px;padding:1px 5px;border-radius:9px;margin-left:3px;cursor:pointer;font-weight:700}}
.side-pane{{background:#f8fafc;border-left:1px solid #cbd5e1;display:flex;flex-direction:column;height:100vh;overflow:hidden}}
.side-head{{padding:14px 16px;background:#fff;border-bottom:1px solid #e2e8f0;font-weight:700;font-size:14px;display:flex;justify-content:space-between;align-items:center}}
.side-count{{font-size:12px;background:#dbeafe;color:#1d4ed8;padding:2px 8px;border-radius:10px}}
.side-list{{flex:1;overflow-y:auto;padding:12px}}
.ccard{{background:#fff;border:1px solid #e2e8f0;border-left:4px solid #3b82f6;border-radius:8px;padding:10px 12px;margin-bottom:10px;cursor:pointer;transition:transform .12s,box-shadow .12s}}
.ccard:hover{{box-shadow:0 3px 10px rgba(15,23,42,.08)}}
.ccard.active{{box-shadow:0 0 0 2px #2563eb;transform:translateX(-2px)}}
.ccard.tone-red{{border-left-color:#dc2626;background:#fff5f5}}
.ccard.tone-amber{{border-left-color:#d97706;background:#fffbeb}}
.chead{{display:flex;justify-content:space-between;font-size:12px;margin-bottom:6px}}
.cnum{{font-weight:700;color:#0f172a}}
.cauthor{{color:#64748b}}
.cbody{{font-size:12.5px;line-height:1.6;color:#1e293b;word-break:break-word}}
.cmeta{{font-size:11px;color:#94a3b8;margin-top:6px;text-align:right}}
.cempty{{color:#64748b;font-size:13px;padding:24px;text-align:center}}
</style></head><body>
<div class="doc-pane"><div class="paper">{doc_body}</div></div>
<aside class="side-pane">
  <div class="side-head"><span>Word 原生批注（点击联动定位）</span><span class="side-count">{len(comments)} 条</span></div>
  <div class="side-list">{comments_body}</div>
</aside>
<script>
function focusComment(cid, fromSide){{
  document.querySelectorAll('.cmark.active,.ccard.active').forEach(el=>el.classList.remove('active'));
  const card = document.getElementById('comment-' + cid);
  if(card){{ card.classList.add('active'); if(!fromSide) card.scrollIntoView({{behavior:'smooth',block:'center'}}); }}
  const marks = document.querySelectorAll('[data-cid="' + CSS.escape(cid) + '"]');
  let firstDoc = null;
  marks.forEach(el=>{{ if(!el.classList.contains('ccard')){{ el.classList.add('active'); if(!firstDoc) firstDoc = el; }} }});
  if(fromSide && firstDoc) firstDoc.scrollIntoView({{behavior:'smooth',block:'center'}});
}}
document.addEventListener('click', e=>{{
  const target = e.target.closest('[data-cid]');
  if(!target) return;
  focusComment(target.getAttribute('data-cid'), target.classList.contains('ccard'));
}});
</script></body></html>"""


def _onlyoffice_env() -> dict[str, Any]:
    doc_server = (
        os.environ.get("ONLYOFFICE_DOCUMENT_SERVER_URL", "").strip()
        or os.environ.get("ONLYOFFICE_SERVER_ADDRESS", "").strip()
    ).rstrip("/")
    public_base = os.environ.get("ONLYOFFICE_PUBLIC_BASE_URL", "").strip().rstrip("/")
    jwt_secret = os.environ.get("ONLYOFFICE_JWT_SECRET", "").strip()
    api_prefix = os.environ.get(
        "ONLYOFFICE_API_PREFIX", "/agent/skill-packages/shield-review/local-api"
    ).strip()
    if api_prefix and not api_prefix.startswith("/"):
        api_prefix = "/" + api_prefix
    api_prefix = api_prefix.rstrip("/")
    default_mode = os.environ.get("ONLYOFFICE_DEFAULT_MODE", "view").strip().lower()
    if default_mode not in ("view", "review"):
        default_mode = "view"
    return {
        "document_server_url": doc_server,
        "public_base_url": public_base,
        "jwt_secret": jwt_secret,
        "jwt_enabled": bool(jwt_secret),
        "api_prefix": api_prefix,
        "default_mode": default_mode,
        "enabled": bool(doc_server and public_base),
    }


def _b64url_encode(raw: bytes) -> str:
    return base64.urlsafe_b64encode(raw).rstrip(b"=").decode("ascii")


def _sign_hs256_jwt(payload: dict[str, Any], secret: str) -> str:
    header_b64 = _b64url_encode(
        json.dumps({"alg": "HS256", "typ": "JWT"}, separators=(",", ":")).encode("utf-8")
    )
    payload_b64 = _b64url_encode(
        json.dumps(payload, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    )
    signing_input = f"{header_b64}.{payload_b64}".encode("ascii")
    sig = hmac.new(secret.encode("utf-8"), signing_input, hashlib.sha256).digest()
    return f"{header_b64}.{payload_b64}.{_b64url_encode(sig)}"


def _normalize_finding(raw: dict[str, Any]) -> dict[str, Any]:
    tag = str(raw.get("tag") or "【跨章冲突】").strip()
    severity, severity_label = TAG_TO_SEVERITY.get(tag, ("high", "高危冲突"))

    comment_text = str(raw.get("comment_text") or "").strip()
    opinion = str(raw.get("opinion") or "").strip()
    action_required = str(raw.get("action_required") or "").strip()
    if comment_text and (not opinion or not action_required):
        m_op = re.search(r"审查意见[：:]\s*(.*?)(?:\n处理要求[：:]|$)", comment_text, re.DOTALL)
        m_act = re.search(r"处理要求[：:]\s*(.*)$", comment_text, re.DOTALL)
        if not opinion and m_op:
            opinion = m_op.group(1).strip()
        if not action_required and m_act:
            action_required = m_act.group(1).strip()
    if not opinion:
        opinion = comment_text

    target_part = str(raw.get("target_part") or "word/document.xml")
    anchor_kind = str(raw.get("anchor_kind") or "paragraph")
    para_idx = raw.get("anchor_para_idx")
    tbl_coords = raw.get("anchor_table_coords")
    if anchor_kind == "header" or "header" in target_part:
        section = f"文档页眉 ({target_part})"
    elif anchor_kind == "table_cell" and isinstance(tbl_coords, (list, tuple)) and len(tbl_coords) >= 3:
        section = f"表格 T{int(tbl_coords[0]) + 1} · 第 {int(tbl_coords[1]) + 1} 行 第 {int(tbl_coords[2]) + 1} 列"
    elif isinstance(para_idx, int):
        section = f"正文第 {para_idx + 1} 段"
    else:
        section = "正文"

    refs_seen: list[str] = []
    for m in STANDARD_REF_RE.finditer(f"{raw.get('title', '')} {opinion} {action_required}"):
        tok = re.sub(r"\s+", " ", m.group(0)).strip()
        if tok not in refs_seen:
            refs_seen.append(tok)

    return {
        "comment_id": str(raw.get("comment_id", "")),
        "finding_id": str(raw.get("finding_id", "")),
        "source_layer": str(raw.get("source_layer", "L1")),
        "tag": tag,
        "severity": severity,
        "severity_label": severity_label,
        "title": str(raw.get("title", "")).strip() or "未命名缺陷",
        "author": str(raw.get("author", "")),
        "section": section,
        "anchor_kind": anchor_kind,
        "target_part": target_part,
        "anchor_para_idx": para_idx,
        "anchor_table_coords": tbl_coords,
        "anchor_text": str(raw.get("anchor_text", "")).strip(),
        "opinion": opinion,
        "action_required": action_required,
        "standard_refs": refs_seen[:8],
        "comment_text": comment_text,
        "fallback_note": str(raw.get("fallback_note", "")),
    }


def _build_summary(findings: list[dict[str, Any]], ver_meta: dict[str, Any]) -> dict[str, Any]:
    redline = sum(1 for f in findings if f["severity"] == "redline")
    high = sum(1 for f in findings if f["severity"] == "high")
    medium = sum(1 for f in findings if f["severity"] == "medium")
    low = sum(1 for f in findings if f["severity"] == "low")
    l1_count = sum(1 for f in findings if f["source_layer"] == "L1")
    l2_count = sum(1 for f in findings if f["source_layer"] == "L2")

    if redline > 0:
        verdict = "BLOCKED"
        verdict_label = f"红线拦截（检出 {redline} 项红线否决，禁止签发）"
    elif (high + medium + low) > 0:
        verdict = "WARNING"
        verdict_label = f"需整改复核（检出 {high + medium + low} 项缺陷）"
    else:
        verdict = "PASS"
        verdict_label = "审查通过（未检出红线与显著缺陷）"

    ooxml_ok = bool(
        ver_meta.get("zip_testzip_ok")
        and not ver_meta.get("xml_parse_errors")
        and not ver_meta.get("toc_or_p0_anchored_cids")
        and ver_meta.get("injected_verified_exact") == ver_meta.get("injected_expected")
    )
    return {
        "verdict": verdict,
        "verdict_label": verdict_label,
        "redline_count": redline,
        "high_count": high,
        "medium_count": medium,
        "low_count": low,
        "total_findings": len(findings),
        "l1_count": l1_count,
        "l2_count": l2_count,
        "ooxml_ok": ooxml_ok,
    }


def _write_json_atomic(path: Path, data: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f"{path.name}.{secrets.token_hex(4)}.tmp")
    tmp.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8")
    os.replace(str(tmp), str(path))


def _l1_only_runner_code() -> str:
    return (
        "import importlib.util, json, shutil, sys, time\n"
        "from pathlib import Path\n"
        "script_path, src_str, out_str, max_comments_str, reason = sys.argv[1:6]\n"
        "spec = importlib.util.spec_from_file_location('shield_v3_mod', script_path)\n"
        "mod = importlib.util.module_from_spec(spec)\n"
        "sys.modules['shield_v3_mod'] = mod\n"
        "spec.loader.exec_module(mod)\n"
        "t0 = time.perf_counter()\n"
        "src = Path(src_str); out_dir = Path(out_str); out_dir.mkdir(parents=True, exist_ok=True)\n"
        "backup = out_dir / f'{src.stem}_backup_raw.docx'\n"
        "if not backup.exists(): shutil.copy2(src, backup)\n"
        "tp0 = time.perf_counter()\n"
        "parsed = mod.parse_docx_structure(src)\n"
        "domain_info = mod.classify_engineering_domain(parsed)\n"
        "t_parse = round(time.perf_counter() - tp0, 3)\n"
        "tl1 = time.perf_counter()\n"
        "l1 = mod.run_layer1_rules(parsed, domain_info)\n"
        "t_l1 = round(time.perf_counter() - tl1, 3)\n"
        "merged = mod.merge_and_dedup_findings(l1, [], max_total=int(max_comments_str))\n"
        "dst = out_dir / f'{src.stem}_专家审稿版.docx'\n"
        "tl3 = time.perf_counter()\n"
        "inj = mod.inject_ooxml_universal(src, dst, parsed, merged, purge_existing=True)\n"
        "ver = mod.verify_ooxml_universal(dst, parsed, inj)\n"
        "t_l3 = round(time.perf_counter() - tl3, 3)\n"
        "doc_res = {\n"
        "  'source_docx': str(src), 'backup_raw_docx': str(backup), 'output_docx': str(dst),\n"
        "  'filename': src.name, 'cover_title': parsed.cover_title,\n"
        "  'domain_classification': domain_info,\n"
        "  'xiaozhi_kb': {'enabled': False, 'reason': reason},\n"
        "  'doc_stats': {'paragraphs': len(parsed.paragraphs), 'toc_paragraphs': sum(1 for p in parsed.paragraphs if p.is_toc), 'tables': len(parsed.tables), 'headers': {k: v for k, v in parsed.headers.items() if v}, 'non_toc_chars': parsed.non_toc_char_count},\n"
        "  'timings_sec': {'parse': t_parse, 'layer1_rules': t_l1, 'layer2_llm': 0.0, 'layer3_ooxml': t_l3, 'total': round(time.perf_counter() - t0, 3)},\n"
        "  'llm_stats': {'mode': reason, 'degraded': (reason != 'l1_only_requested'), 'calls_count': 0, 'wall_elapsed_sec': 0.0, 'total_tokens': 0, 'coverage': {'strategy': reason, 'chunks_audited': 0, 'chunks_total': 0, 'char_coverage_pct': 0.0, 'table_coverage_pct': 0.0}},\n"
        "  'counts': {'layer1_raw': len(l1), 'layer2_raw': 0, 'merged_final': len(merged), 'purged_preexisting': inj['purged_preexisting_comments']},\n"
        "  'ooxml_verification': ver,\n"
        "  'findings': inj['injected_records'],\n"
        "}\n"
        "ledger = {'generated_at': mod._now_iso(), 'total_elapsed_sec': doc_res['timings_sec']['total'], 'documents_count': 1, 'documents': [doc_res]}\n"
        "mod._write_json(out_dir / 'review_ledger.json', ledger)\n"
        "print(f'[UniversalShieldV3:L1] Done in {doc_res[\"timings_sec\"][\"total\"]}s comments={len(merged)}')\n"
    )


def _build_revision_items_from_findings(
    findings: list[dict[str, Any]],
) -> list[dict[str, Any]]:
    """Derive human-style Track Changes items from structured Shield V3 findings.

    - Findings carrying explicit structured `{old_code, new_code}` (or
      `suggested_replacement`) emit minimal <w:del>/<w:ins> revisions + paired
      comment bubbles without reverse-parsing localized Chinese titles.
    - All other findings become anchored comment-only bubbles (never blindly
      altering design parameters).
    """
    items: list[dict[str, Any]] = []
    for f in findings:
        anchor = str(f.get("anchor_text") or "").strip()
        if not anchor or len(anchor) < 3:
            continue
        title = str(f.get("title") or "").strip()
        tag = str(f.get("tag") or "").strip()
        comment = str(f.get("comment_text") or title).strip()
        if tag and not comment.startswith(tag):
            comment = f"{tag}{comment}"
        para_hint = f.get("anchor_para_idx")
        if not isinstance(para_hint, int):
            para_hint = None

        old_target = anchor
        new_target: str | None = None
        old_code = str(f.get("old_code") or "").strip()
        new_code = str(f.get("new_code") or "").strip()
        suggested = str(f.get("suggested_replacement") or "").strip()
        if old_code and new_code and old_code in anchor:
            old_target = old_code
            new_target = new_code
        elif suggested:
            new_target = suggested
        items.append(
            {
                "old": old_target,
                "new": new_target,
                "comment": comment,
                "author": str(f.get("author") or "十四局AI审稿"),
                "para_hint": para_hint,
            }
        )
    return items


def _generate_revised_docx(
    script_path: Path,
    input_docx: Path,
    revised_dst: Path,
    findings: list[dict[str, Any]],
) -> dict[str, Any]:
    tc_script = script_path.parent / "docx_track_changes.py"
    if not tc_script.is_file():
        return {"ok": False, "error": f"docx_track_changes.py not found next to {script_path}"}
    items_raw = _build_revision_items_from_findings(findings)
    if not items_raw:
        return {"ok": False, "error": "no revisable findings"}
    import importlib.util

    spec = importlib.util.spec_from_file_location("docx_track_changes_mod", str(tc_script))
    if spec is None or spec.loader is None:
        return {"ok": False, "error": "failed to load docx_track_changes.py"}
    mod = importlib.util.module_from_spec(spec)
    sys.modules["docx_track_changes_mod"] = mod
    spec.loader.exec_module(mod)
    rev_items = [
        mod.RevisionItem(
            old=it["old"],
            new=it["new"],
            comment=it["comment"],
            author=it["author"],
            para_hint=it["para_hint"],
        )
        for it in items_raw
    ]
    report = mod.apply_track_changes(input_docx, revised_dst, rev_items)
    report["ok"] = True
    return report


def _execute_shield_review(
    review_id: str,
    review_dir: Path,
    input_docx: Path,
    orig_filename: str,
    engineering_type: str,
    mode: str,
    options: dict[str, Any],
) -> dict[str, Any]:
    created_at = options.get("created_at") or _now_iso()
    t0 = time.perf_counter()
    out_dir = review_dir / "out"
    out_dir.mkdir(parents=True, exist_ok=True)
    result_path = review_dir / "result.json"

    script_path = _resolve_shield_script()
    if script_path is None:
        fail_doc = {
            "review_id": review_id,
            "status": "failed",
            "error": "未找到 universal_shield_v3.py（请检查 SHIELD_V3_SCRIPT 环境变量或部署路径）",
            "filename": orig_filename,
            "requested_engineering_type": engineering_type,
            "created_at": created_at,
            "completed_at": _now_iso(),
            "elapsed_sec": round(time.perf_counter() - t0, 3),
        }
        _write_json_atomic(result_path, fail_doc)
        return fail_doc

    worker_py = _resolve_worker_python()
    token_cfg = _resolve_token_cfg()
    xiaozhi_db = _resolve_xiaozhi_db()
    max_comments = int(options.get("max_comments") or 32)
    max_comments = max(1, min(100, max_comments))

    force_l1 = (
        mode == "l1_only"
        or os.environ.get("SHIELD_V3_L1_ONLY", "").strip().lower() in ("1", "true", "yes")
        or token_cfg is None
    )

    if force_l1:
        reason = (
            "l1_only_requested"
            if mode == "l1_only"
            else ("l1_only_env" if token_cfg is not None else "l1_only_no_token_cfg")
        )
        cmd = [
            worker_py,
            "-c",
            _l1_only_runner_code(),
            str(script_path),
            str(input_docx),
            str(out_dir),
            str(max_comments),
            reason,
        ]
        effective_mode = "l1_only"
    else:
        cmd = [
            worker_py,
            str(script_path),
            str(input_docx),
            "--out-dir",
            str(out_dir),
            "--token-cfg",
            str(token_cfg),
            "--max-comments",
            str(max_comments),
        ]
        if options.get("no_xiaozhi") or os.environ.get("SHIELD_V3_NO_XIAOZHI", "").strip().lower() in ("1", "true", "yes"):
            cmd.append("--no-xiaozhi")
        elif xiaozhi_db is not None:
            cmd.extend(["--xiaozhi-db", str(xiaozhi_db)])
        if options.get("workers"):
            cmd.extend(["--workers", str(max(1, min(16, int(options["workers"]))))])
        if options.get("chunk_chars"):
            cmd.extend(["--chunk-chars", str(max(4000, min(60000, int(options["chunk_chars"]))))])
        if options.get("max_chunks") is not None:
            cmd.extend(["--max-chunks", str(max(0, min(64, int(options["max_chunks"]))))])
        effective_mode = "full"

    timeout_sec = _review_timeout_sec()
    try:
        proc = subprocess.run(
            cmd,
            cwd=str(review_dir),
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout_sec,
            check=False,
        )
    except subprocess.TimeoutExpired:
        fail_doc = {
            "review_id": review_id,
            "status": "failed",
            "error": f"Shield V3 审稿执行超时（>{timeout_sec}s）",
            "filename": orig_filename,
            "requested_engineering_type": engineering_type,
            "mode": effective_mode,
            "created_at": created_at,
            "completed_at": _now_iso(),
            "elapsed_sec": round(time.perf_counter() - t0, 3),
        }
        _write_json_atomic(result_path, fail_doc)
        return fail_doc
    except Exception as exc:
        fail_doc = {
            "review_id": review_id,
            "status": "failed",
            "error": f"启动 Shield V3 进程失败: {exc}",
            "filename": orig_filename,
            "requested_engineering_type": engineering_type,
            "mode": effective_mode,
            "created_at": created_at,
            "completed_at": _now_iso(),
            "elapsed_sec": round(time.perf_counter() - t0, 3),
        }
        _write_json_atomic(result_path, fail_doc)
        return fail_doc

    log_path = review_dir / "shield_v3.log"
    log_path.write_text(
        f"CMD: {' '.join(cmd)}\nEXIT: {proc.returncode}\n--- STDOUT ---\n{proc.stdout}\n--- STDERR ---\n{proc.stderr}\n",
        encoding="utf-8",
    )

    if proc.returncode != 0:
        err_tail = (proc.stderr.strip() or proc.stdout.strip() or f"exit code {proc.returncode}")[-1200:]
        fail_doc = {
            "review_id": review_id,
            "status": "failed",
            "error": f"Shield V3 审稿执行失败 (exit={proc.returncode}): {err_tail}",
            "filename": orig_filename,
            "requested_engineering_type": engineering_type,
            "mode": effective_mode,
            "created_at": created_at,
            "completed_at": _now_iso(),
            "elapsed_sec": round(time.perf_counter() - t0, 3),
        }
        _write_json_atomic(result_path, fail_doc)
        return fail_doc

    ledger_path = out_dir / "review_ledger.json"
    if not ledger_path.is_file():
        fail_doc = {
            "review_id": review_id,
            "status": "failed",
            "error": "Shield V3 未生成 review_ledger.json",
            "filename": orig_filename,
            "requested_engineering_type": engineering_type,
            "mode": effective_mode,
            "created_at": created_at,
            "completed_at": _now_iso(),
            "elapsed_sec": round(time.perf_counter() - t0, 3),
        }
        _write_json_atomic(result_path, fail_doc)
        return fail_doc

    ledger = json.loads(ledger_path.read_text(encoding="utf-8"))
    docs = ledger.get("documents") or []
    if not docs:
        fail_doc = {
            "review_id": review_id,
            "status": "failed",
            "error": "review_ledger.json 缺少 documents[0]",
            "filename": orig_filename,
            "requested_engineering_type": engineering_type,
            "mode": effective_mode,
            "created_at": created_at,
            "completed_at": _now_iso(),
            "elapsed_sec": round(time.perf_counter() - t0, 3),
        }
        _write_json_atomic(result_path, fail_doc)
        return fail_doc

    doc_res = docs[0]
    output_docx_src = Path(str(doc_res.get("output_docx") or ""))
    if not output_docx_src.is_file():
        candidates = sorted(out_dir.glob("*_专家审稿版.docx"))
        if candidates:
            output_docx_src = candidates[0]

    annotated_dst = review_dir / "annotated.docx"
    annotated_sha256 = ""
    annotated_size = 0
    if output_docx_src.is_file():
        shutil.copy2(output_docx_src, annotated_dst)
        raw_bytes = annotated_dst.read_bytes()
        annotated_size = len(raw_bytes)
        annotated_sha256 = hashlib.sha256(raw_bytes).hexdigest()

    orig_stem = Path(orig_filename).stem or "方案"
    annotated_filename = f"{orig_stem}_专家审稿版.docx"

    normalized_findings = [_normalize_finding(f) for f in (doc_res.get("findings") or [])]

    revised_dst = review_dir / "revised.docx"
    revised_filename = f"{orig_stem}_修订审稿版.docx"
    revised_sha256 = ""
    revised_size = 0
    track_changes_meta: dict[str, Any] = {}
    try:
        raw_findings = doc_res.get("findings") or []
        tc_report = _generate_revised_docx(script_path, input_docx, revised_dst, raw_findings)
        track_changes_meta = tc_report
        if revised_dst.is_file():
            rev_bytes = revised_dst.read_bytes()
            revised_size = len(rev_bytes)
            revised_sha256 = hashlib.sha256(rev_bytes).hexdigest()
    except Exception as exc:
        track_changes_meta = {"ok": False, "error": str(exc)}
    ver_meta = doc_res.get("ooxml_verification") or {}
    summary = _build_summary(normalized_findings, ver_meta)
    domain_info = doc_res.get("domain_classification") or {}

    domain_mismatch_note = ""
    if engineering_type != "auto":
        detected = str(domain_info.get("domain") or "")
        has_deep_shaft = bool(domain_info.get("has_deep_shaft"))
        if engineering_type == "DEEP_SHAFT" and not has_deep_shaft:
            domain_mismatch_note = (
                f"用户指定工种「{ENGINEERING_TYPES.get(engineering_type, engineering_type)}」，"
                f"引擎自动识别为「{domain_info.get('domain_label') or detected}」（未检出 >40m 深竖井特征）。"
            )
        elif engineering_type != "DEEP_SHAFT" and detected and detected != engineering_type:
            domain_mismatch_note = (
                f"用户指定工种「{ENGINEERING_TYPES.get(engineering_type, engineering_type)}」，"
                f"引擎自动识别为「{domain_info.get('domain_label') or detected}」。"
            )

    result_doc: dict[str, Any] = {
        "review_id": review_id,
        "status": "completed",
        "engine": "universal_shield_v3",
        "mode": effective_mode,
        "filename": orig_filename,
        "cover_title": doc_res.get("cover_title") or orig_stem,
        "requested_engineering_type": engineering_type,
        "requested_engineering_label": ENGINEERING_TYPES.get(engineering_type, engineering_type),
        "domain_classification": domain_info,
        "domain_mismatch_note": domain_mismatch_note,
        "doc_stats": doc_res.get("doc_stats") or {},
        "timings_sec": doc_res.get("timings_sec") or {},
        "counts": doc_res.get("counts") or {},
        "llm_stats": doc_res.get("llm_stats") or {},
        "xiaozhi_kb": doc_res.get("xiaozhi_kb") or {},
        "ooxml_verification": ver_meta,
        "summary": summary,
        "findings": normalized_findings,
        "annotated_ready": annotated_dst.is_file(),
        "annotated_filename": annotated_filename,
        "annotated_size_bytes": annotated_size,
        "annotated_sha256": annotated_sha256,
        "annotated_download_url": f"api/reviews/{review_id}/annotated.docx",
        "revised_ready": revised_dst.is_file(),
        "revised_filename": revised_filename,
        "revised_size_bytes": revised_size,
        "revised_sha256": revised_sha256,
        "revised_download_url": f"api/reviews/{review_id}/revised.docx",
        "track_changes": track_changes_meta,
        "created_at": created_at,
        "completed_at": _now_iso(),
        "elapsed_sec": round(time.perf_counter() - t0, 3),
    }
    _write_json_atomic(result_path, result_doc)
    return result_doc


def _parse_multipart_form_data(content_type: str, body: bytes) -> tuple[dict[str, str], dict[str, tuple[str, bytes]]]:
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


def _load_review_record(work_dir: Path, review_id: str) -> tuple[Path, dict[str, Any]] | None:
    if not _validate_review_id(review_id):
        return None
    review_dir = work_dir / review_id
    if not _is_within_dir(work_dir, review_dir) or not review_dir.is_dir():
        return None
    result_path = review_dir / "result.json"
    if not result_path.is_file():
        return None
    try:
        data = json.loads(result_path.read_text(encoding="utf-8"))
        return review_dir, data
    except Exception:
        return None


def _list_reviews(work_dir: Path) -> list[dict[str, Any]]:
    items: list[dict[str, Any]] = []
    if not work_dir.is_dir():
        return items
    for entry in work_dir.iterdir():
        if not entry.is_dir() or not _validate_review_id(entry.name):
            continue
        result_path = entry / "result.json"
        if not result_path.is_file():
            continue
        try:
            data = json.loads(result_path.read_text(encoding="utf-8"))
        except Exception:
            continue
        summary = data.get("summary") or {}
        domain = data.get("domain_classification") or {}
        items.append(
            {
                "review_id": data.get("review_id") or entry.name,
                "status": data.get("status") or "unknown",
                "filename": data.get("filename") or "",
                "cover_title": data.get("cover_title") or data.get("filename") or entry.name,
                "mode": data.get("mode") or "full",
                "domain_label": domain.get("domain_label") or "",
                "verdict": summary.get("verdict") or "",
                "verdict_label": summary.get("verdict_label") or "",
                "redline_count": summary.get("redline_count", 0),
                "total_findings": summary.get("total_findings", 0),
                "annotated_ready": bool(data.get("annotated_ready")),
                "elapsed_sec": data.get("elapsed_sec", 0),
                "created_at": data.get("created_at") or "",
                "completed_at": data.get("completed_at") or "",
                "error": data.get("error") or "",
            }
        )
    items.sort(key=lambda x: x.get("created_at") or "", reverse=True)
    return items


class ShieldReviewHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, format: str, *args: Any) -> None:
        # quickAgent attaches stdout/stderr to /dev/null; keep logging quiet and non-blocking.
        return

    def _send_json(self, status: int, payload: Any) -> None:
        raw = json.dumps(payload, ensure_ascii=False).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(raw)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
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

    def _has_traversal_syntax(self, raw_path: str) -> bool:
        low = raw_path.lower()
        if ".." in raw_path or "\\" in raw_path or "%2e" in low or "%5c" in low or "%00" in low:
            return True
        decoded = urllib.parse.unquote(raw_path)
        if ".." in decoded or "\\" in decoded or "\x00" in decoded:
            return True
        return False

    def _read_body(self) -> tuple[bytes | None, str]:
        max_body = _max_upload_bytes() + 8 * 1024 * 1024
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
                data = self.rfile.read(size)
                chunks.append(data)
                self.rfile.read(2)  # trailing CRLF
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
        if self._has_traversal_syntax(raw_path):
            self._send_json(HTTPStatus.BAD_REQUEST, {"error": "非法路径请求"})
            return

        path = urllib.parse.unquote(raw_path)
        query = urllib.parse.parse_qs(parsed.query)
        work_dir = _get_work_dir()

        if path in ("/health", "/api/health"):
            oo = _onlyoffice_env()
            script = _resolve_shield_script()
            token_cfg = _resolve_token_cfg()
            payload = {
                "ok": True,
                "service": "shield-review",
                "version": "1.0.0",
                "shield_script_available": script is not None,
                "shield_script_name": script.name if script else None,
                "token_cfg_available": token_cfg is not None,
                "l1_only_forced": os.environ.get("SHIELD_V3_L1_ONLY", "").strip().lower() in ("1", "true", "yes"),
                "onlyoffice_enabled": oo["enabled"],
                "onlyoffice_document_server_configured": bool(oo["document_server_url"]),
                "onlyoffice_public_base_configured": bool(oo["public_base_url"]),
                "onlyoffice_jwt_enabled": oo["jwt_enabled"],
                "work_dir": str(work_dir),
            }
            if head_only:
                self._send_bytes(HTTPStatus.OK, "application/json; charset=utf-8", b"", head_only=True)
            else:
                self._send_json(HTTPStatus.OK, payload)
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
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "page/index.html missing"})
            return

        if path == "/api/reviews":
            reviews = _list_reviews(work_dir)
            self._send_json(HTTPStatus.OK, {"reviews": reviews, "total": len(reviews)})
            return

        m_single = re.fullmatch(r"/api/reviews/([^/]+)", path)
        if m_single:
            review_id = m_single.group(1)
            if not _validate_review_id(review_id):
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": "无效的 review_id"})
                return
            rec = _load_review_record(work_dir, review_id)
            if rec is None:
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "审稿记录不存在"})
                return
            _, data = rec
            self._send_json(HTTPStatus.OK, data)
            return

        m_docx = re.fullmatch(r"/api/reviews/([^/]+)/annotated\.docx", path)
        if m_docx:
            review_id = m_docx.group(1)
            if not _validate_review_id(review_id):
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": "无效的 review_id"})
                return
            rec = _load_review_record(work_dir, review_id)
            if rec is None:
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "审稿记录不存在"})
                return
            review_dir, data = rec
            annotated_path = review_dir / "annotated.docx"
            if not _is_within_dir(work_dir, annotated_path) or not annotated_path.is_file():
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "原生批注版 .docx 尚未生成或不存在"})
                return
            raw_docx = annotated_path.read_bytes()
            dl_name = _sanitize_filename(str(data.get("annotated_filename") or f"{review_id}_annotated.docx"))
            if not dl_name.lower().endswith(".docx"):
                dl_name += ".docx"
            encoded_name = urllib.parse.quote(dl_name, safe="")
            etag = f'"{hashlib.sha256(raw_docx).hexdigest()[:16]}"'
            self._send_bytes(
                HTTPStatus.OK,
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                raw_docx,
                extra_headers={
                    "Content-Disposition": f"attachment; filename=\"annotated.docx\"; filename*=UTF-8''{encoded_name}",
                    "ETag": etag,
                    "Accept-Ranges": "bytes",
                },
                head_only=head_only,
            )
            return

        m_rev = re.fullmatch(r"/api/reviews/([^/]+)/revised\.docx", path)
        if m_rev:
            review_id = m_rev.group(1)
            if not _validate_review_id(review_id):
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": "无效的 review_id"})
                return
            rec = _load_review_record(work_dir, review_id)
            if rec is None:
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "审稿记录不存在"})
                return
            review_dir, data = rec
            revised_path = review_dir / "revised.docx"
            if not _is_within_dir(work_dir, revised_path) or not revised_path.is_file():
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "原生修订版 .docx 尚未生成或不存在"})
                return
            raw_docx = revised_path.read_bytes()
            dl_name = _sanitize_filename(str(data.get("revised_filename") or f"{review_id}_revised.docx"))
            if not dl_name.lower().endswith(".docx"):
                dl_name += ".docx"
            encoded_name = urllib.parse.quote(dl_name, safe="")
            etag = f'"{hashlib.sha256(raw_docx).hexdigest()[:16]}"'
            self._send_bytes(
                HTTPStatus.OK,
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                raw_docx,
                extra_headers={
                    "Content-Disposition": f"attachment; filename=\"revised.docx\"; filename*=UTF-8''{encoded_name}",
                    "ETag": etag,
                    "Accept-Ranges": "bytes",
                },
                head_only=head_only,
            )
            return

        m_prev = re.fullmatch(r"/api/reviews/([^/]+)/preview-html", path)
        if m_prev:
            review_id = m_prev.group(1)
            if not _validate_review_id(review_id):
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": "无效的 review_id"})
                return
            rec = _load_review_record(work_dir, review_id)
            if rec is None:
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "审稿记录不存在"})
                return
            review_dir, data = rec
            annotated_path = review_dir / "annotated.docx"
            if not _is_within_dir(work_dir, annotated_path) or not annotated_path.is_file():
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "原生批注版 .docx 尚未生成"})
                return
            title = str(data.get("annotated_filename") or f"{review_id}_专家审稿版.docx")
            html_str = _render_annotated_docx_preview_html(annotated_path, title)
            self._send_bytes(
                HTTPStatus.OK,
                "text/html; charset=utf-8",
                html_str.encode("utf-8"),
                head_only=head_only,
            )
            return

        m_oo = re.fullmatch(r"/api/reviews/([^/]+)/onlyoffice-config", path)
        if m_oo:
            review_id = m_oo.group(1)
            if not _validate_review_id(review_id):
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": "无效的 review_id"})
                return
            rec = _load_review_record(work_dir, review_id)
            if rec is None:
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "审稿记录不存在"})
                return
            review_dir, data = rec
            annotated_path = review_dir / "annotated.docx"
            if not _is_within_dir(work_dir, annotated_path) or not annotated_path.is_file():
                self._send_json(HTTPStatus.NOT_FOUND, {"error": "原生批注版 .docx 尚未生成，无法打开 ONLYOFFICE 预览"})
                return

            oo = _onlyoffice_env()
            doc_server = oo["document_server_url"]
            public_base = oo["public_base_url"]
            if not public_base:
                cand_base = (query.get("public_base_url") or [""])[0].strip().rstrip("/")
                if cand_base and SAFE_HTTP_ORIGIN_RE.fullmatch(cand_base):
                    public_base = cand_base

            missing_env: list[str] = []
            if not doc_server:
                missing_env.append("ONLYOFFICE_DOCUMENT_SERVER_URL")
            if not public_base:
                missing_env.append("ONLYOFFICE_PUBLIC_BASE_URL")
            if missing_env:
                self._send_json(
                    HTTPStatus.OK,
                    {
                        "enabled": False,
                        "review_id": review_id,
                        "missing_env": missing_env,
                        "reason": f"ONLYOFFICE 在线预览尚未配置，请设置环境变量：{', '.join(missing_env)}",
                        "config": None,
                    },
                )
                return

            req_mode = ((query.get("mode") or [oo["default_mode"]])[0]).strip().lower()
            if req_mode not in ("view", "review"):
                req_mode = "view"

            req_variant = ((query.get("variant") or [""])[0]).strip().lower()
            use_revised = (
                (review_dir / "revised.docx").is_file()
                and (req_variant == "revised" or (req_variant == "" and req_mode == "review"))
            )
            target_file = (review_dir / "revised.docx") if use_revised else annotated_path
            target_endpoint = "revised.docx" if use_revised else "annotated.docx"

            api_prefix = oo["api_prefix"]
            req_prefix = (query.get("api_prefix") or [""])[0].strip()
            if req_prefix == "direct":
                api_prefix = ""

            doc_url = f"{public_base}{api_prefix}/api/reviews/{review_id}/{target_endpoint}"
            callback_url = f"{public_base}{api_prefix}/api/reviews/{review_id}/onlyoffice-callback"

            sha_hex = str(data.get("revised_sha256" if use_revised else "annotated_sha256") or "")
            if not sha_hex:
                sha_hex = hashlib.sha256(target_file.read_bytes()).hexdigest()
            doc_key = re.sub(r"[^0-9A-Za-z._=-]", "_", f"shield-{review_id}-{target_endpoint[:3]}-{sha_hex[:12]}")[:120]
            title = str(
                data.get("revised_filename" if use_revised else "annotated_filename")
                or f"{review_id}_{'修订审稿版' if use_revised else '专家审稿版'}.docx"
            )

            if req_mode == "review":
                editor_mode = "edit"
                permissions = {
                    "edit": False,
                    "review": True,
                    "comment": True,
                    "chat": False,
                    "download": True,
                    "print": True,
                    "copy": True,
                }
            else:
                editor_mode = "view"
                permissions = {
                    "edit": False,
                    "review": False,
                    "comment": False,
                    "chat": False,
                    "download": True,
                    "print": True,
                    "copy": True,
                }

            editor_config: dict[str, Any] = {
                "mode": editor_mode,
                "lang": "zh",
                "user": {"id": "shield-reviewer", "name": "方案审阅专家"},
                "customization": {
                    "comments": True,
                    "compactHeader": True,
                    "hideRightMenu": False,
                    "toolbarNoTabs": False,
                    "forcesave": False,
                },
            }
            if editor_mode == "edit":
                editor_config["callbackUrl"] = callback_url

            oo_config: dict[str, Any] = {
                "type": "desktop",
                "documentType": "word",
                "width": "100%",
                "height": "100%",
                "document": {
                    "fileType": "docx",
                    "key": doc_key,
                    "title": title,
                    "url": doc_url,
                    "permissions": permissions,
                },
                "editorConfig": editor_config,
            }

            jwt_secret = oo["jwt_secret"]
            if jwt_secret:
                now_ts = int(time.time())
                jwt_payload = dict(oo_config)
                jwt_payload["iat"] = now_ts
                jwt_payload["exp"] = now_ts + 3600
                oo_config["token"] = _sign_hs256_jwt(jwt_payload, jwt_secret)

            self._send_json(
                HTTPStatus.OK,
                {
                    "enabled": True,
                    "review_id": review_id,
                    "mode": req_mode,
                    "jwt_enabled": bool(jwt_secret),
                    "jwt_warning": (
                        ""
                        if jwt_secret
                        else "未设置 ONLYOFFICE_JWT_SECRET；若 Document Server 已开启强制 JWT 校验，预览会提示令牌无效，请补充该环境变量。"
                    ),
                    "document_server_url": doc_server,
                    "document_server_api_url": f"{doc_server}/web-apps/apps/api/documents/api.js",
                    "document_download_url": doc_url,
                    "config": oo_config,
                },
            )
            return

        self._send_json(HTTPStatus.NOT_FOUND, {"error": f"未知接口: {path}"})

    def do_POST(self) -> None:
        parsed = urllib.parse.urlsplit(self.path)
        raw_path = parsed.path
        if self._has_traversal_syntax(raw_path):
            self._send_json(HTTPStatus.BAD_REQUEST, {"error": "非法路径请求"})
            return

        path = urllib.parse.unquote(raw_path)
        query = urllib.parse.parse_qs(parsed.query)

        m_cb = re.fullmatch(r"/api/reviews/([^/]+)/onlyoffice-callback", path)
        if m_cb:
            review_id = m_cb.group(1)
            if not _validate_review_id(review_id):
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": 1})
                return
            _, _ = self._read_body()
            self._send_json(HTTPStatus.OK, {"error": 0})
            return

        if path != "/api/reviews":
            self._send_json(HTTPStatus.NOT_FOUND, {"error": f"未知 POST 接口: {path}"})
            return

        body, err = self._read_body()
        if body is None:
            self._send_json(HTTPStatus.REQUEST_ENTITY_TOO_LARGE, {"error": err})
            return

        ctype = self.headers.get("Content-Type", "").strip()
        filename = ""
        file_bytes = b""
        engineering_type = "auto"
        mode = "full"
        async_mode = ((query.get("async") or [""])[0]).strip().lower() in ("1", "true", "yes")
        options: dict[str, Any] = {}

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
            engineering_type = fields.get("engineering_type") or "auto"
            mode = (fields.get("mode") or "full").strip().lower()
            if fields.get("async", "").lower() in ("1", "true", "yes"):
                async_mode = True
            if fields.get("no_xiaozhi", "").lower() in ("1", "true", "yes"):
                options["no_xiaozhi"] = True
            for k in ("max_comments", "workers", "chunk_chars", "max_chunks"):
                if fields.get(k) and fields[k].isdigit():
                    options[k] = int(fields[k])
        elif ctype.lower().startswith("application/json") or (not ctype and body.lstrip().startswith(b"{")):
            try:
                data = json.loads(body.decode("utf-8"))
            except Exception as exc:
                self._send_json(HTTPStatus.BAD_REQUEST, {"error": f"解析 JSON 请求失败: {exc}"})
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
            engineering_type = str(data.get("engineering_type") or "auto")
            mode = str(data.get("mode") or "full").strip().lower()
            if data.get("async") is True:
                async_mode = True
            if data.get("no_xiaozhi") is True:
                options["no_xiaozhi"] = True
            for k in ("max_comments", "workers", "chunk_chars", "max_chunks"):
                if isinstance(data.get(k), int):
                    options[k] = data[k]
        else:
            self._send_json(
                HTTPStatus.UNSUPPORTED_MEDIA_TYPE,
                {"error": "请使用 multipart/form-data 或 application/json (content_base64) 上传 .docx"},
            )
            return

        if engineering_type not in ENGINEERING_TYPES:
            engineering_type = "auto"
        if mode not in ("full", "l1_only"):
            mode = "full"

        ok_docx, docx_err = _validate_docx_bytes(filename, file_bytes)
        if not ok_docx:
            self._send_json(HTTPStatus.BAD_REQUEST, {"error": docx_err})
            return

        clean_name = _sanitize_filename(filename)
        work_dir = _get_work_dir()
        review_id = f"rev_{datetime.now(timezone.utc).strftime('%Y%m%d_%H%M%S')}_{secrets.token_hex(4)}"
        review_dir = work_dir / review_id
        review_dir.mkdir(parents=True, exist_ok=True)

        input_docx = review_dir / clean_name
        input_docx.write_bytes(file_bytes)

        created_at = _now_iso()
        options["created_at"] = created_at

        initial_doc = {
            "review_id": review_id,
            "status": "running",
            "engine": "universal_shield_v3",
            "mode": mode,
            "filename": clean_name,
            "cover_title": Path(clean_name).stem,
            "requested_engineering_type": engineering_type,
            "requested_engineering_label": ENGINEERING_TYPES.get(engineering_type, engineering_type),
            "created_at": created_at,
            "annotated_ready": False,
        }
        _write_json_atomic(review_dir / "result.json", initial_doc)

        if async_mode:
            def _worker() -> None:
                try:
                    _execute_shield_review(
                        review_id, review_dir, input_docx, clean_name, engineering_type, mode, options
                    )
                finally:
                    with _ACTIVE_JOBS_LOCK:
                        _ACTIVE_JOBS.pop(review_id, None)

            t = threading.Thread(target=_worker, name=f"shield-{review_id}", daemon=True)
            with _ACTIVE_JOBS_LOCK:
                _ACTIVE_JOBS[review_id] = {"started_at": created_at, "filename": clean_name}
            t.start()
            self._send_json(HTTPStatus.ACCEPTED, initial_doc)
            return

        result = _execute_shield_review(
            review_id, review_dir, input_docx, clean_name, engineering_type, mode, options
        )
        status_code = HTTPStatus.OK if result.get("status") == "completed" else HTTPStatus.INTERNAL_SERVER_ERROR
        self._send_json(status_code, result)


class ShieldHTTPServer(ThreadingHTTPServer):
    allow_reuse_address = True
    daemon_threads = True


def _parse_bind() -> tuple[str, int]:
    bind_env = os.environ.get("BIND", "").strip()
    if bind_env and ":" in bind_env:
        host, port_s = bind_env.rsplit(":", 1)
        return host.strip("[]") or "127.0.0.1", int(port_s)
    port_s = os.environ.get("PORT", "18765").strip()
    return "127.0.0.1", int(port_s)


def main() -> None:
    host, port = _parse_bind()
    _get_work_dir()
    server = ShieldHTTPServer((host, port), ShieldReviewHandler)

    def _shutdown_handler(_signum: int, _frame: Any) -> None:
        threading.Thread(target=server.shutdown, daemon=True).start()

    signal.signal(signal.SIGTERM, _shutdown_handler)
    signal.signal(signal.SIGINT, _shutdown_handler)
    try:
        server.serve_forever(poll_interval=0.25)
    finally:
        server.server_close()


if __name__ == "__main__":
    main()
