#!/usr/bin/env python3
"""Read-only structured OOXML (.docx) inspector for 14ju engineering review.

Reuses accepted-view text helpers from docx_track_changes.py (single source of truth)
and performs zero disk writes. Standard-code grammar parsing is intentionally NOT
duplicated here; when --with-std-texts is passed, deduplicated story texts are emitted
for Rust to forward to rag-go's POST /api/v1/standards/check-batch (std_code_grammar.go).
"""

from __future__ import annotations

import argparse
import base64
import concurrent.futures
import datetime
import hashlib
import json
import os
import re
import sys
import tempfile
import time
import unicodedata
import urllib.error
import urllib.request
import zipfile
from pathlib import Path
from typing import Any

from lxml import etree

_SCRIPT_DIR = Path(__file__).resolve().parent
if str(_SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(_SCRIPT_DIR))

from docx_track_changes import (  # noqa: E402
    W,
    _para_accept_text,
    _run_visible_text,
    parse_xml_bytes,
    read_zip_member_safe,
)

A_NS = "http://schemas.openxmlformats.org/drawingml/2006/main"
MC_NS = "http://schemas.openxmlformats.org/markup-compatibility/2006"
WPS_NS = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape"
A = f"{{{A_NS}}}"
MC = f"{{{MC_NS}}}"
WPS = f"{{{WPS_NS}}}"

_HEADER_RE = re.compile(r"^word/header\d*\.xml$")
_FOOTER_RE = re.compile(r"^word/footer\d*\.xml$")
_COMMENTS_RE = re.compile(r"^word/comments\d*\.xml$")
_REVISION_PREVIEW_LIMIT = 10
_REVISION_PREVIEW_TEXT_MAX = 120
_MEDIA_RASTER_EXTS = (".png", ".jpg", ".jpeg", ".webp", ".bmp", ".tif", ".tiff")
_MEDIA_MIME_MAP = {
    ".png": "image/png",
    ".jpg": "image/jpeg",
    ".jpeg": "image/jpeg",
    ".webp": "image/webp",
    ".bmp": "image/bmp",
    ".tif": "image/tiff",
    ".tiff": "image/tiff",
}


def _detect_media_mime(data: bytes) -> str:
    if data.startswith(b"\x89PNG\r\n\x1a\n"):
        return "image/png"
    if data.startswith(b"\xff\xd8\xff"):
        return "image/jpeg"
    if len(data) >= 12 and data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        return "image/webp"
    if data[:2] == b"BM":
        return "image/bmp"
    if data[:4] in (b"II*\x00", b"MM\x00*"):
        return "image/tiff"
    return ""


