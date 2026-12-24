#!/usr/bin/env python3
"""Read-only structured OOXML (.docx) inspector for 14ju engineering review.

Reuses accepted-view text helpers from docx_track_changes.py (single source of truth)
and performs zero disk writes. Standard-code grammar parsing is intentionally NOT
duplicated here; when --with-std-texts is passed, deduplicated story texts are emitted
for Rust to forward to rag-go's POST /api/v1/standards/check-batch (std_code_grammar.go).
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
import time
import unicodedata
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
    if "《" in text and has_digit and any(k in text for k in ("令", "号", "条例", "规定", "办法", "法", "施行", "执行")):
        return True
    return False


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
            "embeddings": len(embedding_entries),
            "existing_ins": existing_ins,
            "existing_del": existing_del,
            "track_revisions_enabled": track_revisions_enabled,
        }

        result: dict[str, Any] = {
            "ok": True,
            "mode": mode,
            "bytes": len(raw_bytes),
            "sha256": sha256_hex,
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

            if len(all_texts) > 2000:
                all_texts = [t for t in all_texts if _has_code_chars(t)]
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
