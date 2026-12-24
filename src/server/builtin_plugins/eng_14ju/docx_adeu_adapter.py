#!/usr/bin/env python3
"""Clean public-API adapter over adeu 4.2.2 (RedlineEngine) with OOXML safety gates."""

from __future__ import annotations

import collections
import contextlib
import fcntl
import hashlib
import io
import json
import logging
import os
import re
import sys
import tempfile
import threading
import time
import zipfile
from collections import Counter
from pathlib import Path
from typing import Any, Iterator

import adeu
import structlog
from adeu.models import EditComment
from lxml import etree

_SCRIPT_DIR = Path(__file__).resolve().parent
if str(_SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(_SCRIPT_DIR))

import docx_track_changes as dtc  # noqa: E402

W = dtc.W
PINNED_ADEU_VERSION = "4.2.2"
PINNED_ADEU_MAJOR = PINNED_ADEU_VERSION.split(".", 1)[0]
_STORY_RE = re.compile(r"^word/(?:document|header\d+|footer\d+|footnotes|endnotes)\.xml$")
_COMMENTS_RE = re.compile(r"^word/comments\d*\.xml$")
_ANCHOR_TAGS = (f"{W}commentRangeStart", f"{W}commentRangeEnd", f"{W}commentReference")
_STORY_LABELS = {
    f"{W}hdr": "header",
    f"{W}ftr": "footer",
    f"{W}footnotes": "footnote",
    f"{W}endnotes": "endnote",
}
_NON_BODY_STORY_NAMES = frozenset((*_STORY_LABELS.values(), "textbox", "non-body"))
_ALREADY_COMPRESSED_EXT = (".png", ".jpg", ".jpeg", ".gif", ".webp", ".mp4", ".zip")
_MD_BLOCK_MARKER_RE = re.compile(r"^(?:#+\s|[-*]\s|1\.\s)")
_HEADING_STYLE_NAME_RE = re.compile(r"^(?:heading\s*[1-9]|title|subtitle)$", re.IGNORECASE)
_STRUCTLOG_LOCK = threading.Lock()
_LOGGER = logging.getLogger("docx_adeu_adapter")
if not _LOGGER.handlers:
    _h = logging.StreamHandler(sys.stderr)
    _h.setFormatter(logging.Formatter("%(message)s"))
    _LOGGER.addHandler(_h)
    _LOGGER.setLevel(logging.INFO)
    _LOGGER.propagate = False


def _validate_zip_bytes(data: bytes, check_crc: bool = True, parse_xml: bool = True) -> dict[str, bytes]:
    with zipfile.ZipFile(io.BytesIO(data), "r") as zf:
        if check_crc and (bad := zf.testzip()) is not None:
            raise ValueError(f"corrupt zip member: {bad}")
        entries = dtc.read_zip_entries_safe(zf)
    if parse_xml:
        for name, body in entries.items():
            if name.endswith((".xml", ".rels")):
                dtc.parse_xml_bytes(body)
    return entries


def _parse_story_roots(entries: dict[str, bytes]) -> dict[str, etree._Element]:
    return {n: dtc.parse_xml_bytes(entries[n]) for n in sorted(entries) if _STORY_RE.match(n)}


def _story_texts_from_roots(roots: dict[str, etree._Element]) -> dict[str, dict[str, list[str]]]:
    out: dict[str, dict[str, list[str]]] = {}
    for name, root in roots.items():
        paras = list(root.iter(f"{W}p"))
        out[name] = {
            "accept": [dtc._accept_text_recursive(p) for p in paras],
            "reject": [dtc._reject_text_recursive(p) for p in paras],
        }
    return out


def _story_texts(entries: dict[str, bytes]) -> dict[str, dict[str, list[str]]]:
    return _story_texts_from_roots(_parse_story_roots(entries))


def _comment_ids(entries: dict[str, bytes], roots: dict[str, etree._Element]) -> set[str]:
    reserved = {
        wid
        for n in sorted(entries)
        if _COMMENTS_RE.match(n)
        for el in dtc.parse_xml_bytes(entries[n]).iter(f"{W}comment")
        if (wid := el.get(f"{W}id")) is not None
    }
    reserved.update(
        wid for r in roots.values() for el in r.iter(*_ANCHOR_TAGS) if (wid := el.get(f"{W}id")) is not None
    )
    return reserved


def _comment_text(comment_el: etree._Element) -> str:
    paras = ["".join(t.text or "" for t in p.iter(f"{W}t")) for p in comment_el.findall(f"{W}p")]
    return "\n".join(paras).replace("\r\n", "\n")


def _comments_counter(entries: dict[str, bytes]) -> Counter[tuple[str, str]]:
    counts: Counter[tuple[str, str]] = Counter()
    for name in sorted(entries):
        if not _COMMENTS_RE.match(name):
            continue
        root = dtc.parse_xml_bytes(entries[name])
        for el in root.findall(f"{W}comment"):
            counts[(el.get(f"{W}author") or "", _comment_text(el))] += 1
    return counts


def _find_comments_part(entries: dict[str, bytes]) -> str | None:
    rels_path = "word/_rels/document.xml.rels"
    if rels_path in entries:
        rels_root = dtc.parse_xml_bytes(entries[rels_path])
        for rel in rels_root:
            if rel.get("Type") == dtc.COMMENTS_REL_TYPE:
                target = (rel.get("Target") or "").lstrip("/")
                if not target:
                    continue
                part = target if target.startswith("word/") else f"word/{target}"
                if part in entries:
                    return part
    for name in sorted(entries):
        if _COMMENTS_RE.match(name):
            return name
    return None