def _ocr_docx_media_images(
    zf: zipfile.ZipFile,
    media_entries: list[dict[str, Any]],
) -> list[dict[str, Any]]:
    if os.environ.get("DOCX_MEDIA_OCR", "1").strip().lower() in ("0", "false", "no", "off"):
        return []
    targets = [
        m for m in media_entries
        if str(m.get("name") or "").lower().endswith(_MEDIA_RASTER_EXTS)
        and int(m.get("bytes") or 0) >= 4096
    ][:16]
    if not targets:
        return []
    anydoc_url = (
        os.environ.get("STD_ANYDOC_URL")
        or os.environ.get("ANYDOC_BASE_URL")
        or "http://127.0.0.1:18011"
    ).strip().rstrip("/")
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    try:
        with opener.open(urllib.request.Request(anydoc_url + "/health", method="GET"), timeout=0.4) as resp:
            if resp.status != 200:
                return []
    except Exception:
        return []

    api_key = (os.environ.get("ANYDOC_INTERNAL_API_KEY") or "").strip()
    cache_dir = Path(
        os.environ.get("DOCX_OCR_CACHE_DIR")
        or (Path(tempfile.gettempdir()) / "eng14ju_docx_glm_ocr_cache")
    )
    deadline = time.monotonic() + 12.0

    def _read_cache(sha: str) -> str | None:
        cp = cache_dir / (sha + ".txt")
        try:
            if cp.is_file():
                return cp.read_text(encoding="utf-8", errors="replace")
        except OSError:
            pass
        return None

    def _write_cache(sha: str, text: str) -> None:
        try:
            cache_dir.mkdir(parents=True, exist_ok=True)
            (cache_dir / (sha + ".txt")).write_text(text, encoding="utf-8")
        except OSError:
            pass

    def _post_image(data: bytes, fname: str, mime: str, sha: str, backend: str) -> tuple[int, str, str]:
        url = f"{anydoc_url}/v1/ocr/images?backend={backend}"
        headers = {
            "Content-Type": mime,
            "X-Document-Filename-B64": base64.b64encode(fname.encode("utf-8")).decode("ascii"),
        }
        if api_key:
            headers["X-AnyDoc-Internal-Key"] = api_key
        req = urllib.request.Request(url, data=data, headers=headers, method="POST")
        rem = max(0.5, min(8.0, deadline - time.monotonic()))
        try:
            with opener.open(req, timeout=rem) as resp:
                raw = resp.read(2 * 1024 * 1024).decode("utf-8", errors="replace")
                if resp.status != 200:
                    return resp.status, "", raw
        except urllib.error.HTTPError as e:
            try:
                err_raw = e.read(65536).decode("utf-8", errors="replace")
            except Exception:
                err_raw = ""
            return e.code, "", err_raw
        except Exception:
            return 0, "", ""
        try:
            obj = json.loads(raw)
        except Exception:
            return 502, "", ""
        if not isinstance(obj, dict) or obj.get("backend") != backend:
            return 502, "", ""
        if str((obj.get("image") or {}).get("sha256") or "") != sha:
            return 502, "", ""
        return 200, str(obj.get("text") or "").strip(), ""

    jobs: list[tuple[str, int, str, str, bytes]] = []
    for m in targets:
        name = str(m["name"])
        try:
            data = zf.read(name)
        except Exception:
            continue
        if len(data) < 4096:
            continue
        mime = _detect_media_mime(data) or _MEDIA_MIME_MAP.get(Path(name).suffix.lower(), "")
        if not mime:
            continue
        jobs.append((name, len(data), hashlib.sha256(data).hexdigest(), mime, data))
    if not jobs:
        return []

    def _run_one(item: tuple[str, int, str, str, bytes]) -> dict[str, Any] | None:
        name, sz, sha, mime, data = item
        if time.monotonic() >= deadline:
            return None
        cached = _read_cache(sha)
        if cached is not None:
            return {"name": name, "bytes": sz, "sha256": sha, "text": cached} if cached else None
        fname = Path(name).name
        st, txt, err_raw = _post_image(data, fname, mime, sha, "glm_ocr")
        if st == 200:
            _write_cache(sha, txt)
            return {"name": name, "bytes": sz, "sha256": sha, "text": txt} if txt else None
        if st == 422:
            err_obj: dict[str, Any] = {}
            try:
                parsed = json.loads(err_raw) if err_raw else {}
                if isinstance(parsed, dict):
                    err_obj = parsed
            except Exception:
                err_obj = {}
            detail = err_obj.get("detail") if isinstance(err_obj.get("detail"), dict) else {}
            code = str(err_obj.get("code") or detail.get("code") or "")
            if code == "ImageOCRNoText" or "ImageOCRNoText" in err_raw:
                _write_cache(sha, "")
                return None
            if (err_obj.get("truncated") or detail.get("truncated")) and time.monotonic() < deadline:
                st2, txt2, _ = _post_image(data, fname, mime, sha, "rapidocr")
                if st2 == 200:
                    _write_cache(sha, txt2)
                    return {"name": name, "bytes": sz, "sha256": sha, "text": txt2} if txt2 else None
        return None

    results: list[dict[str, Any]] = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
        futs = [pool.submit(_run_one, item) for item in jobs]
        for fut in futs:
            rem = max(0.0, deadline - time.monotonic())
            try:
                res = fut.result(timeout=rem)
                if res:
                    results.append(res)
            except Exception:
                continue
    return results
_HEADING_NUM_RE = re.compile(r"^(?:第[一二三四五六七八九十\d]+[章部分节]|[1-9]\d*(?:\.\d+){0,2}[\.\s])\s*\S")
_KEY_SECTION_RULES: list[tuple[str, tuple[str, ...]]] = [
    ("工程概况", ("工程概况", "施工条件", "工程地质", "周边环境")),
    ("编制依据", ("编制依据", "规范", "法规", "技术标准")),
    ("施工计划", ("进度计划", "施工计划", "工期", "关键线路")),
    ("施工工艺", ("施工工艺", "施工方法", "施工程序", "浇筑", "开挖", "支护")),
    ("脚手架与模板", ("脚手架", "模板", "承重架", "作业架", "连墙件", "三角架")),
    ("资源与设备", ("机械设备", "设备配置", "人员配置", "劳动力", "备用电源", "发电机")),
    ("质量与验收", ("质量保证", "验收标准", "质量控制", "检测", "试验段", "保护层")),
    ("安全与应急", ("安全保证", "安全措施", "风险辨识", "应急预案", "应急处置", "有限空间")),
    ("强制性条文", ("强制性条文", "强条")),
    ("计算书与附件", ("计算书", "附件", "受力计算", "附图")),
]

