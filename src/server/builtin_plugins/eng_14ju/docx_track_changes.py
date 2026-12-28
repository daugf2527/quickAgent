#!/usr/bin/env python3
"""Human-style OOXML Track Changes (<w:del>/<w:ins>) + paired native comments injector.

Features:
- Phrase/character-level minimal diff (SequenceMatcher) so only changed text is
  struck through (<w:del>) and inserted (<w:ins>), preserving exact original run
  formatting (<w:rPr>) for every untouched, deleted, and inserted character.
- Cross-run matching inside any <w:p> (handles Word splitting a code like
  "JGJ46-2005" across multiple <w:r><w:t> runs).
- Paired native Word comment bubble (word/comments.xml) anchored to the exact
  revised range explaining the reason and standard citation.
- Supports comment-only items (when replacement is None) for suspected typos or
  design parameters that must be confirmed by the engineer rather than changed.
- Enables <w:trackRevisions/> in word/settings.xml so Microsoft Word, WPS, and
  ONLYOFFICE open straight into Track Changes Accept/Reject (✅/❌) review mode.
- Preserves TOC, headers, footers, styles, images, numbering, and merged tables.
- Built-in Accept-All and Reject-All roundtrip self-verification.
"""

from __future__ import annotations

import copy
import datetime as dt
import difflib
import fcntl
import hashlib
import json
import os
import sys
import tempfile
import zipfile
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from lxml import etree

_SAFE_XML_PARSER = etree.XMLParser(
    resolve_entities=False,
    no_network=True,
    huge_tree=False,
)
MAX_ZIP_ENTRY_BYTES = 64 * 1024 * 1024
MAX_ZIP_TOTAL_BYTES = 256 * 1024 * 1024


def parse_xml_bytes(data: bytes) -> etree._Element:
    return etree.fromstring(data, parser=_SAFE_XML_PARSER)


def read_zip_entries_safe(
    zf: zipfile.ZipFile,
    max_entry_bytes: int = MAX_ZIP_ENTRY_BYTES,
    max_total_bytes: int = MAX_ZIP_TOTAL_BYTES,
) -> dict[str, bytes]:
    total = 0
    entries: dict[str, bytes] = {}
    for info in zf.infolist():
        if info.file_size > max_entry_bytes:
            raise ValueError(
                f"zip entry {info.filename} exceeds size limit ({info.file_size} > {max_entry_bytes})"
            )
        total += info.file_size
        if total > max_total_bytes:
            raise ValueError(
                f"zip archive uncompressed size exceeds limit ({total} > {max_total_bytes})"
            )
        data = zf.read(info.filename)
        if len(data) > max_entry_bytes:
            raise ValueError(f"zip entry {info.filename} decompressed over limit")
        entries[info.filename] = data
    return entries


def read_zip_member_safe(
    zf: zipfile.ZipFile,
    name: str,
    max_entry_bytes: int = MAX_ZIP_ENTRY_BYTES,
) -> bytes:
    info = zf.getinfo(name)
    if info.file_size > max_entry_bytes:
        raise ValueError(
            f"zip entry {name} exceeds size limit ({info.file_size} > {max_entry_bytes})"
        )
    data = zf.read(name)
    if len(data) > max_entry_bytes:
        raise ValueError(f"zip entry {name} decompressed over limit")
    return data

W_NS = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
XML_NS = "http://www.w3.org/XML/1998/namespace"
REL_NS = "http://schemas.openxmlformats.org/package/2006/relationships"
CT_NS = "http://schemas.openxmlformats.org/package/2006/content-types"

W = f"{{{W_NS}}}"
XML_SPACE = f"{{{XML_NS}}}space"

COMMENTS_REL_TYPE = (
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments"
)
COMMENTS_CONTENT_TYPE = (
    "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"
)
DEFAULT_AUTHOR = "十四局AI审稿"


@dataclass
class RevisionItem:
    old: str
    new: str | None  # None => comment-only (do not alter text)
    comment: str
    author: str = DEFAULT_AUTHOR
    para_hint: int | None = None  # Optional 0-based paragraph index
    replace_all: bool = False  # If True, apply to every matching paragraph


def _now_iso() -> str:
    return dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def _max_existing_id(root: etree._Element) -> int:
    best = 0
    for tag in ("ins", "del", "commentRangeStart", "commentRangeEnd", "commentReference"):
        for el in root.iter(f"{W}{tag}"):
            raw = el.get(f"{W}id")
            if raw and raw.isdigit():
                best = max(best, int(raw))
    return best