def _is_inside_textbox(el: etree._Element) -> bool:
    cur: etree._Element | None = el
    while cur is not None:
        if cur.tag == f"{W}txbxContent":
            return True
        cur = cur.getparent()
    return False


def _collect_heading_style_ids(entries: dict[str, bytes]) -> set[str]:
    """Return paragraph style IDs that resolve to ECMA-376 headings via outlineLvl or name."""
    styles_bytes = entries.get("word/styles.xml")
    if not styles_bytes:
        return set()
    styles_root = dtc.parse_xml_bytes(styles_bytes)
    style_meta: dict[str, tuple[str | None, str, int | None]] = {}
    for st in styles_root.findall(f"{W}style"):
        if st.get(f"{W}type") != "paragraph":
            continue
        sid = st.get(f"{W}styleId")
        if not sid:
            continue
        based_el = st.find(f"{W}basedOn")
        based_on = based_el.get(f"{W}val") if based_el is not None else None
        name_el = st.find(f"{W}name")
        name_val = (name_el.get(f"{W}val") or "").strip() if name_el is not None else ""
        p_pr = st.find(f"{W}pPr")
        olvl_el = p_pr.find(f"{W}outlineLvl") if p_pr is not None else None
        olvl: int | None = None
        if olvl_el is not None and (raw_val := olvl_el.get(f"{W}val")) is not None:
            try:
                olvl = int(raw_val)
            except ValueError:
                olvl = None
        style_meta[sid] = (based_on, name_val, olvl)

    cache: dict[str, bool] = {}

    def _resolves_heading(sid: str, visiting: set[str]) -> bool:
        if sid in cache:
            return cache[sid]
        if sid in visiting or sid not in style_meta:
            return False
        visiting.add(sid)
        based_on, name_val, olvl = style_meta[sid]
        if olvl is not None:
            res = 0 <= olvl < 9
        elif _HEADING_STYLE_NAME_RE.match(name_val) or _HEADING_STYLE_NAME_RE.match(sid):
            res = True
        elif based_on:
            res = _resolves_heading(based_on, visiting)
        else:
            res = False
        visiting.discard(sid)
        cache[sid] = res
        return res

    return {sid for sid in style_meta if _resolves_heading(sid, set())}


def _collect_doc_paragraph_texts(
    entries: dict[str, bytes],
    orig_roots: dict[str, etree._Element],
) -> tuple[set[str], set[str]]:
    """Return (heading_para_texts, all_para_texts) for word/document.xml paragraphs."""
    doc_root = orig_roots.get("word/document.xml")
    if doc_root is None:
        return set(), set()
    heading_style_ids = _collect_heading_style_ids(entries)
    heading_texts: set[str] = set()
    all_texts: set[str] = set()
    for p_el in doc_root.iter(f"{W}p"):
        vis = dtc._accept_text_recursive(p_el).strip()
        if not vis:
            continue
        all_texts.add(vis)
        p_pr = p_el.find(f"{W}pPr")
        is_heading = False
        if p_pr is not None:
            olvl_el = p_pr.find(f"{W}outlineLvl")
            if olvl_el is not None and (raw_val := olvl_el.get(f"{W}val")) is not None:
                try:
                    is_heading = 0 <= int(raw_val) < 9
                except ValueError:
                    is_heading = False
            else:
                ps_el = p_pr.find(f"{W}pStyle")
                sid = ps_el.get(f"{W}val") if ps_el is not None else None
                is_heading = bool(sid and sid in heading_style_ids)
        if is_heading:
            heading_texts.add(vis)
    return heading_texts, all_texts


def _target_in_main_body(
    roots: dict[str, etree._Element],
    target: str,
    para_hint: int | None = None,
    replace_all: bool = False,
) -> bool:
    doc_root = roots.get("word/document.xml")
    if doc_root is None:
        return False
    paras = list(doc_root.iter(f"{W}p"))
    if para_hint is not None and not replace_all:
        return _validate_para_hint(paras, para_hint, target) is None
    return any(
        not _is_inside_textbox(p_el) and target in dtc._accept_text_recursive(p_el)
        for p_el in paras
    )


def _find_non_body_stories(roots: dict[str, etree._Element], target: str) -> list[str]:
    found: list[str] = []
    for name, root in roots.items():
        if name == "word/document.xml":
            if any(
                _is_inside_textbox(p_el) and target in dtc._accept_text_recursive(p_el)
                for p_el in root.iter(f"{W}p")
            ):
                found.append("textbox")
            continue
        label = _STORY_LABELS.get(root.tag, "non-body")
        for p_el in root.iter(f"{W}p"):
            if target in dtc._accept_text_recursive(p_el):
                story = "textbox" if _is_inside_textbox(p_el) else label
                if story not in found:
                    found.append(story)
    return found


def _collect_accept_spans_with_ins_author(
    node: etree._Element,
    ins_author: str | None = None,
) -> list[tuple[str, str | None]]:
    spans: list[tuple[str, str | None]] = []
    for child in node:
        if child.tag == f"{W}del":
            continue
        if child.tag == f"{W}ins":
            next_author = child.get(f"{W}author")
            spans.extend(_collect_accept_spans_with_ins_author(child, next_author))
        elif child.tag in dtc._TRANSPARENT_WRAPPERS:
            spans.extend(_collect_accept_spans_with_ins_author(child, ins_author))
        elif child.tag == f"{W}r":
            vis = dtc._run_visible_text(child, deleted=False)
            if vis:
                spans.append((vis, ins_author))
    return spans