# China 31 provincial-level divisions: (canonical_full_name, short_label_only_after_explicit_key)
_CHINA_PROVINCES: tuple[tuple[str, str], ...] = (
    ("黑龙江省", "黑龙江"),
    ("内蒙古自治区", "内蒙古"),
    ("广西壮族自治区", "广西"),
    ("西藏自治区", "西藏"),
    ("宁夏回族自治区", "宁夏"),
    ("新疆维吾尔自治区", "新疆"),
    ("北京市", "北京"),
    ("天津市", "天津"),
    ("上海市", "上海"),
    ("重庆市", "重庆"),
    ("河北省", "河北"),
    ("山西省", "山西"),
    ("辽宁省", "辽宁"),
    ("吉林省", "吉林"),
    ("江苏省", "江苏"),
    ("浙江省", "浙江"),
    ("安徽省", "安徽"),
    ("福建省", "福建"),
    ("江西省", "江西"),
    ("山东省", "山东"),
    ("河南省", "河南"),
    ("湖北省", "湖北"),
    ("湖南省", "湖南"),
    ("广东省", "广东"),
    ("海南省", "海南"),
    ("四川省", "四川"),
    ("贵州省", "贵州"),
    ("云南省", "云南"),
    ("陕西省", "陕西"),
    ("甘肃省", "甘肃"),
    ("青海省", "青海"),
)

_PROVINCE_LABEL_RE = re.compile(
    r"(?:工程地点|建设地点|项目地点|施工地点|工程位置|建设位置|所在省份|所在省区|所属省份|项目地址|工程地址)\s*[:：|]?\s*([^\n。；;]{2,80})"
)
_QUOTED_TITLE_STRIP_RE = re.compile(r"《[^《》]*》")
_LOCAL_STD_CODE_STRIP_RE = re.compile(r"(?i)\bDB\d{2,4}(?:\s*[/／]\s*T)?\s*[-—–－]?\s*\d[\d.\-/—–－]*")
_COMPANY_NAME_STRIP_RE = re.compile(r"[\u4e00-\u9fff]{2,20}(?:有限公司|集团公司|股份公司|工程局|勘测设计院|设计研究院|监理公司|建设集团)")
_SPECIAL_ZONE_RE = re.compile(
    r"(?:中国[（(][\u4e00-\u9fff]{2,6}[)）])?自由贸易试验区|海南自由贸易港|浦东新区|雄安新区|横琴粤澳深度合作区|前海深港现代服务业合作区|临港新片区|自贸区|自贸港"
)
_SECTOR_LABEL_RE = re.compile(
    r"(?:工程类别|工程类型|专业类别|项目类型|所属行业|行业类别|工程性质)\s*[:：|]?\s*([^\n。；;]{2,60})"
)
_SECTOR_KEYWORDS: tuple[tuple[str, tuple[str, ...]], ...] = (
    ("railway", ("高速铁路", "普速铁路", "客运专线", "铁路工程", "铁路桥梁", "铁路隧道", "铁路站房", "城际铁路", "国家铁路")),
    ("highway_waterway", ("高速公路", "公路工程", "水运工程", "港口工程", "航道工程", "船闸工程", "公路桥梁", "公路隧道", "国省干线")),
    ("electric_power", ("抽水蓄能", "水电工程", "水力发电", "电力工程", "变电站", "输电线路", "特高压", "风电工程", "光伏发电", "火力发电", "核电工程", "新能源发电")),
    ("water_resources", ("水利工程", "水利枢纽", "水库工程", "堤防工程", "引调水", "灌区工程", "河道治理", "防洪排涝", "泵站工程")),
    ("housing_municipal", ("房屋建筑", "房建工程", "住宅工程", "市政公用", "市政工程", "城市轨道交通", "地铁工程", "综合管廊", "污水处理", "给排水工程", "城市道路", "工业与民用建筑")),
)
_ISO_DATE_BODY = r"((?:19|20)\d{2})\s*[-年/.]\s*(\d{1,2})\s*[-月/.]\s*(\d{1,2})\s*日?"
_START_DATE_RE = re.compile(r"(?:计划开工(?:日期|时间)?|开工日期|开工时间)\s*[:：|]?\s*" + _ISO_DATE_BODY)
_END_DATE_RE = re.compile(r"(?:计划竣工(?:日期|时间)?|计划完工(?:日期|时间)?|竣工日期|竣工时间|完工日期)\s*[:：|]?\s*" + _ISO_DATE_BODY)
_RANGE_DATE_RE = re.compile(
    r"(?:工期|施工期|计划工期)\s*(?:自|为|从|:|：)?\s*" + _ISO_DATE_BODY + r"\s*(?:至|到|~|—|–|－|-)\s*" + _ISO_DATE_BODY
)
_CTX_EXCLUDED_HEADINGS = ("编制依据", "引用标准", "技术标准", "规范清单", "标准规范", "法律法规", "参考标准")
_CTX_TARGET_HEADINGS = ("工程概况", "项目概况", "施工计划", "进度计划", "工程地点", "建设地点", "工期安排")
_CTX_TABLE_KEYS = ("工程地点", "建设地点", "项目地点", "所在省份", "工程类型", "工程类别", "专业类别", "计划开工", "计划竣工", "工期", "开工日期", "竣工日期")
_CTX_TABLE_EXCLUDED_KEYS = ("编制依据", "标准号", "标准编号", "规范名称", "图集编号", "法规名称")
_PRIORITY_STD_LINE_KWS = (
    "工程概况", "施工条件", "工程地质", "周边环境",
    "编制依据", "规范", "法规", "技术标准",
    "进度计划", "施工计划", "工期", "关键线路", "开工", "竣工",
    "施工工艺", "施工方法", "施工程序", "浇筑", "开挖", "支护",
    "脚手架", "模板", "承重架", "作业架", "连墙件", "三角架",
    "机械设备", "设备配置", "人员配置", "劳动力", "备用电源", "发电机",
    "强制性条文", "强条",
    "淘汰", "禁用", "禁止使用", "限制使用", "工法", "定额", "图集",
    "工程地点", "建设地点", "自贸", "会议纪要", "请示", "批复", "联系函", "复函", "函〔", "函[",
)