def _ensure_comments_part(entries: dict[str, bytes]) -> tuple[etree._Element, int]:
    """Ensure word/comments.xml, its relationship, and content-type override exist."""
    next_id = 0
    if "word/comments.xml" in entries:
        comments_root = parse_xml_bytes(entries["word/comments.xml"])
        for c in comments_root.iter(f"{W}comment"):
            raw = c.get(f"{W}id")
            if raw and raw.isdigit():
                next_id = max(next_id, int(raw) + 1)
    else:
        comments_root = etree.Element(f"{W}comments", nsmap={"w": W_NS})

    # Ensure word/_rels/document.xml.rels has comments relationship
    rels_path = "word/_rels/document.xml.rels"
    if rels_path in entries:
        rels_root = parse_xml_bytes(entries[rels_path])
    else:
        rels_root = etree.Element(f"{{{REL_NS}}}Relationships")
    has_rel = any(
        el.get("Type") == COMMENTS_REL_TYPE for el in rels_root
    )
    if not has_rel:
        used = {el.get("Id", "") for el in rels_root}
        idx = 1
        while f"rId{idx}" in used:
            idx += 1
        etree.SubElement(
            rels_root,
            f"{{{REL_NS}}}Relationship",
            Id=f"rId{idx}",
            Type=COMMENTS_REL_TYPE,
            Target="comments.xml",
        )
        entries[rels_path] = etree.tostring(
            rels_root, xml_declaration=True, encoding="UTF-8", standalone=True
        )

    # Ensure [Content_Types].xml declares /word/comments.xml
    ct_path = "[Content_Types].xml"
    if ct_path in entries:
        ct_root = parse_xml_bytes(entries[ct_path])
        has_ct = any(
            el.get("PartName") == "/word/comments.xml" for el in ct_root
        )
        if not has_ct:
            etree.SubElement(
                ct_root,
                f"{{{CT_NS}}}Override",
                PartName="/word/comments.xml",
                ContentType=COMMENTS_CONTENT_TYPE,
            )
            entries[ct_path] = etree.tostring(
                ct_root, xml_declaration=True, encoding="UTF-8", standalone=True
            )

    return comments_root, next_id


def _append_comment(
    comments_root: etree._Element,
    comment_id: str,
    author: str,
    initials: str,
    date_iso: str,
    body_text: str,
) -> None:
    c_el = etree.SubElement(
        comments_root,
        f"{W}comment",
        {
            f"{W}id": comment_id,
            f"{W}author": author,
            f"{W}initials": initials,
            f"{W}date": date_iso,
        },
    )
    for line in body_text.splitlines() or [body_text]:
        p_el = etree.SubElement(c_el, f"{W}p")
        r_el = etree.SubElement(p_el, f"{W}r")
        t_el = etree.SubElement(r_el, f"{W}t")
        t_el.set(XML_SPACE, "preserve")
        t_el.text = line


def _enable_track_revisions(entries: dict[str, bytes]) -> None:
    settings_path = "word/settings.xml"
    if settings_path in entries:
        s_root = parse_xml_bytes(entries[settings_path])
    else:
        s_root = etree.Element(f"{W}settings", nsmap={"w": W_NS})
    if s_root.find(f"{W}trackRevisions") is None:
        etree.SubElement(s_root, f"{W}trackRevisions")
    entries[settings_path] = etree.tostring(
        s_root, xml_declaration=True, encoding="UTF-8", standalone=True
    )


def _is_plain_text_run(run_el: etree._Element) -> bool:
    if (
        run_el.tag != f"{W}r"
        or run_el.find(f"{W}instrText") is not None
        or run_el.find(f"{W}fldChar") is not None
        or run_el.find(f"{W}commentReference") is not None
    ):
        return False
    t_els = run_el.findall(f"{W}t")
    if not t_els:
        return False
    return all(sub.tag in (f"{W}rPr", f"{W}t") for sub in run_el)


def _collect_direct_text_runs(p_el: etree._Element) -> list[dict[str, Any]]:
    """Collect active (accept-view) text runs from direct <w:r> and <w:ins>/<w:r>.

    Runs containing inline breaks/tabs (<w:tab/>, <w:br/>, <w:cr/>,
    <w:lastRenderedPageBreak/>) are recorded as `read_only_raw=True` barriers
    with their visible text and offset so matching never jumps across them or
    drags them to the tail of a paragraph. Existing <w:del> nodes are skipped.
    """
    runs: list[dict[str, Any]] = []
    offset = 0

    def _append_run(run_el: etree._Element, parent_ins: etree._Element | None) -> None:
        nonlocal offset
        if run_el.tag != f"{W}r":
            return
        if _is_plain_text_run(run_el):
            txt = "".join(t.text or "" for t in run_el.findall(f"{W}t"))
            if not txt:
                return
            rpr = run_el.find(f"{W}rPr")
            runs.append(
                {
                    "el": run_el,
                    "parent_ins": parent_ins,
                    "text": txt,
                    "start": offset,
                    "end": offset + len(txt),
                    "rpr": copy.deepcopy(rpr) if rpr is not None else None,
                    "read_only_raw": False,
                }
            )
            offset += len(txt)
        else:
            vis = _run_visible_text(run_el, deleted=False)
            if vis:
                runs.append(
                    {
                        "el": run_el,
                        "parent_ins": parent_ins,
                        "text": vis,
                        "start": offset,
                        "end": offset + len(vis),
                        "rpr": None,
                        "read_only_raw": True,
                    }
                )
                offset += len(vis)

    for child in p_el:
        if child.tag == f"{W}r":
            _append_run(child, None)
        elif child.tag == f"{W}ins":
            for sub in child:
                _append_run(sub, child)
    return runs