def _collect_accept_text_and_bookmarks(
    node: etree._Element,
    parts: list[str],
    bm_offsets: list[int],
    cursor: int = 0,
) -> int:
    for child in node:
        if child.tag == f"{W}del":
            continue
        if child.tag in (f"{W}bookmarkStart", f"{W}bookmarkEnd"):
            bm_offsets.append(cursor)
            continue
        if child.tag == f"{W}ins" or child.tag in dtc._TRANSPARENT_WRAPPERS:
            cursor = _collect_accept_text_and_bookmarks(child, parts, bm_offsets, cursor)
        elif child.tag == f"{W}r":
            vis = dtc._run_visible_text(child, deleted=False)
            if vis:
                parts.append(vis)
                cursor += len(vis)
    return cursor


def _spans_bookmark_boundary(
    roots: dict[str, etree._Element],
    target: str,
    replace_all: bool,
) -> bool:
    """Return True when target spans across a <w:bookmarkStart>/<w:bookmarkEnd> tag.

    adeu 4.2.2 serializes bookmark markers inline as literal '{#<name>}' tokens
    inside <w:t> when a replacement crosses a bookmark boundary, corrupting
    accept-all text and failing verification.
    """
    if not target:
        return False
    for root in roots.values():
        for p_el in root.iter(f"{W}p"):
            parts: list[str] = []
            bm_offsets: list[int] = []
            _collect_accept_text_and_bookmarks(p_el, parts, bm_offsets)
            if not parts or not bm_offsets:
                continue
            full_text = "".join(parts)
            pos = full_text.find(target)
            while pos >= 0:
                end = pos + len(target)
                if any(pos < off < end for off in bm_offsets):
                    return True
                if not replace_all:
                    return False
                pos = full_text.find(target, pos + len(target))
    return False


def _overlaps_foreign_insertion(
    roots: dict[str, etree._Element],
    target: str,
    author: str,
    replace_all: bool,
) -> bool:
    if not target:
        return False
    for root in roots.values():
        for p_el in root.iter(f"{W}p"):
            pieces = _collect_accept_spans_with_ins_author(p_el)
            if not pieces:
                continue
            full_text = "".join(txt for txt, _ in pieces)
            pos = full_text.find(target)
            if pos < 0:
                continue
            ranges: list[tuple[int, int, str | None]] = []
            cursor = 0
            for txt, ins_author in pieces:
                ranges.append((cursor, cursor + len(txt), ins_author))
                cursor += len(txt)
            while pos >= 0:
                end = pos + len(target)
                if any(
                    r_end > pos and r_start < end and ins_author is not None and ins_author != author
                    for r_start, r_end, ins_author in ranges
                ):
                    return True
                if not replace_all:
                    return False
                pos = full_text.find(target, pos + len(target))
    return False


def _choose_primary_author(revisions: list[dtc.RevisionItem]) -> str:
    if not revisions:
        return dtc.DEFAULT_AUTHOR
    counts: collections.Counter[str] = collections.Counter(
        it.author for it in revisions if it.new is not None
    )
    if counts:
        best_count = max(counts.values())
        for it in revisions:
            if it.new is not None and counts[it.author] == best_count:
                return it.author
    return revisions[0].author


@contextlib.contextmanager
def _capture_dropped_comments() -> Iterator[list[dict[str, str]]]:
    """Capture adeu's structured structlog warnings for comments dropped outside main story."""
    dropped: list[dict[str, str]] = []
    with _STRUCTLOG_LOCK:
        prev_cfg = dict(structlog.get_config())
        prev_processors = list(prev_cfg.get("processors") or ())

        def _capture_processor(
            _logger: Any,
            method_name: str,
            event_dict: dict[str, Any],
        ) -> dict[str, Any]:
            story = event_dict.get("story")
            text = event_dict.get("text")
            if (
                method_name == "warning"
                and isinstance(story, str)
                and story in _NON_BODY_STORY_NAMES
                and isinstance(text, str)
            ):
                dropped.append({
                    "story": story,
                    "text": text,
                    "reason": "comment_outside_main_story",
                })
            return event_dict

        new_cfg = dict(prev_cfg)
        new_cfg["processors"] = [_capture_processor, *prev_processors]
        structlog.configure(**new_cfg)
        try:
            yield dropped
        finally:
            structlog.configure(**prev_cfg)


def renumber_duplicate_revision_ids(entries: dict[str, bytes]) -> dict[str, int]:
    """Make all <w:ins>/<w:del> w:id unique across stories and disjoint from comment IDs."""
    names = sorted(n for n in entries if _STORY_RE.match(n))
    roots = {n: dtc.parse_xml_bytes(entries[n]) for n in names}
    reserved = _comment_ids(entries, roots)
    max_id = max((int(x) for x in reserved if x.isdigit()), default=0)
    for r in roots.values():
        for el in r.iter(f"{W}ins", f"{W}del"):
            if (wid := el.get(f"{W}id")) and wid.isdigit():
                max_id = max(max_id, int(wid))
    seen: set[str] = set()
    dup_fixed = col_fixed = 0
    for name in names:
        changed = False
        for el in roots[name].iter(f"{W}ins", f"{W}del"):
            wid = el.get(f"{W}id")
            if wid is None or wid in seen or wid in reserved:
                col_fixed += int(wid is not None and wid in reserved)
                dup_fixed += int(wid is None or wid not in reserved)
                max_id += 1
                el.set(f"{W}id", str(max_id))
                seen.add(str(max_id))
                changed = True
            else:
                seen.add(wid)
        if changed:
            entries[name] = etree.tostring(roots[name], xml_declaration=True, encoding="UTF-8", standalone=True)
    return {"dup_ids_fixed": dup_fixed, "comment_collisions_fixed": col_fixed}