def _format_iso_date(y_s: str, m_s: str, d_s: str) -> str:
    try:
        return datetime.date(int(y_s), int(m_s), int(d_s)).isoformat()
    except ValueError:
        return ""


def _match_province_full(text: str) -> str:
    for full, _ in _CHINA_PROVINCES:
        if full in text:
            return full
    return ""


def _match_province_after_label(text: str) -> str:
    full = _match_province_full(text)
    if full:
        return full
    for full, short in _CHINA_PROVINCES:
        if re.match(r"^\s*" + re.escape(short) + r"(?:省|市|自治区|回族|维吾尔|壮族|[\u4e00-\u9fff]{1,6}(?:市|县|区|州|盟)|$)", text):
            return full
    return ""


def _match_sector(text: str) -> str:
    hits: list[str] = []
    for sector_code, kws in _SECTOR_KEYWORDS:
        if any(k in text for k in kws):
            hits.append(sector_code)
    if len(hits) == 1:
        return hits[0]
    return ""


def _sanitize_context_line(text: str) -> str:
    cleaned = _QUOTED_TITLE_STRIP_RE.sub(" ", text)
    cleaned = _LOCAL_STD_CODE_STRIP_RE.sub(" ", cleaned)
    return cleaned


def _extract_project_context(
    body_paras: list[dict[str, Any]],
    tables: list[dict[str, Any]],
) -> dict[str, str]:
    """Deterministically extract project identity metadata without inferring from 编制依据 or local codes."""
    ctx_lines: list[str] = []
    in_excluded = False
    in_target = False
    for idx, p in enumerate(body_paras):
        txt = (p.get("text") or "").strip()
        if not txt:
            continue
        style = str(p.get("style") or "")
        is_heading = (
            style.lower().startswith(("heading", "标题"))
            or style in ("1", "2", "3", "4")
            or (
                len(txt) <= 60
                and not txt.endswith(("。", "；", ";"))
                and bool(
                    _HEADING_NUM_RE.match(txt)
                    or re.match(r"^(?:[一二三四五六七八九十]+[、.]|[（(][一二三四五六七八九十]+[)）])\s*\S", txt)
                )
            )
        )
        if is_heading and len(txt) <= 60:
            if any(k in txt for k in _CTX_EXCLUDED_HEADINGS):
                in_excluded = True
                in_target = False
                continue
            if any(k in txt for k in _CTX_TARGET_HEADINGS):
                in_target = True
                in_excluded = False
                continue
            if in_target or in_excluded:
                in_target = False
                in_excluded = False
        if in_excluded:
            continue
        if idx < 60 or in_target:
            ctx_lines.append(txt)

    # Also collect structured key-value lines from front tables (first 3) and overview/schedule tables.
    for t_pos, tbl in enumerate(tables):
        rows = tbl.get("rows") or []
        if not rows:
            continue
        head_blob = " ".join(" ".join(str(c) for c in r) for r in rows[:3])
        if any(ek in head_blob for ek in _CTX_TABLE_EXCLUDED_KEYS):
            continue
        if t_pos >= 3 and not any(tk in head_blob for tk in _CTX_TABLE_KEYS):
            continue
        for row in rows[:40]:
            cells = [str(c).strip() for c in row if str(c).strip()]
            if not cells:
                continue
            for ci in range(len(cells)):
                if ci + 1 < len(cells) and any(tk in cells[ci] for tk in _CTX_TABLE_KEYS) and len(cells[ci]) <= 24:
                    ctx_lines.append(f"{cells[ci]}：{cells[ci + 1]}")
            ctx_lines.append(" | ".join(cells))

    province = ""
    special_zone = ""
    sector = ""
    planned_start = ""
    planned_end = ""

    # Pass 1: explicit labeled fields win (highest precision).
    for raw in ctx_lines:
        clean = _sanitize_context_line(raw)
        if not province:
            for m in _PROVINCE_LABEL_RE.finditer(clean):
                p = _match_province_after_label(m.group(1))
                if p:
                    province = p
                    break
        if not special_zone:
            zm = _SPECIAL_ZONE_RE.search(clean)
            if zm:
                special_zone = zm.group(0)
        if not sector:
            for m in _SECTOR_LABEL_RE.finditer(clean):
                val = _COMPANY_NAME_STRIP_RE.sub(" ", m.group(1))
                sec = _match_sector(val)
                if sec:
                    sector = sec
                    break
        if not planned_start:
            sm = _START_DATE_RE.search(clean)
            if sm:
                planned_start = _format_iso_date(sm.group(1), sm.group(2), sm.group(3))
        if not planned_end:
            em = _END_DATE_RE.search(clean)
            if em:
                planned_end = _format_iso_date(em.group(1), em.group(2), em.group(3))
        if not (planned_start and planned_end):
            rm = _RANGE_DATE_RE.search(clean)
            if rm:
                if not planned_start:
                    planned_start = _format_iso_date(rm.group(1), rm.group(2), rm.group(3))
                if not planned_end:
                    planned_end = _format_iso_date(rm.group(4), rm.group(5), rm.group(6))

    # Pass 2: conservative full-name fallback for province & unambiguous sector from overview prose.
    if not province or not sector:
        for raw in ctx_lines:
            clean = _sanitize_context_line(raw)
            no_company = _COMPANY_NAME_STRIP_RE.sub(" ", clean)
            if not province and not any(bad in clean for bad in ("标准", "图集", "定额", "规范", "规程")):
                p = _match_province_full(no_company)
                if p:
                    province = p
            if not sector:
                sec = _match_sector(no_company)
                if sec:
                    sector = sec
            if province and sector:
                break

    out: dict[str, str] = {}
    if province:
        out["province"] = province
    if special_zone:
        out["special_zone"] = special_zone
    if sector:
        out["sector"] = sector
    if planned_start:
        out["planned_start_date"] = planned_start
    if planned_end:
        out["planned_end_date"] = planned_end
    return out