def _para_deleted_text(p_el: etree._Element) -> str:
    """Collect text present inside <w:del> nodes for diagnostic skip reasons."""
    return "".join(
        t.text or "" for d in p_el.iter(f"{W}del") for t in d.iter(f"{W}delText")
    )


def _make_run(text: str, rpr: etree._Element | None, is_del: bool = False) -> etree._Element:
    r = etree.Element(f"{W}r")
    if rpr is not None:
        r.append(copy.deepcopy(rpr))
    tag = f"{W}delText" if is_del else f"{W}t"
    t = etree.SubElement(r, tag)
    t.set(XML_SPACE, "preserve")
    t.text = text
    return r


def _make_comment_ref_run(comment_id: str) -> etree._Element:
    r = etree.Element(f"{W}r")
    rpr = etree.SubElement(r, f"{W}rPr")
    etree.SubElement(rpr, f"{W}rStyle", {f"{W}val": "CommentReference"})
    etree.SubElement(r, f"{W}commentReference", {f"{W}id": comment_id})
    return r


def _slice_runs_for_range(
    runs: list[dict[str, Any]], start: int, end: int
) -> list[tuple[str, etree._Element | None]]:
    """Return list of (text_piece, rpr) covering [start, end) across runs."""
    pieces: list[tuple[str, etree._Element | None]] = []
    for r in runs:
        ov_s = max(start, r["start"])
        ov_e = min(end, r["end"])
        if ov_s < ov_e:
            pieces.append((r["text"][ov_s - r["start"] : ov_e - r["start"]], r["rpr"]))
    return pieces


def _slice_runs_for_range_with_layer(
    runs: list[dict[str, Any]], start: int, end: int
) -> list[tuple[str, etree._Element | None, int | None]]:
    """Return list of (text_piece, rpr, parent_ins_key) covering [start, end) across runs."""
    pieces: list[tuple[str, etree._Element | None, int | None]] = []
    for r in runs:
        ov_s = max(start, r["start"])
        ov_e = min(end, r["end"])
        if ov_s < ov_e:
            ins_key = id(r["parent_ins"]) if r["parent_ins"] is not None else None
            pieces.append(
                (r["text"][ov_s - r["start"] : ov_e - r["start"]], r["rpr"], ins_key)
            )
    return pieces


def _make_del_node(
    text: str,
    rpr: etree._Element | None,
    author: str,
    date_iso: str,
    id_counter: list[int],
) -> etree._Element:
    id_counter[0] += 1
    del_el = etree.Element(
        f"{W}del",
        {f"{W}id": str(id_counter[0]), f"{W}author": author, f"{W}date": date_iso},
    )
    del_el.append(_make_run(text, rpr, is_del=True))
    return del_el


def _make_ins_node(
    text: str,
    rpr: etree._Element | None,
    author: str,
    date_iso: str,
    id_counter: list[int],
) -> etree._Element:
    id_counter[0] += 1
    ins_el = etree.Element(
        f"{W}ins",
        {f"{W}id": str(id_counter[0]), f"{W}author": author, f"{W}date": date_iso},
    )
    ins_el.append(_make_run(text, rpr, is_del=False))
    return ins_el