def ensure_track_revisions(entries: dict[str, bytes]) -> bool:
    """Idempotently enable <w:trackRevisions/> in word/settings.xml."""
    dtc._enable_track_revisions(entries)
    return dtc.parse_xml_bytes(entries["word/settings.xml"]).find(f"{W}trackRevisions") is not None


def _verify_entries(
    orig: dict[str, dict[str, list[str]]],
    entries: dict[str, bytes],
    applied: list[dtc.RevisionItem],
    require_track: bool,
) -> dict[str, Any]:
    roots = _parse_story_roots(entries)
    after = _story_texts_from_roots(roots)
    bad_stories = [
        n
        for n in sorted(set(orig) | set(after))
        if orig.get(n, {}).get("reject") != after.get(n, {}).get("reject")
    ]
    reject_mismatches = sum(
        sum(a != b for a, b in zip(orig[n]["reject"], after[n]["reject"], strict=False))
        + abs(len(orig[n]["reject"]) - len(after[n]["reject"]))
        for n in set(orig) & set(after)
    ) + sum(1 for n in bad_stories if n not in orig or n not in after)
    acc_text = "\n".join(line for st in after.values() for line in st["accept"])
    new_texts = [it.new for it in applied if it.new is not None]
    accept_ok = all(it.new in acc_text for it in applied if it.new)
    for it in applied:
        if it.new is None and not new_texts and it.old not in acc_text:
            accept_ok = False
        if (
            it.replace_all
            and it.new is not None
            and it.old not in it.new
            and not any(it.old in nt for nt in new_texts)
            and it.old in acc_text
        ):
            accept_ok = False
    if not applied:
        accept_ok = all(orig[n]["accept"] == after.get(n, {}).get("accept") for n in orig)
    reserved = _comment_ids(entries, roots)
    del_ids = [el.get(f"{W}id") for r in roots.values() for el in r.iter(f"{W}del") if el.get(f"{W}id") is not None]
    ins_ids = [el.get(f"{W}id") for r in roots.values() for el in r.iter(f"{W}ins") if el.get(f"{W}id") is not None]
    rev_ids = del_ids + ins_ids
    dup_ids = len(rev_ids) - len(set(rev_ids))
    overlaps = len(set(rev_ids) & reserved)
    comment_node_count = sum(
        len(dtc.parse_xml_bytes(data).findall(f"{W}comment"))
        for name, data in entries.items()
        if _COMMENTS_RE.match(name)
    )
    track_ok = (
        "word/settings.xml" in entries
        and dtc.parse_xml_bytes(entries["word/settings.xml"]).find(f"{W}trackRevisions") is not None
    )
    ok = not bad_stories and accept_ok and dup_ids == 0 and overlaps == 0 and (track_ok or not require_track)
    return {
        "all_accept_ok": accept_ok,
        "all_reject_ok": not bad_stories,
        "strict_reject_mismatches": reject_mismatches,
        "track_revisions_enabled": track_ok,
        "dup_ids": dup_ids,
        "comment_id_overlaps": overlaps,
        "xml_del_count": len(del_ids),
        "xml_ins_count": len(ins_ids),
        "xml_comment_count": comment_node_count,
        "verification_ok": ok,
    }


def _validate_para_hint(all_doc_paras: list[etree._Element], para_hint: int, target: str) -> str | None:
    if para_hint < 0 or para_hint >= len(all_doc_paras):
        return "para_hint_out_of_range"
    runs = dtc._collect_direct_text_runs(all_doc_paras[para_hint])
    full_text = "".join(r["text"] for r in runs)
    if target not in full_text:
        return "target_not_found_in_para_hint"
    return None


def _write_entries_zip(path: Path, entries: dict[str, bytes]) -> None:
    with zipfile.ZipFile(path, "w") as zf:
        for name, data in entries.items():
            # Skip re-deflating already compressed media to cut 8MB write latency sharply.
            ctype = (
                zipfile.ZIP_STORED
                if name.startswith("word/media/") and name.lower().endswith(_ALREADY_COMPRESSED_EXT)
                else zipfile.ZIP_DEFLATED
            )
            zf.writestr(name, data, compress_type=ctype)