def _is_priority_std_text(text: str) -> bool:
    if _has_code_chars(text):
        return True
    return any(kw in text for kw in _PRIORITY_STD_LINE_KWS)


def _build_overview_index(
    body_paras: list[dict[str, Any]],
    tables: list[dict[str, Any]],
    max_outline: int = 120,
) -> dict[str, Any]:
    """Build a compact chapter/section/table map for single-shot Chief Engineer navigation."""
    outline: list[dict[str, Any]] = []
    key_sections: dict[str, list[dict[str, Any]]] = {}
    has_styled_headings = any(
        (str(p.get("style") or "").lower().startswith(("heading", "标题")) or str(p.get("style") or "") in ("1", "2", "3", "4"))
        for p in body_paras
    )
    for offset_idx, p in enumerate(body_paras):
        txt = (p.get("text") or "").strip()
        if not txt or len(txt) > 90:
            continue
        style = str(p.get("style") or "")
        is_heading_style = style.lower().startswith(("heading", "标题")) or style in ("1", "2", "3", "4")
        is_num_heading = bool(_HEADING_NUM_RE.match(txt)) and not txt.endswith(("。", "；", ";"))
        # Skip TOC lines that contain trailing tab + page number
        if "\t" in txt and txt.split("\t")[-1].strip().isdigit():
            continue
        matched_heading = is_heading_style if has_styled_headings else (is_heading_style or is_num_heading)
        if matched_heading:
            if len(outline) < max_outline:
                outline.append({
                    "offset": offset_idx,
                    "style": style,
                    "title": txt[:80],
                })
            for label, kws in _KEY_SECTION_RULES:
                if any(k in txt for k in kws):
                    bucket = key_sections.setdefault(label, [])
                    if len(bucket) < 5:
                        bucket.append({"offset": offset_idx, "title": txt[:60]})

    table_index: list[dict[str, Any]] = []
    for t in tables:
        rows = t.get("rows") or []
        header_preview = ""
        for r in rows[:2]:
            joined = " | ".join(str(c).strip() for c in r if str(c).strip())
            if joined:
                header_preview = joined[:100]
                break
        table_index.append({
            "table_idx": t.get("table_idx"),
            "rows_total": t.get("rows_total"),
            "cols_max": t.get("cols_max"),
            "header_preview": header_preview,
        })
    return {
        "outline_count": len(outline),
        "outline": outline,
        "key_sections": key_sections,
        "table_index": table_index,
    }


def _build_revision_summary(
    doc_root: etree._Element,
    del_count: int,
    ins_count: int,
    comment_count: int,
    comment_parts: list[str],
) -> dict[str, Any]:
    """Build a compact read-only revision digest so callers avoid inline python checks."""
    modified_preview: list[dict[str, str]] = []
    if del_count > 0 or ins_count > 0:
        for el in doc_root.iter(f"{W}del", f"{W}ins"):
            is_del = el.tag == f"{W}del"
            txt = "".join(_run_visible_text(r, deleted=is_del) for r in el.findall(f"{W}r"))
            if not txt:
                continue
            if len(txt) > _REVISION_PREVIEW_TEXT_MAX:
                txt = txt[:_REVISION_PREVIEW_TEXT_MAX] + "..."
            modified_preview.append({
                "type": "del" if is_del else "ins",
                "id": el.get(f"{W}id") or "",
                "author": el.get(f"{W}author") or "",
                "text": txt,
            })
            if len(modified_preview) >= _REVISION_PREVIEW_LIMIT:
                break
    return {
        "has_track_changes": bool(del_count > 0 or ins_count > 0),
        "del_count": del_count,
        "ins_count": ins_count,
        "comment_count": comment_count,
        "comment_parts": comment_parts,
        "modified_preview": modified_preview,
    }


