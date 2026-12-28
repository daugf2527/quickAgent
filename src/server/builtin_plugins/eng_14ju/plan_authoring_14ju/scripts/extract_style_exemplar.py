#!/usr/bin/env python3
"""Extract compact, de-identified real human style exemplars from a non-target .docx.

Reads only original document text (<w:t> + <w:delText>, skipping reviewer <w:ins>),
drops duplicate flow-diagram node spam and TOC lines, applies caller-provided
scrubbing pairs (project_name=[参考项目]), and writes lean Markdown exemplars
(typically 1.5-4 KB each) for few-shot engineering tone & granularity guidance.
"""

from __future__ import annotations

import argparse
import re
import zipfile
import xml.etree.ElementTree as ET
from pathlib import Path
from typing import Dict, List, Tuple

W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"


def _collect_original_text(node: ET.Element, parts: List[str], in_ins: bool = False) -> None:
    if node.tag == W + "ins":
        in_ins = True
    if node.tag in (W + "t", W + "delText") and not in_ins:
        parts.append(node.text or "")
    for ch in node:
        _collect_original_text(ch, parts, in_ins)


def extract_original_paragraphs(docx_path: Path) -> List[str]:
    with zipfile.ZipFile(docx_path) as z:
        root = ET.fromstring(z.read("word/document.xml"))
    out: List[str] = []
    for p in root.iter(W + "p"):
        parts: List[str] = []
        _collect_original_text(p, parts)
        s = re.sub(r"\s+", " ", "".join(parts)).strip()
        if s:
            out.append(s)
    return out


def dedupe_adjacent_short(lines: List[str]) -> List[str]:
    """Drop repeated short flow-diagram node labels (common in DrawingML text)."""
    cleaned: List[str] = []
    for ln in lines:
        if len(ln) <= 22 and cleaned and ln in cleaned[-6:]:
            continue
        # Skip massive concatenated flow-chart single-line repetitions
        if len(ln) > 120 and ln[:20] in ln[20:]:
            continue
        cleaned.append(ln)
    return cleaned


def apply_scrub(text: str, scrub_pairs: List[Tuple[str, str]]) -> str:
    for old, new in scrub_pairs:
        if old:
            text = text.replace(old, new)
    return text


def slice_section(
    paras: List[str], start_prefix: str, stop_prefixes: List[str], max_chars: int
) -> List[str]:
    # Pick the LAST match that isn't a TOC entry (no trailing page digits)
    starts = [
        i
        for i, t in enumerate(paras)
        if t.startswith(start_prefix) and not re.search(r"\d+$", t) and len(t) < 60
    ]
    if not starts:
        return []
    i0 = starts[-1]
    buf: List[str] = []
    total = 0
    for i in range(i0, len(paras)):
        t = paras[i]
        if i > i0 and any(t.startswith(sp) for sp in stop_prefixes) and not re.search(r"\d+$", t):
            break
        buf.append(t)
        total += len(t)
        if total >= max_chars:
            break
    return dedupe_adjacent_short(buf)


def main() -> int:
    ap = argparse.ArgumentParser(description="Extract de-identified human style exemplars from .docx.")
    ap.add_argument("--docx", required=True, help="Reference human-written .docx (MUST be non-target project)")
    ap.add_argument("--out-dir", required=True, help="Output directory for exemplar .md files")
    ap.add_argument("--spec", action="append", required=True, help="name|start_prefix|stop1,stop2|max_chars")
    ap.add_argument("--scrub", action="append", default=[], help="old=new replacement (repeatable)")
    ap.add_argument("--source-label", required=True, help="Human-readable non-target label")
    args = ap.parse_args()

    scrub_pairs: List[Tuple[str, str]] = []
    for item in args.scrub:
        if "=" in item:
            k, v = item.split("=", 1)
            scrub_pairs.append((k, v))

    paras = extract_original_paragraphs(Path(args.docx))
    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    summary: Dict[str, int] = {}
    for spec in args.spec:
        name, start_prefix, stops_raw, max_chars_raw = spec.split("|", 3)
        stops = [s for s in stops_raw.split(",") if s]
        max_chars = int(max_chars_raw)
        lines = slice_section(paras, start_prefix, stops, max_chars)
        body = apply_scrub("\n\n".join(lines), scrub_pairs)
        header = (
            f"# 人工风格标杆（{args.source_label} · {start_prefix.strip()}）\n\n"
            "> 仅供学习**结构颗粒度、因果顺序、表列设计与工程行文语气**；"
            "严禁抄入任何示例数字、桩号、地名或未经 `rag-go` 核验的规范条号。\n\n"
        )
        out_path = out_dir / f"{name}.md"
        out_path.write_text(header + body + "\n", encoding="utf-8")
        summary[name] = len(body)

    print(f"Extracted {len(summary)} exemplars: {summary}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