def _apply_dtc_items(
    entries: dict[str, bytes],
    dtc_items: list[tuple[int, dtc.RevisionItem]],
    orig_para_count: int,
    warnings: list[dict[str, Any]],
) -> tuple[dict[str, bytes], dict[int, dtc.RevisionItem], dict[int, dict[str, Any]], dict[int, int], bool, int]:
    """Run fallback items through docx_track_changes while preserving existing comment part identity."""
    applied_by_idx: dict[int, dtc.RevisionItem] = {}
    skipped_by_idx: dict[int, dict[str, Any]] = {}
    occ_by_idx: dict[int, int] = {}
    if not dtc_items:
        return entries, applied_by_idx, skipped_by_idx, occ_by_idx, False, 0

    doc_root = dtc.parse_xml_bytes(entries["word/document.xml"])
    all_doc_paras = list(doc_root.iter(f"{W}p"))
    para_count_shifted = len(all_doc_paras) != orig_para_count

    runnable: list[tuple[int, dtc.RevisionItem]] = []
    for idx, it in dtc_items:
        if it.para_hint is not None and not it.replace_all:
            if para_count_shifted:
                reason = "para_hint_shifted_after_adeu"
                skipped_by_idx[idx] = {"old": it.old, "para_hint": it.para_hint, "reason": reason}
                warnings.append({"old": it.old, "para_hint": it.para_hint, "reason": reason})
                continue
            pin_err = _validate_para_hint(all_doc_paras, it.para_hint, it.old)
            if pin_err is not None:
                skipped_by_idx[idx] = {"old": it.old, "para_hint": it.para_hint, "reason": pin_err}
                warnings.append({"old": it.old, "para_hint": it.para_hint, "reason": pin_err})
                continue
        runnable.append((idx, it))

    if not runnable:
        return entries, applied_by_idx, skipped_by_idx, occ_by_idx, False, 0

    existing_comments_part = _find_comments_part(entries)
    bridge_comments = (
        existing_comments_part is not None
        and existing_comments_part != "word/comments.xml"
        and "word/comments.xml" not in entries
    )
    orig_rels = entries.get("word/_rels/document.xml.rels")
    orig_ct = entries.get("[Content_Types].xml")

    with tempfile.TemporaryDirectory(prefix="adeu_dtc_") as td:
        stage_in = Path(td) / "stage_in.docx"
        stage_out = Path(td) / "stage_out.docx"
        staged_entries = dict(entries)
        if bridge_comments and existing_comments_part is not None:
            # dtc writes to word/comments.xml; seed it from adeu's active comments part so IDs stay disjoint.
            staged_entries["word/comments.xml"] = entries[existing_comments_part]
        _write_entries_zip(stage_in, staged_entries)
        dtc_rep = dtc.apply_track_changes(
            stage_in,
            stage_out,
            [it for _, it in runnable],
            enable_track_revisions=False,
            dry_run=False,
        )
        dtc_failed = not dtc_rep.get("written", False)
        if dtc_failed:
            for idx, it in runnable:
                skipped_by_idx[idx] = {"old": it.old, "reason": "dtc_verification_failed"}
            return entries, applied_by_idx, skipped_by_idx, occ_by_idx, True, int(dtc_rep.get("deduped_comment_bubbles", 0) or 0)

        new_entries = _validate_zip_bytes(stage_out.read_bytes(), check_crc=False, parse_xml=False)
        if bridge_comments and existing_comments_part is not None:
            if "word/comments.xml" in new_entries:
                new_entries[existing_comments_part] = new_entries.pop("word/comments.xml")
            if orig_rels is not None:
                new_entries["word/_rels/document.xml.rels"] = orig_rels
            if orig_ct is not None:
                new_entries["[Content_Types].xml"] = orig_ct

    applied_by_pair: dict[tuple[str, str | None], list[dict[str, Any]]] = collections.defaultdict(list)
    for app in dtc_rep.get("applied") or ():
        applied_by_pair[(app["old"], app.get("new"))].append(app)
    skipped_by_old: dict[str, list[dict[str, Any]]] = collections.defaultdict(list)
    for sk in dtc_rep.get("skipped") or ():
        skipped_by_old[sk["old"]].append(sk)

    for idx, it in runnable:
        pair_hits = applied_by_pair[(it.old, it.new)]
        if it.replace_all and pair_hits:
            occ = len(pair_hits)
            pair_hits.clear()
        elif pair_hits:
            pair_hits.pop(0)
            occ = 1
        else:
            occ = 0
        if occ > 0:
            applied_by_idx[idx] = it
            occ_by_idx[idx] = occ
        else:
            sk_list = skipped_by_old[it.old]
            sk = sk_list.pop(0) if sk_list else {"old": it.old, "reason": "dtc_skipped"}
            skipped_by_idx[idx] = sk

    return new_entries, applied_by_idx, skipped_by_idx, occ_by_idx, False, int(dtc_rep.get("deduped_comment_bubbles", 0) or 0)


def _existing_comments_keys(entries: dict[str, bytes]) -> set[tuple[str, str]]:
    """Collect (author, normalized_text) keys already present in word/comments*.xml."""
    keys: set[tuple[str, str]] = set()
    for name in sorted(entries):
        if not _COMMENTS_RE.match(name):
            continue
        root = dtc.parse_xml_bytes(entries[name])
        for el in root.iter(f"{W}comment"):
            author = el.get(f"{W}author") or ""
            txt = "".join(t.text or "" for t in el.iter(f"{W}t"))
            norm = re.sub(r"\s+", " ", txt).strip()
            if norm:
                keys.add((author, norm))
    return keys