_BLOCK_WRAPPERS = (
    f"{W}sdt",
    f"{W}sdtContent",
    f"{W}smartTag",
    f"{W}customXml",
)


def _iter_block_children(container: etree._Element):
    """Yield direct block elements (<w:p>, <w:tbl>) descending through transparent wrappers."""
    for child in container:
        if child.tag in (f"{W}p", f"{W}tbl"):
            yield child
        elif child.tag in _BLOCK_WRAPPERS:
            yield from _iter_block_children(child)


def _cell_direct_and_nested_text(tc: etree._Element) -> tuple[str, list[etree._Element]]:
    """Extract paragraph text inside a cell and collect any nested <w:tbl> elements."""
    parts: list[str] = []
    nested_tbls: list[etree._Element] = []
    for block in _iter_block_children(tc):
        if block.tag == f"{W}p":
            txt = _para_accept_text(block).strip()
            if txt:
                parts.append(txt)
        elif block.tag == f"{W}tbl":
            nested_tbls.append(block)
    return " / ".join(parts), nested_tbls


def _extract_tables(body_el: etree._Element) -> list[dict[str, Any]]:
    tables: list[dict[str, Any]] = []

    def _visit_table(tbl: etree._Element, depth: int = 0) -> None:
        t_idx = len(tables)
        rows_out: list[list[str]] = []
        max_cols = 0
        nested_queue: list[etree._Element] = []
        for tr in tbl.findall(f"{W}tr"):
            row_vals: list[str] = []
            seen_tc: set[int] = set()
            for tc in tr.findall(f"{W}tc"):
                if id(tc) in seen_tc:
                    continue
                seen_tc.add(id(tc))
                cell_txt, nested_tbls = _cell_direct_and_nested_text(tc)
                row_vals.append(cell_txt)
                nested_queue.extend(nested_tbls)
            if row_vals:
                max_cols = max(max_cols, len(row_vals))
                rows_out.append(row_vals)
        entry: dict[str, Any] = {
            "table_idx": t_idx,
            "rows_total": len(rows_out),
            "cols_max": max_cols,
            "rows": rows_out,
        }
        if depth > 0:
            entry["nested_depth"] = depth
        tables.append(entry)
        for nt in nested_queue:
            _visit_table(nt, depth + 1)

    for block in _iter_block_children(body_el):
        if block.tag == f"{W}tbl":
            _visit_table(block, 0)
    return tables


def _extract_story_xml_texts(zf: zipfile.ZipFile, name: str) -> list[str]:
    if name not in zf.namelist():
        return []
    root = parse_xml_bytes(read_zip_member_safe(zf, name))
    out: list[str] = []
    for p_el in root.iter(f"{W}p"):
        txt = _para_accept_text(p_el).strip()
        if txt:
            out.append(txt)
    return out


def _body_paragraphs_only(body_el: etree._Element) -> list[dict[str, Any]]:
    """Body <w:p> paragraphs (including inside <w:sdt>/<w:sdtContent>); tables returned separately."""
    items: list[dict[str, Any]] = []
    for idx, child in enumerate(_iter_block_children(body_el)):
        if child.tag != f"{W}p":
            continue
        txt = _para_accept_text(child).strip()
        if not txt:
            continue
        has_ins = child.find(f".//{W}ins") is not None
        has_del = child.find(f".//{W}del") is not None
        has_cmt = child.find(f".//{W}commentRangeStart") is not None
        ppr = child.find(f"{W}pPr")
        pstyle_el = ppr.find(f"{W}pStyle") if ppr is not None else None
        pstyle = (pstyle_el.get(f"{W}val") or "").strip() if pstyle_el is not None else ""
        entry: dict[str, Any] = {"idx": idx, "text": txt}
        if pstyle:
            entry["style"] = pstyle
        if has_ins or has_del:
            entry["has_revisions"] = True
        if has_cmt:
            entry["has_comments"] = True
        items.append(entry)
    return items


def _has_code_chars(text: str) -> bool:
    """True if text contains a technical standard code OR a cited law/decree."""
    norm = unicodedata.normalize("NFKC", text)
    has_alpha = False
    has_digit = False
    for ch in norm:
        if ("A" <= ch <= "Z") or ("a" <= ch <= "z"):
            has_alpha = True
        elif "0" <= ch <= "9":
            has_digit = True
        if has_alpha and has_digit:
            return True
    return bool("《" in text and has_digit and any(k in text for k in ("令", "号", "条例", "规定", "办法", "法", "施行", "执行")))