def _apply_mixed_revision_to_paragraph(
    p_el: etree._Element,
    runs: list[dict[str, Any]],
    overlapping: list[dict[str, Any]],
    match_start: int,
    match_end: int,
    new_text: str | None,
    comment_id: str | None,
    author: str,
    date_iso: str,
    id_counter: list[int],
) -> tuple[int, int]:
    """Apply revision when the matched span touches one or more existing <w:ins> elements.

    OOXML invariant:
    - Deletions of text inside an existing <w:ins(orig)> are emitted as nested
      <w:ins(orig)><w:del(AI)>...</w:del></w:ins>, preserving both Accept-All and
      Reject-All roundtrip identities.
    - New insertions <w:ins(AI)> are emitted at paragraph level (never nested inside
      another <w:ins>), splitting the original <w:ins> fragment if needed.
    - Comment range markers stay at paragraph level for maximum Word/WPS compatibility.
    """
    p_children = list(p_el)
    top_nodes = [
        r["parent_ins"] if r["parent_ins"] is not None else r["el"]
        for r in overlapping
    ]
    top_indices = [p_children.index(n) for n in top_nodes]
    first_top_idx = min(top_indices)
    last_top_idx = max(top_indices)
    span_top_nodes = p_children[first_top_idx : last_top_idx + 1]

    run_by_el = {id(r["el"]): r for r in runs}
    ins_meta: dict[int, dict[str, Any]] = {}
    for node in span_top_nodes:
        if node.tag == f"{W}ins":
            ins_meta[id(node)] = {
                "attrib": dict(node.attrib),
                "used_orig_id": False,
            }

    # Build ordered top-level pieces before, inside, and after [match_start, match_end)
    # Each entry is ("node", el) | ("wrap_ins", ins_key, child_el)
    # Non-text inline nodes (e.g. existing <w:del>, <w:tab/>, <w:lastRenderedPageBreak/>)
    # record their exact active-text offset so they are NEVER dragged to the match tail.
    prefix_items: list[tuple[Any, ...]] = []
    suffix_items: list[tuple[Any, ...]] = []
    middle_raw_anchored: list[tuple[int, int, tuple[Any, ...]]] = []
    exact_match_items: list[tuple[Any, ...]] = []
    raw_seq = 0
    cur_offset = 0

    seen_match = False
    passed_match = False

    def _emit_raw(item: tuple[Any, ...]) -> None:
        nonlocal raw_seq
        if not seen_match:
            prefix_items.append(item)
        elif passed_match:
            suffix_items.append(item)
        else:
            exact_match_items.append(item)
            middle_raw_anchored.append((cur_offset, raw_seq, item))
            raw_seq += 1

    for top_node in span_top_nodes:
        if top_node.tag == f"{W}ins":
            ins_key = id(top_node)
            for sub in list(top_node):
                r_info = run_by_el.get(id(sub))
                if r_info is None:
                    _emit_raw(("wrap_ins", ins_key, copy.deepcopy(sub)))
                    continue
                if r_info["end"] <= match_start:
                    cur_offset = r_info["end"]
                    prefix_items.append(("wrap_ins", ins_key, copy.deepcopy(sub)))
                elif r_info["start"] >= match_end:
                    passed_match = True
                    cur_offset = r_info["end"]
                    suffix_items.append(("wrap_ins", ins_key, copy.deepcopy(sub)))
                else:
                    if r_info["start"] < match_start:
                        pre_txt = r_info["text"][: match_start - r_info["start"]]
                        if pre_txt:
                            prefix_items.append(
                                ("wrap_ins", ins_key, _make_run(pre_txt, r_info["rpr"]))
                            )
                    seen_match = True
                    mid_txt = r_info["text"][
                        max(0, match_start - r_info["start"]) : match_end - r_info["start"]
                    ]
                    if mid_txt:
                        exact_match_items.append(
                            ("wrap_ins", ins_key, _make_run(mid_txt, r_info["rpr"]))
                        )
                    cur_offset = min(r_info["end"], match_end)
                    if r_info["end"] > match_end:
                        passed_match = True
                        suf_txt = r_info["text"][match_end - r_info["start"] :]
                        if suf_txt:
                            suffix_items.append(
                                ("wrap_ins", ins_key, _make_run(suf_txt, r_info["rpr"]))
                            )
        else:
            r_info = run_by_el.get(id(top_node))
            if r_info is None:
                _emit_raw(("node", copy.deepcopy(top_node)))
                continue
            if r_info["end"] <= match_start:
                cur_offset = r_info["end"]
                prefix_items.append(("node", copy.deepcopy(top_node)))
            elif r_info["start"] >= match_end:
                passed_match = True
                cur_offset = r_info["end"]
                suffix_items.append(("node", copy.deepcopy(top_node)))
            else:
                if r_info["start"] < match_start:
                    pre_txt = r_info["text"][: match_start - r_info["start"]]
                    if pre_txt:
                        prefix_items.append(("node", _make_run(pre_txt, r_info["rpr"])))
                seen_match = True
                mid_txt = r_info["text"][
                    max(0, match_start - r_info["start"]) : match_end - r_info["start"]
                ]
                if mid_txt:
                    exact_match_items.append(("node", _make_run(mid_txt, r_info["rpr"])))
                cur_offset = min(r_info["end"], match_end)
                if r_info["end"] >= match_end:
                    passed_match = True
                    suf_txt = r_info["text"][match_end - r_info["start"] :]
                    if suf_txt:
                        suffix_items.append(("node", _make_run(suf_txt, r_info["rpr"])))

    old_substr = "".join(
        t for t, _, _ in _slice_runs_for_range_with_layer(overlapping, match_start, match_end)
    )
    mid_items: list[tuple[Any, ...]] = (
        [("node", etree.Element(f"{W}commentRangeStart", {f"{W}id": comment_id}))]
        if comment_id is not None
        else []
    )
    del_count = 0
    ins_count = 0

    if new_text is None:
        # Comment-only: keep EVERY original interior node (including <w:del>, <w:tab/>,
        # <w:lastRenderedPageBreak/>, <w:ins>) in its exact original XML order.
        mid_items.extend(exact_match_items)
    else:
        raw_idx = 0

        def _flush_raw_up_to(pos: int) -> None:
            nonlocal raw_idx
            while raw_idx < len(middle_raw_anchored) and middle_raw_anchored[raw_idx][0] <= pos:
                mid_items.append(middle_raw_anchored[raw_idx][2])
                raw_idx += 1

        def _emit_segmented_range(seg_start: int, seg_end: int, emit_fn) -> None:
            cur = seg_start
            while raw_idx < len(middle_raw_anchored) and middle_raw_anchored[raw_idx][0] < seg_end:
                anchor = middle_raw_anchored[raw_idx][0]
                if anchor > cur:
                    emit_fn(cur, anchor)
                    cur = anchor
                _flush_raw_up_to(anchor)
            if cur < seg_end:
                emit_fn(cur, seg_end)

        def _emit_equal_slice(s0: int, s1: int) -> None:
            for txt, rpr, ins_key in _slice_runs_for_range_with_layer(overlapping, s0, s1):
                if not txt:
                    continue
                if ins_key is None:
                    mid_items.append(("node", _make_run(txt, rpr)))
                else:
                    mid_items.append(("wrap_ins", ins_key, _make_run(txt, rpr)))

        def _emit_del_slice(s0: int, s1: int) -> None:
            nonlocal del_count
            for txt, rpr, ins_key in _slice_runs_for_range_with_layer(overlapping, s0, s1):
                if not txt:
                    continue
                del_el = _make_del_node(txt, rpr, author, date_iso, id_counter)
                if ins_key is None:
                    mid_items.append(("node", del_el))
                else:
                    mid_items.append(("wrap_ins", ins_key, del_el))
                del_count += 1

        sm = difflib.SequenceMatcher(a=old_substr, b=new_text, autojunk=False)
        for op, a0, a1, b0, b1 in sm.get_opcodes():
            _flush_raw_up_to(match_start + a0)
            if op == "equal":
                _emit_segmented_range(match_start + a0, match_start + a1, _emit_equal_slice)
            if op in ("delete", "replace") and a1 > a0:
                _emit_segmented_range(match_start + a0, match_start + a1, _emit_del_slice)
            if op in ("insert", "replace") and b1 > b0:
                rpr_hits = _slice_runs_for_range_with_layer(
                    overlapping,
                    match_start + a0,
                    min(match_end, match_start + a0 + 1),
                )
                ins_rpr = rpr_hits[0][1] if rpr_hits else overlapping[0]["rpr"]
                ins_el = _make_ins_node(
                    new_text[b0:b1], ins_rpr, author, date_iso, id_counter
                )
                mid_items.append(("node", ins_el))
                ins_count += 1
        _flush_raw_up_to(match_end)

    if comment_id is not None:
        mid_items.append(("node", etree.Element(f"{W}commentRangeEnd", {f"{W}id": comment_id})))
        mid_items.append(("node", _make_comment_ref_run(comment_id)))

    # Re-coalesce adjacent fragments belonging to the same original <w:ins>
    final_nodes: list[etree._Element] = []
    cur_ins_key: int | None = None
    cur_ins_el: etree._Element | None = None
    for item in prefix_items + mid_items + suffix_items:
        if item[0] == "node":
            cur_ins_key = None
            cur_ins_el = None
            final_nodes.append(item[1])
        else:
            ins_key, child_el = item[1], item[2]
            if cur_ins_key != ins_key or cur_ins_el is None:
                meta = ins_meta[ins_key]
                attrib = dict(meta["attrib"])
                if meta["used_orig_id"]:
                    id_counter[0] += 1
                    attrib[f"{W}id"] = str(id_counter[0])
                else:
                    meta["used_orig_id"] = True
                cur_ins_el = etree.Element(f"{W}ins", attrib)
                final_nodes.append(cur_ins_el)
                cur_ins_key = ins_key
            cur_ins_el.append(child_el)

    for old_top in span_top_nodes:
        p_el.remove(old_top)
    for idx_off, node in enumerate(final_nodes):
        p_el.insert(first_top_idx + idx_off, node)

    return (del_count, ins_count)