def _collapse_duplicate_adeu_comment_bubbles(
    engine: Any,
    receipt_by_pos: dict[int, dict[str, Any]],
) -> int:
    """Keep only the first main-body comment bubble per ModifyText via adeu's delete_comment.

    Preserves all <w:del>/<w:ins> revisions and clears all 4 coupled comment XML parts
    via CommentsManager.delete_comment plus matching range/reference markers in doc.element.
    """
    body = engine.doc.element.find(f"{W}body")
    if body is None:
        return 0
    order: dict[str, int] = {}
    for pos, el in enumerate(body.iter(f"{W}commentRangeStart")):
        cid = el.get(f"{W}id")
        if cid is not None and cid not in order:
            order[cid] = pos

    extra_ids: set[str] = set()
    for ed_rep in receipt_by_pos.values():
        if ed_rep.get("status") != "applied":
            continue
        raw_cids = [str(c) for c in (ed_rep.get("comment_ids") or ()) if c is not None]
        if len(raw_cids) <= 1:
            continue
        pairs = [(rc.removeprefix("Com:"), rc) for rc in raw_cids]
        ranked = sorted(pairs, key=lambda pair: (order.get(pair[0], 10**9), pair[0]))
        keep_xml_id, keep_raw = ranked[0]
        for xml_id, _raw in ranked[1:]:
            if xml_id != keep_xml_id:
                extra_ids.add(xml_id)
        ed_rep["comment_ids"] = [keep_raw]

    if not extra_ids:
        return 0

    cm = engine.comments_manager
    for ec in sorted(extra_ids):
        cm.delete_comment(ec)

    doc_el = engine.doc.element
    for tag in (f"{W}commentRangeStart", f"{W}commentRangeEnd", f"{W}commentReference"):
        for el in list(doc_el.iter(tag)):
            if el.get(f"{W}id") not in extra_ids:
                continue
            parent = el.getparent()
            if parent is None:
                continue
            parent.remove(el)
            if (
                tag == f"{W}commentReference"
                and parent.tag == f"{W}r"
                and all(ch.tag == f"{W}rPr" for ch in parent)
            ):
                grand = parent.getparent()
                if grand is not None:
                    grand.remove(parent)
    return len(extra_ids)


def _dedup_batch_revisions(
    revisions: list[dtc.RevisionItem],
    orig_roots: dict[str, etree._Element],
    src_entries: dict[str, bytes] | None = None,
) -> tuple[list[dtc.RevisionItem], list[dict[str, Any]], int]:
    """Deterministically deduplicate identical main-body comment text within/across batches.

    - Seeds seen_comments from existing word/comments*.xml in src_entries for cross-batch dedup.
    - Non-body targets (headers/footers) are left untouched so honest drop accounting stays intact.
    - Duplicate main-body pure comments (new is None) keep only the first occurrence.
    - Duplicate main-body comments on text edits keep every edit but attach the comment bubble once.
    """
    seen_comments: set[tuple[str, str]] = (
        _existing_comments_keys(src_entries) if src_entries else set()
    )
    kept: list[dtc.RevisionItem] = []
    deduped_comments: list[dict[str, Any]] = []
    deduped_bubbles = 0
    for it in revisions:
        norm_c = re.sub(r"\s+", " ", (it.comment or "")).strip()
        if not norm_c:
            kept.append(it)
            continue
        in_body = _target_in_main_body(
            orig_roots, it.old, para_hint=it.para_hint, replace_all=it.replace_all
        )
        if not in_body:
            kept.append(it)
            continue
        key = (it.author, norm_c)
        if key in seen_comments:
            if it.new is None:
                deduped_comments.append({"old": it.old, "reason": "duplicate_comment_dedup"})
                continue
            kept.append(
                dtc.RevisionItem(
                    old=it.old,
                    new=it.new,
                    comment="",
                    author=it.author,
                    para_hint=it.para_hint,
                    replace_all=it.replace_all,
                )
            )
            deduped_bubbles += 1
        else:
            seen_comments.add(key)
            kept.append(it)
    return kept, deduped_comments, deduped_bubbles