def inspect_docx(
    docx_path: Path,
    offset: int = 0,
    limit: int = 120,
    search: str = "",
    include_tables: bool = True,
    include_text: bool = True,
    with_std_texts: bool = False,
    mode: str = "detail",
) -> dict[str, Any]:
    raw_bytes = docx_path.read_bytes()
    sha256_hex = hashlib.sha256(raw_bytes).hexdigest()

    with zipfile.ZipFile(docx_path, "r") as zf:
        names = zf.namelist()
        if "word/document.xml" not in names:
            raise ValueError("missing word/document.xml in archive")

        doc_bytes = read_zip_member_safe(zf, "word/document.xml")
        doc_xml_str = doc_bytes.decode("utf-8", errors="ignore")
        doc_root = parse_xml_bytes(doc_bytes)
        body_el = doc_root.find(f"{W}body")
        if body_el is None:
            raise ValueError("missing w:body in word/document.xml")

        body_paras = _body_paragraphs_only(body_el)
        tables = _extract_tables(body_el)

        header_names = sorted(n for n in names if _HEADER_RE.match(n))
        footer_names = sorted(n for n in names if _FOOTER_RE.match(n))
        headers = {n: _extract_story_xml_texts(zf, n) for n in header_names}
        footers = {n: _extract_story_xml_texts(zf, n) for n in footer_names}
        footnotes = _extract_story_xml_texts(zf, "word/footnotes.xml")
        endnotes = _extract_story_xml_texts(zf, "word/endnotes.xml")
        comment_names = sorted(n for n in names if _COMMENTS_RE.match(n))
        comments: list[str] = []
        for cn in comment_names:
            comments.extend(_extract_story_xml_texts(zf, cn))

        # Textboxes inside drawings/shapes (standards often hide in flowcharts).
        textbox_texts: list[str] = []
        for txbx in doc_root.iter(f"{W}txbxContent"):
            for p_el in txbx.iter(f"{W}p"):
                txt = _para_accept_text(p_el).strip()
                if txt:
                    textbox_texts.append(txt)

        media_entries = [
            {"name": n, "bytes": zf.getinfo(n).file_size}
            for n in sorted(names)
            if n.startswith("word/media/")
        ]
        media_ocr = _ocr_docx_media_images(zf, media_entries)
        embedding_entries = [
            {"name": n, "bytes": zf.getinfo(n).file_size}
            for n in sorted(names)
            if n.startswith("word/embeddings/")
        ]

        track_revisions_enabled = False
        if "word/settings.xml" in names:
            s_root = parse_xml_bytes(read_zip_member_safe(zf, "word/settings.xml"))
            track_revisions_enabled = s_root.find(f"{W}trackRevisions") is not None

        existing_ins = len(doc_root.findall(f".//{W}ins"))
        existing_del = len(doc_root.findall(f".//{W}del"))
        existing_comments = 0
        for cn in comment_names:
            c_root = parse_xml_bytes(read_zip_member_safe(zf, cn))
            existing_comments += len(c_root.findall(f"{W}comment"))

        stats = {
            "paragraphs": len(body_paras),
            "tables": len(tables),
            "headers": len(header_names),
            "footers": len(footer_names),
            "footnotes": len(footnotes),
            "endnotes": len(endnotes),
            "comments": existing_comments,
            "textboxes": len(textbox_texts),
            "drawings": len(doc_root.findall(f".//{W}drawing")),
            "alt_content": len(doc_root.findall(f".//{MC}AlternateContent")),
            "smartart_dgm": len([n for n in names if "diagrams/" in n]) + doc_xml_str.count("dgm:"),
            "wps_shapes": len(doc_root.findall(f".//{WPS}wsp")),
            "images_blip": len(doc_root.findall(f".//{A}blip")),
            "media_files": len(media_entries),
            "media_ocr_count": len(media_ocr),
            "embeddings": len(embedding_entries),
            "existing_ins": existing_ins,
            "existing_del": existing_del,
            "track_revisions_enabled": track_revisions_enabled,
        }

        project_context = _extract_project_context(body_paras, tables)
        result: dict[str, Any] = {
            "ok": True,
            "mode": mode,
            "bytes": len(raw_bytes),
            "sha256": sha256_hex,
            "project_context": project_context,
            "stats": stats,
            "revision_summary": _build_revision_summary(
                doc_root, existing_del, existing_ins, existing_comments, comment_names
            ),
            "headers": {k: v for k, v in headers.items() if v},
            "footers": {k: v for k, v in footers.items() if v},
            "media": media_entries[:40],
            "embeddings": embedding_entries[:20],
            "zip_entry_count": len(names),
        }
        if mode == "overview" or offset == 0:
            result.update(_build_overview_index(body_paras, tables))
        if footnotes:
            result["footnotes"] = footnotes[:50]
        if endnotes:
            result["endnotes"] = endnotes[:50]
        if textbox_texts:
            result["textbox_texts"] = textbox_texts[:80]
        if comments:
            result["existing_comment_texts"] = comments[:50]

        q = search.strip()
        if media_ocr:
            result["media_ocr"] = (
                [m for m in media_ocr if q in m["text"]] if q else media_ocr
            )
        if include_text:
            filtered = (
                [p for p in body_paras if q in p["text"]] if q else body_paras
            )
            page_start = max(0, offset)
            page_limit = max(1, min(limit, 500))
            page_items = filtered[page_start : page_start + page_limit]
            result["total_paragraphs"] = len(filtered)
            result["offset"] = page_start
            result["limit"] = page_limit
            result["next_offset"] = (
                page_start + len(page_items)
                if page_start + len(page_items) < len(filtered)
                else None
            )
            result["paragraphs"] = page_items

        if include_tables:
            if q:
                matched_tables = []
                for tbl in tables:
                    hit_rows = [
                        r for r in tbl["rows"] if any(q in cell for cell in r)
                    ]
                    if hit_rows:
                        matched_tables.append(
                            {
                                "table_idx": tbl["table_idx"],
                                "rows_total": tbl["rows_total"],
                                "cols_max": tbl["cols_max"],
                                "rows": hit_rows,
                            }
                        )
                result["tables"] = matched_tables
            else:
                result["tables"] = tables

        if with_std_texts:
            seen: set[str] = set()
            all_texts: list[str] = []

            def _push(line: str) -> None:
                s = line.strip()
                if s and s not in seen:
                    seen.add(s)
                    all_texts.append(s)

            for p in body_paras:
                _push(p["text"])
            for tbl in tables:
                for row in tbl["rows"]:
                    for cell in row:
                        _push(cell)
            for lines in headers.values():
                for line in lines:
                    _push(line)
            for lines in footers.values():
                for line in lines:
                    _push(line)
            for line in footnotes:
                _push(line)
            for line in endnotes:
                _push(line)
            for line in textbox_texts:
                _push(line)
            for line in comments:
                _push(line)
            for item in media_ocr:
                for line in str(item.get("text") or "").splitlines():
                    _push(line)

            if len(all_texts) > 2000:
                all_texts = [t for t in all_texts if _is_priority_std_text(t)]
            if project_context:
                ctx_marker = "[PROJECT_CONTEXT_JSON]" + json.dumps(
                    project_context, ensure_ascii=False, separators=(",", ":")
                )
                all_texts.insert(0, ctx_marker)
            result["standard_scan_texts"] = all_texts

        return result