def _apply_revision_to_paragraph(
    p_el: etree._Element,
    runs: list[dict[str, Any]],
    match_start: int,
    match_end: int,
    new_text: str | None,
    comment_id: str | None,
    author: str,
    date_iso: str,
    id_counter: list[int],
) -> tuple[int, int]:
    """Replace [match_start, match_end) with minimal <w:del>/<w:ins> + comment anchor.

    Returns (del_count, ins_count).
    """
    overlapping = [
        r for r in runs if r["end"] > match_start and r["start"] < match_end
    ]
    if not overlapping:
        return (0, 0)

    # Route all spans that either touch an existing <w:ins> OR contain intervening
    # non-plain-text siblings (e.g. <w:del>, <w:tab/>, <w:lastRenderedPageBreak/>)
    # through the order-preserving mixed handler so nothing is ever jumped/dropped.
    p_children = list(p_el)
    has_intervening_non_text = False
    try:
        idx_a = p_children.index(
            overlapping[0]["parent_ins"]
            if overlapping[0]["parent_ins"] is not None
            else overlapping[0]["el"]
        )
        idx_b = p_children.index(
            overlapping[-1]["parent_ins"]
            if overlapping[-1]["parent_ins"] is not None
            else overlapping[-1]["el"]
        )
        run_ids = {id(r["el"]) for r in runs}
        has_intervening_non_text = any(
            id(node) not in run_ids for node in p_children[idx_a : idx_b + 1]
        )
    except ValueError:
        has_intervening_non_text = True

    if any(r["parent_ins"] is not None for r in overlapping) or has_intervening_non_text:
        return _apply_mixed_revision_to_paragraph(
            p_el=p_el,
            runs=runs,
            overlapping=overlapping,
            match_start=match_start,
            match_end=match_end,
            new_text=new_text,
            comment_id=comment_id,
            author=author,
            date_iso=date_iso,
            id_counter=id_counter,
        )

    first_idx = list(p_el).index(overlapping[0]["el"])
    prefix_pieces = _slice_runs_for_range(overlapping, overlapping[0]["start"], match_start)
    suffix_pieces = _slice_runs_for_range(overlapping, match_end, overlapping[-1]["end"])
    old_substr = "".join(t for t, _ in _slice_runs_for_range(overlapping, match_start, match_end))

    # Build replacement nodes for the overlapping run span
    new_nodes: list[etree._Element] = []
    for txt, rpr in prefix_pieces:
        if txt:
            new_nodes.append(_make_run(txt, rpr))

    if comment_id is not None:
        new_nodes.append(etree.Element(f"{W}commentRangeStart", {f"{W}id": comment_id}))

    del_count = 0
    ins_count = 0
    if new_text is None:
        # Comment-only: keep original runs untouched inside the comment anchor
        for txt, rpr in _slice_runs_for_range(overlapping, match_start, match_end):
            if txt:
                new_nodes.append(_make_run(txt, rpr))
    else:
        sm = difflib.SequenceMatcher(a=old_substr, b=new_text, autojunk=False)
        for op, a0, a1, b0, b1 in sm.get_opcodes():
            if op == "equal":
                for txt, rpr in _slice_runs_for_range(
                    overlapping, match_start + a0, match_start + a1
                ):
                    if txt:
                        new_nodes.append(_make_run(txt, rpr))
            if op in ("delete", "replace") and a1 > a0:
                id_counter[0] += 1
                del_el = etree.Element(
                    f"{W}del",
                    {
                        f"{W}id": str(id_counter[0]),
                        f"{W}author": author,
                        f"{W}date": date_iso,
                    },
                )
                for txt, rpr in _slice_runs_for_range(
                    overlapping, match_start + a0, match_start + a1
                ):
                    if txt:
                        del_el.append(_make_run(txt, rpr, is_del=True))
                new_nodes.append(del_el)
                del_count += 1
            if op in ("insert", "replace") and b1 > b0:
                # Inherit formatting from deletion start (or fallback to first overlapping run)
                rpr_hits = _slice_runs_for_range(
                    overlapping,
                    match_start + a0,
                    min(match_end, match_start + a0 + 1),
                )
                ins_rpr = rpr_hits[0][1] if rpr_hits else overlapping[0]["rpr"]
                id_counter[0] += 1
                ins_el = etree.Element(
                    f"{W}ins",
                    {
                        f"{W}id": str(id_counter[0]),
                        f"{W}author": author,
                        f"{W}date": date_iso,
                    },
                )
                ins_el.append(_make_run(new_text[b0:b1], ins_rpr, is_del=False))
                new_nodes.append(ins_el)
                ins_count += 1

    if comment_id is not None:
        new_nodes.append(etree.Element(f"{W}commentRangeEnd", {f"{W}id": comment_id}))
        new_nodes.append(_make_comment_ref_run(comment_id))

    for txt, rpr in suffix_pieces:
        if txt:
            new_nodes.append(_make_run(txt, rpr))

    # Replace the overlapping runs atomically at first_idx
    for r in overlapping:
        p_el.remove(r["el"])
    for offset, node in enumerate(new_nodes):
        p_el.insert(first_idx + offset, node)

    return (del_count, ins_count)