def apply_track_changes_adeu(
    src_docx: Path,
    dst_docx: Path,
    revisions: list[dtc.RevisionItem],
    enable_track_revisions: bool = True,
    dry_run: bool = False,
) -> dict[str, Any]:
    """Apply revisions via adeu's public RedlineEngine.process_batch API with fail-closed checks."""
    t0 = time.perf_counter()
    if src_docx.resolve() == dst_docx.resolve():
        raise ValueError("Refusing to overwrite source .docx in place")
    src_bytes = src_docx.read_bytes()
    src_entries = _validate_zip_bytes(src_bytes)
    orig_roots = _parse_story_roots(src_entries)
    orig_stories = _story_texts_from_roots(orig_roots)
    orig_para_count = (
        len(list(orig_roots["word/document.xml"].iter(f"{W}p")))
        if "word/document.xml" in orig_roots
        else 0
    )

    adeu_ver = adeu.version("adeu")
    warnings: list[dict[str, Any]] = []
    if adeu_ver.split(".", 1)[0] != PINNED_ADEU_MAJOR:
        warnings.append({
            "reason": "adeu_major_version_incompatible",
            "expected": PINNED_ADEU_VERSION,
            "actual": adeu_ver,
        })

    heading_para_texts, all_para_texts = _collect_doc_paragraph_texts(src_entries, orig_roots)
    revisions, deduped_comments, deduped_comment_bubbles = _dedup_batch_revisions(
        revisions, orig_roots, src_entries
    )
    primary_author = _choose_primary_author(revisions)
    adeu_group: list[tuple[int, dtc.RevisionItem, adeu.ModifyText]] = []
    dtc_group: list[tuple[int, dtc.RevisionItem]] = []
    routed_to_fallback: list[dict[str, Any]] = []

    for idx, it in enumerate(revisions):
        if it.para_hint is not None and not it.replace_all:
            dtc_group.append((idx, it))
            routed_to_fallback.append({"index": idx, "old": it.old, "reason": "para_hint_exact_pin"})
            continue
        if it.para_hint is not None and it.replace_all:
            warnings.append({"old": it.old, "para_hint": it.para_hint, "reason": "para_hint_unsupported"})
        if it.new is not None and it.author != primary_author:
            dtc_group.append((idx, it))
            routed_to_fallback.append({"index": idx, "old": it.old, "reason": "multi_author_edit"})
            continue
        if it.new is not None and _overlaps_foreign_insertion(orig_roots, it.old, it.author, it.replace_all):
            dtc_group.append((idx, it))
            routed_to_fallback.append({"index": idx, "old": it.old, "reason": "targets_foreign_insertion"})
            continue
        if it.new is not None and _spans_bookmark_boundary(orig_roots, it.old, it.replace_all):
            dtc_group.append((idx, it))
            routed_to_fallback.append({"index": idx, "old": it.old, "reason": "adeu_bookmark_span_guard"})
            continue
        effective_new = it.old if it.new is None else it.new
        old_stripped = it.old.strip()
        if effective_new and "\n\n" not in effective_new and old_stripped:
            # adeu 4.2.2 rewrites full heading paragraphs and markdown block-marker
            # replacements via PARAGRAPH_REPLACE, inserting an extra <w:p> that breaks
            # reject-all invariants and mutates pure comments into delete+insert pairs.
            if old_stripped in heading_para_texts:
                dtc_group.append((idx, it))
                routed_to_fallback.append({
                    "index": idx,
                    "old": it.old,
                    "reason": "adeu_heading_paragraph_replace_guard",
                })
                continue
            if _MD_BLOCK_MARKER_RE.match(effective_new.lstrip()) and old_stripped in all_para_texts:
                dtc_group.append((idx, it))
                routed_to_fallback.append({
                    "index": idx,
                    "old": it.old,
                    "reason": "adeu_block_marker_paragraph_replace_guard",
                })
                continue
        ed = adeu.ModifyText(
            target_text=it.old,
            new_text=it.old if it.new is None else it.new,
            match_mode="all" if it.replace_all else "first",
            comment=[EditComment(text=it.comment, author=it.author)] if it.comment else None,
        )
        adeu_group.append((idx, it, ed))

    applied_by_idx: dict[int, dtc.RevisionItem] = {}
    skipped_by_idx: dict[int, dict[str, Any]] = {}
    occ_by_idx: dict[int, int] = {}
    dropped_comments: list[dict[str, str]] = []
    adeu_skipped_details: list[str] = []
    out_entries: dict[str, bytes] = dict(src_entries)

    if adeu_group:
        before_comments = _comments_counter(src_entries)
        engine = adeu.RedlineEngine(io.BytesIO(src_bytes), author=primary_author)
        with _capture_dropped_comments() as captured_drops:
            receipt = engine.process_batch([ed for _, _, ed in adeu_group], partial=True)
        dropped_comments.extend(captured_drops)
        adeu_skipped_details = list(engine.skipped_details or receipt.get("skipped_details") or ())
        receipt_by_pos = {
            int(r["index"]): r for r in (receipt.get("edits") or ()) if isinstance(r, dict) and "index" in r
        }
        deduped_comment_bubbles += _collapse_duplicate_adeu_comment_bubbles(engine, receipt_by_pos)
        out_entries = _validate_zip_bytes(engine.save_to_stream().getvalue(), check_crc=False, parse_xml=False)
        after_comments = _comments_counter(out_entries)
        remaining_minted = after_comments - before_comments

        dropped_by_text: dict[str, list[dict[str, str]]] = collections.defaultdict(list)
        for dc in dropped_comments:
            dropped_by_text[dc["text"]].append(dc)

        # Reconcile edits that attach comments onto disk first so Counter accounting stays exact.
        for pos, (idx, it, _ed) in enumerate(adeu_group):
            ed_rep = receipt_by_pos.get(pos) or {}
            status = ed_rep.get("status")
            comment_ids = list(ed_rep.get("comment_ids") or ())
            if status != "applied":
                if it.new is None and it.comment:
                    non_body = _find_non_body_stories(orig_roots, it.old)
                    if non_body and not _target_in_main_body(orig_roots, it.old):
                        story = non_body[0]
                        dc = {
                            "story": story,
                            "text": it.comment,
                            "reason": "comment_outside_main_story",
                        }
                        # process_batch pre-rejects non-body pure comments before emitting structlog drop warnings.
                        dropped_comments.append(dc)
                        dropped_by_text[it.comment].append(dc)
                        skipped_by_idx[idx] = {
                            "old": it.old,
                            "reason": "comment_outside_main_story",
                            "story": story,
                        }
                        continue
                skipped_by_idx[idx] = {
                    "old": it.old,
                    "reason": ed_rep.get("error") or "adeu_skipped",
                }
                continue

            if it.new is None and it.comment:
                key = (it.author, it.comment)
                verified_comments = min(len(comment_ids), remaining_minted.get(key, 0))
                drops = dropped_by_text.get(it.comment, [])
                if verified_comments <= 0:
                    skip_entry: dict[str, Any] = {
                        "old": it.old,
                        "reason": "comment_outside_main_story" if drops else "comment_not_attached",
                    }
                    if drops:
                        skip_entry["story"] = drops[0]["story"]
                    skipped_by_idx[idx] = skip_entry
                    continue
                remaining_minted[key] -= verified_comments
                applied_by_idx[idx] = it
                occ_by_idx[idx] = verified_comments
                if drops:
                    warnings.append({
                        "old": it.old,
                        "reason": "partial_comment_outside_main_story",
                        "dropped_count": len(drops),
                        "attached_count": verified_comments,
                    })
                continue

            if it.comment and comment_ids:
                key = (it.author, it.comment)
                used = min(len(comment_ids), remaining_minted.get(key, 0))
                if used > 0:
                    remaining_minted[key] -= used
            applied_by_idx[idx] = it
            occ_by_idx[idx] = int(ed_rep.get("occurrences_modified", 0) or 0)

    dtc_failed = False
    if dtc_group:
        out_entries, dtc_app, dtc_skip, dtc_occ, dtc_failed, dtc_dedup_bubbles = _apply_dtc_items(
            out_entries, dtc_group, orig_para_count, warnings
        )
        deduped_comment_bubbles += dtc_dedup_bubbles
        applied_by_idx.update(dtc_app)
        skipped_by_idx.update(dtc_skip)
        occ_by_idx.update(dtc_occ)

    applied_items = [applied_by_idx[i] for i in range(len(revisions)) if i in applied_by_idx]
    skipped_items = [skipped_by_idx[i] for i in range(len(revisions)) if i in skipped_by_idx]
    applied_occurrences_count = sum(occ_by_idx.values())
    total_applied = len(applied_items)
    total_skipped = len(skipped_items)

    renum = renumber_duplicate_revision_ids(out_entries)
    if enable_track_revisions:
        ensure_track_revisions(out_entries)
    checks = _verify_entries(orig_stories, out_entries, applied_items, enable_track_revisions)
    if dtc_failed:
        checks["verification_ok"] = False

    report: dict[str, Any] = {
        "output": str(dst_docx),
        "engine": f"adeu=={adeu_ver}",
        "dry_run": dry_run,
        "written": False,
        "bytes": 0,
        "applied_count": total_applied,
        "skipped_count": total_skipped,
        "applied_items_count": total_applied,
        "applied_occurrences_count": applied_occurrences_count,
        "dropped_comments": dropped_comments,
        "deduped_comments": deduped_comments,
        "deduped_comment_bubbles": deduped_comment_bubbles,
        "warnings": warnings,
        "skipped": skipped_items,
        "adeu_skipped_details": adeu_skipped_details,
        "routed_to_fallback": routed_to_fallback,
        **renum,
        **checks,
    }
    if not dry_run and checks["verification_ok"]:
        dst_docx.parent.mkdir(parents=True, exist_ok=True)
        lock_key = hashlib.sha256(str(dst_docx.resolve()).encode("utf-8")).hexdigest()[:16]
        lock_dir = Path(tempfile.gettempdir()) / "adeu_locks"
        lock_dir.mkdir(parents=True, exist_ok=True)
        with open(lock_dir / f".adeu_{lock_key}.lock", "a+", encoding="utf-8") as lock_fh:
            fcntl.flock(lock_fh.fileno(), fcntl.LOCK_EX)
            fd, tmp_name = tempfile.mkstemp(prefix=".adeu_", suffix=".docx.tmp", dir=str(dst_docx.parent))
            os.close(fd)
            tmp_path = Path(tmp_name)
            try:
                _write_entries_zip(tmp_path, out_entries)
                # Final integrity gate on the written archive before atomic replace.
                with zipfile.ZipFile(tmp_path, "r") as zf_chk:
                    if (bad := zf_chk.testzip()) is not None:
                        raise ValueError(f"written zip corrupt member: {bad}")
                os.chmod(tmp_path, 0o644)
                report["bytes"] = tmp_path.stat().st_size
                os.replace(tmp_path, dst_docx)
                report["written"] = True
            except Exception:
                tmp_path.unlink(missing_ok=True)
                raise
    report["duration_ms"] = round((time.perf_counter() - t0) * 1000.0, 2)
    _LOGGER.info(
        json.dumps(
            {
                "event": "adeu_apply",
                "duration_ms": report["duration_ms"],
                "applied": total_applied,
                "skipped": total_skipped,
                "routed_to_fallback": len(routed_to_fallback),
                "dropped_comments": len(report["dropped_comments"]),
                "dup_ids_fixed": report["dup_ids_fixed"],
                "comment_collisions_fixed": report["comment_collisions_fixed"],
                "reject_ok": report["all_reject_ok"],
                "accept_ok": report["all_accept_ok"],
                "written": report["written"],
                "dry_run": dry_run,
            },
            ensure_ascii=False,
        )
    )
    return report


def main() -> int:
    structlog.configure(
        wrapper_class=structlog.make_filtering_bound_logger(logging.WARNING),
        logger_factory=structlog.PrintLoggerFactory(file=sys.stderr),
    )
    args = sys.argv[1:]
    dry_run = "--dry-run" in args
    args = [a for a in args if a != "--dry-run"]
    if len(args) != 3:
        print("Usage: docx_adeu_adapter.py <src.docx> <dst.docx> <revisions.json> [--dry-run]", file=sys.stderr)
        return 2
    raw = json.loads(Path(args[2]).read_text(encoding="utf-8"))
    items = [
        dtc.RevisionItem(
            old=e["old"],
            new=e.get("new"),
            comment=e["comment"],
            author=e.get("author") or dtc.DEFAULT_AUTHOR,
            para_hint=e.get("para_hint"),
            replace_all=bool(e.get("replace_all")),
        )
        for e in raw
    ]
    report = apply_track_changes_adeu(Path(args[0]), Path(args[1]), items, dry_run=dry_run)
    print(json.dumps(report, ensure_ascii=False, indent=2))
    return 0 if report["verification_ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