def main() -> int:
    parser = argparse.ArgumentParser(description="Read-only OOXML docx inspector")
    parser.add_argument("docx_path", help="Path to .docx file")
    parser.add_argument("--offset", type=int, default=0)
    parser.add_argument("--limit", type=int, default=120)
    parser.add_argument("--search", default="")
    parser.add_argument("--include-tables", default="true")
    parser.add_argument("--include-text", default="true")
    parser.add_argument("--with-std-texts", action="store_true")
    parser.add_argument("--mode", choices=("detail", "overview"), default="detail")
    args = parser.parse_args()

    path = Path(args.docx_path)
    if not path.is_file():
        print(json.dumps({"ok": False, "error": f"file not found: {path}"}, ensure_ascii=False))
        return 2

    include_tables = args.include_tables.strip().lower() not in ("0", "false", "no")
    include_text = args.include_text.strip().lower() not in ("0", "false", "no")
    t0 = time.perf_counter()
    try:
        out = inspect_docx(
            path,
            offset=args.offset,
            limit=args.limit,
            search=args.search,
            include_tables=include_tables,
            include_text=include_text,
            with_std_texts=args.with_std_texts,
            mode=args.mode,
        )
    except Exception as exc:
        elapsed_ms = round((time.perf_counter() - t0) * 1000, 1)
        print(
            json.dumps(
                {"event": "docx_inspect", "ok": False, "path": path.name, "elapsed_ms": elapsed_ms, "error": str(exc)},
                ensure_ascii=False,
            ),
            file=sys.stderr,
        )
        print(json.dumps({"ok": False, "error": str(exc)}, ensure_ascii=False))
        return 1

    elapsed_ms = round((time.perf_counter() - t0) * 1000, 1)
    st = out.get("stats", {})
    print(
        json.dumps(
            {
                "event": "docx_inspect",
                "ok": True,
                "path": path.name,
                "elapsed_ms": elapsed_ms,
                "paragraphs": st.get("paragraphs", 0),
                "tables": st.get("tables", 0),
                "comments": st.get("comments", 0),
                "std_texts": len(out.get("standard_scan_texts", [])),
            },
            ensure_ascii=False,
        ),
        file=sys.stderr,
    )
    print(json.dumps(out, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