_TRANSPARENT_WRAPPERS = (
    f"{W}hyperlink",
    f"{W}sdt",
    f"{W}sdtContent",
    f"{W}smartTag",
    f"{W}customXml",
)


def _run_visible_text(run_el: etree._Element, deleted: bool = False) -> str:
    parts: list[str] = []
    text_tag = f"{W}delText" if deleted else f"{W}t"
    for sub in run_el:
        if sub.tag == text_tag:
            parts.append(sub.text or "")
        elif sub.tag == f"{W}tab":
            parts.append("\t")
        elif sub.tag in (f"{W}br", f"{W}cr"):
            parts.append("\n")
    return "".join(parts)


def _accept_text_recursive(node: etree._Element) -> str:
    out: list[str] = []
    for child in node:
        if child.tag == f"{W}del":
            continue
        if child.tag == f"{W}ins" or child.tag in _TRANSPARENT_WRAPPERS:
            out.append(_accept_text_recursive(child))
        elif child.tag == f"{W}r":
            out.append(_run_visible_text(child, deleted=False))
    return "".join(out)


def _reject_text_recursive(node: etree._Element) -> str:
    out: list[str] = []
    for child in node:
        if child.tag == f"{W}ins":
            continue
        if child.tag == f"{W}del":
            for sub in child:
                if sub.tag == f"{W}r":
                    out.append(_run_visible_text(sub, deleted=True))
        elif child.tag in _TRANSPARENT_WRAPPERS:
            out.append(_reject_text_recursive(child))
        elif child.tag == f"{W}r":
            out.append(_run_visible_text(child, deleted=False))
    return "".join(out)


def _para_accept_text(p_el: etree._Element) -> str:
    """Simulate Word 'Accept All Changes' inside a paragraph (handles nested ins/del)."""
    return _accept_text_recursive(p_el)


def _para_reject_text(p_el: etree._Element) -> str:
    """Simulate Word 'Reject All Changes' inside a paragraph (handles nested ins/del)."""
    return _reject_text_recursive(p_el)


def apply_track_changes(
    src_docx: Path,
    dst_docx: Path,
    revisions: list[RevisionItem],
    enable_track_revisions: bool = True,
    dry_run: bool = False,
) -> dict[str, Any]:
    """Apply human-style Track Changes + paired comments to src_docx -> dst_docx."""
    if src_docx.resolve() == dst_docx.resolve():
        raise ValueError("Refusing to overwrite source .docx in place")

    with zipfile.ZipFile(src_docx, "r") as zin:
        entries = read_zip_entries_safe(zin)

    doc_root = parse_xml_bytes(entries["word/document.xml"])
    comments_root, next_comment_id = _ensure_comments_part(entries)
    id_counter = [max(_max_existing_id(doc_root), next_comment_id) + 1]
    date_iso = _now_iso()

    all_paras = list(doc_root.iter(f"{W}p"))
    applied: list[dict[str, Any]] = []
    skipped: list[dict[str, Any]] = []
    total_del = 0
    total_ins = 0
    total_comments = 0
    deduped_comment_bubbles = 0

    for item in revisions:
        if item.para_hint is not None and 0 <= item.para_hint < len(all_paras):
            candidates = [all_paras[item.para_hint]] + [
                p for i, p in enumerate(all_paras) if i != item.para_hint
            ]
        else:
            candidates = all_paras
        matched = False
        comment_emitted = False
        for p_el in candidates:
            search_from = 0
            while True:
                runs = _collect_direct_text_runs(p_el)
                if not runs:
                    break
                full_text = "".join(r["text"] for r in runs)
                pos = full_text.find(item.old, search_from)
                if pos < 0:
                    break
                before_reject = _para_reject_text(p_el)
                before_accept = _para_accept_text(p_el)
                match_end = pos + len(item.old)
                if item.new is not None and any(
                    r.get("read_only_raw")
                    for r in runs
                    if r["end"] > pos and r["start"] < match_end
                ):
                    skipped.append(
                        {
                            "old": item.old,
                            "reason": "crosses_inline_break_or_tab",
                        }
                    )
                    matched = True
                    if not item.replace_all:
                        break
                    search_from = match_end
                    continue
                single_pass_accept = (before_accept == full_text)
                expected_accept = (
                    full_text[:pos] + item.new + full_text[match_end:]
                    if item.new is not None
                    else full_text
                )
                comment_id: str | None = None
                if item.comment and not comment_emitted:
                    comment_id = str(next_comment_id)
                    next_comment_id += 1
                    comment_emitted = True
                    _append_comment(
                        comments_root,
                        comment_id=comment_id,
                        author=item.author,
                        initials="AI",
                        date_iso=date_iso,
                        body_text=item.comment,
                    )
                elif item.comment:
                    deduped_comment_bubbles += 1
                d_cnt, i_cnt = _apply_revision_to_paragraph(
                    p_el=p_el,
                    runs=runs,
                    match_start=pos,
                    match_end=match_end,
                    new_text=item.new,
                    comment_id=comment_id,
                    author=item.author,
                    date_iso=date_iso,
                    id_counter=id_counter,
                )
                after_accept = _para_accept_text(p_el)
                after_reject = _para_reject_text(p_el)
                total_del += d_cnt
                total_ins += i_cnt
                if comment_id is not None:
                    total_comments += 1
                if single_pass_accept:
                    accept_ok = (after_accept == expected_accept)
                elif item.new is None:
                    accept_ok = (after_accept == before_accept)
                else:
                    accept_ok = (
                        (item.new in after_accept)
                        and (after_reject == before_reject)
                    )
                applied.append(
                    {
                        "old": item.old,
                        "new": item.new,
                        "comment_id": comment_id,
                        "del_nodes": d_cnt,
                        "ins_nodes": i_cnt,
                        "accept_ok": accept_ok,
                        "reject_ok": after_reject == before_reject,
                    }
                )
                matched = True
                if not item.replace_all or item.new is None:
                    break
                search_from = pos + len(item.new)
            if matched and not item.replace_all:
                break
        if not matched:
            in_deleted = any(item.old in _para_deleted_text(p_el) for p_el in all_paras)
            skipped.append(
                {
                    "old": item.old,
                    "reason": (
                        "only_in_deleted_text"
                        if in_deleted
                        else "not_found_in_active_runs"
                    ),
                }
            )

    entries["word/document.xml"] = etree.tostring(
        doc_root, xml_declaration=True, encoding="UTF-8", standalone=True
    )
    entries["word/comments.xml"] = etree.tostring(
        comments_root, xml_declaration=True, encoding="UTF-8", standalone=True
    )
    if enable_track_revisions:
        _enable_track_revisions(entries)

    if dry_run:
        return {
            "output": str(dst_docx),
            "dry_run": True,
            "bytes": 0,
            "applied_count": len(applied),
            "skipped_count": len(skipped),
            "deduped_comment_bubbles": deduped_comment_bubbles,
            "xml_del_count": len(list(doc_root.iter(f"{W}del"))),
            "xml_ins_count": len(list(doc_root.iter(f"{W}ins"))),
            "xml_comment_count": len(list(comments_root.iter(f"{W}comment"))),
            "track_revisions_enabled": enable_track_revisions,
            "all_accept_ok": all(a["accept_ok"] for a in applied),
            "all_reject_ok": all(a["reject_ok"] for a in applied),
            "applied": applied,
            "skipped": skipped,
        }

    dst_docx.parent.mkdir(parents=True, exist_ok=True)
    # Serialize concurrent writers targeting the same canonical output path and
    # NEVER replace dst_docx unless Accept-All and Reject-All checks both pass.
    lock_key = hashlib.sha256(str(dst_docx.resolve()).encode("utf-8")).hexdigest()[:16]
    lock_dir = Path(tempfile.gettempdir()) / "dtc_locks"
    lock_dir.mkdir(parents=True, exist_ok=True)
    lock_path = lock_dir / f".dtc_{lock_key}.lock"
    with open(lock_path, "a+", encoding="utf-8") as lock_fh:
        fcntl.flock(lock_fh.fileno(), fcntl.LOCK_EX)
        fd, tmp_name = tempfile.mkstemp(
            prefix=".dtc_", suffix=".docx.tmp", dir=str(dst_docx.parent)
        )
        os.close(fd)
        tmp_path = Path(tmp_name)
        try:
            with zipfile.ZipFile(tmp_path, "w", zipfile.ZIP_DEFLATED) as zout:
                for name, data in entries.items():
                    zout.writestr(name, data)

            with zipfile.ZipFile(tmp_path, "r") as zcheck:
                vdoc = parse_xml_bytes(read_zip_member_safe(zcheck, "word/document.xml"))
                vcom = parse_xml_bytes(read_zip_member_safe(zcheck, "word/comments.xml"))
                vset = parse_xml_bytes(read_zip_member_safe(zcheck, "word/settings.xml"))
                all_accept_ok = all(a["accept_ok"] for a in applied)
                all_reject_ok = all(a["reject_ok"] for a in applied)
                report = {
                    "output": str(dst_docx),
                    "dry_run": False,
                    "written": False,
                    "bytes": 0,
                    "applied_count": len(applied),
                    "skipped_count": len(skipped),
                    "deduped_comment_bubbles": deduped_comment_bubbles,
                    "xml_del_count": len(list(vdoc.iter(f"{W}del"))),
                    "xml_ins_count": len(list(vdoc.iter(f"{W}ins"))),
                    "xml_comment_count": len(list(vcom.iter(f"{W}comment"))),
                    "track_revisions_enabled": vset.find(f"{W}trackRevisions") is not None,
                    "all_accept_ok": all_accept_ok,
                    "all_reject_ok": all_reject_ok,
                    "applied": applied,
                    "skipped": skipped,
                }
            if not (all_accept_ok and all_reject_ok):
                tmp_path.unlink(missing_ok=True)
                return report
            report["bytes"] = tmp_path.stat().st_size
            os.replace(tmp_path, dst_docx)
            report["written"] = True
        except Exception:
            if tmp_path.exists():
                tmp_path.unlink(missing_ok=True)
            raise
    return report


def main() -> int:
    args = sys.argv[1:]
    dry_run = False
    if "--dry-run" in args:
        dry_run = True
        args = [a for a in args if a != "--dry-run"]
    if len(args) != 3:
        print(
            "Usage: docx_track_changes.py <src.docx> <dst.docx> <revisions.json> [--dry-run]",
            file=sys.stderr,
        )
        return 2
    src, dst, rev_json = Path(args[0]), Path(args[1]), Path(args[2])
    raw = json.loads(rev_json.read_text(encoding="utf-8"))
    items = [
        RevisionItem(
            old=entry["old"],
            new=entry.get("new"),
            comment=entry["comment"],
            author=entry.get("author") or DEFAULT_AUTHOR,
            para_hint=entry.get("para_hint"),
            replace_all=bool(entry.get("replace_all")),
        )
        for entry in raw
    ]
    report = apply_track_changes(src, dst, items, dry_run=dry_run)
    print(json.dumps(report, ensure_ascii=False, indent=2))
    return 0 if report["all_accept_ok"] and report["all_reject_ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
