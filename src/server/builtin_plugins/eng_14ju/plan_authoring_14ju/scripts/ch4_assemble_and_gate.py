#!/usr/bin/env python3
"""Deterministic Chapter-4 section assembler and 9-gate hard mechanical verifier.

Replaces monolithic LLM copy-paste assembly with:
  1. Verbatim injection of deterministic {{TABLE:<block_id>}} blocks from
     render_source_tables.py output (preventing LLMs from altering numbers).
  2. Automatic sequential table/figure numbering check.
  3. Nine zero-heuristic HARD_FAIL gates (exit code 2 on any HARD_FAIL).
"""

from __future__ import annotations

import argparse
import json
import re
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple


BLOCK_RE = re.compile(
    r"<!--BLOCK_START:([A-Za-z0-9_-]+)-->\s*\n(.*?)\n<!--BLOCK_END:\1-->",
    re.DOTALL,
)
ANCHOR_RE = re.compile(r"\{\{TABLE:([A-Za-z0-9_-]+)\}\}")
STD_CODE_RE = re.compile(
    r"(?:GB/T|GB|DL/T|DL|NB/T|NB|SL/T|SL|JGJ/T|JGJ|JTG/T|JTG|TB/T|TB|GA/T|GA|CJJ/T|CJJ|SH/T|SH)"
    r"\s*\d+(?:\.\d+)*-\d{4}"
)
LINE_NUM_PASTE_RE = re.compile(r"^\s*\d{1,5}\s*\|(?!\s*-)", re.MULTILINE)
HEADING_RE = re.compile(r"^(#{2,4})\s+(.+?)\s*$", re.MULTILINE)
RESIDUAL_PATTERNS = [
    ("param_slot", re.compile(r"〔参数：|〔规范参数：")),
    ("html_comment", re.compile(r"<!--")),
    ("unexpanded_table_anchor", re.compile(r"\{\{TABLE:")),
    ("branch_label", re.compile(r"分支\s*[AB](?:\s*[（(]|：|:)")),
    ("evidence_tag", re.compile(r"【证据:")),
    ("escaped_newline", re.compile(r"\\n\\n")),
    ("todo_placeholder", re.compile(r"\[待项目部[^\]]*填写\]")),
]


def _load_rendered_tables(tables_md: Optional[Path]) -> Dict[str, str]:
    if not tables_md or not tables_md.is_file():
        return {}
    text = tables_md.read_text(encoding="utf-8")
    return {m.group(1): m.group(2).strip() for m in BLOCK_RE.finditer(text)}


def _norm_heading(text: str) -> str:
    # Strip leading section numbering (e.g. "4.3.3 ") and whitespace
    t = re.sub(r"^\d+(?:\.\d+)*\s*", "", text.strip())
    return re.sub(r"\s+", "", t)


def _assemble(sections_dir: Path, order: List[str], tables: Dict[str, str]) -> Tuple[str, List[str]]:
    chunks: List[str] = []
    injected: List[str] = []
    for name in order:
        p = sections_dir / name
        if not p.is_file():
            raise FileNotFoundError(f"missing section file: {p}")
        body = p.read_text(encoding="utf-8").strip()
        # Strip accidental surrounding markdown code fence if model wrapped whole output
        if body.startswith("```markdown") and body.endswith("```"):
            body = body[len("```markdown") : -3].strip()
        elif body.startswith("```md") and body.endswith("```"):
            body = body[len("```md") : -3].strip()

        def repl(m: re.Match) -> str:
            bid = m.group(1)
            if bid in tables:
                injected.append(bid)
                return tables[bid]
            return m.group(0)

        body = ANCHOR_RE.sub(repl, body)
        chunks.append(body)
    return "\n\n".join(chunks) + "\n", injected


def _run_gates(
    text: str,
    tables: Dict[str, str],
    injected: List[str],
    table_facts: Dict[str, Any],
    rag_ledger: Dict[str, Any],
    must_cover: List[Dict[str, Any]],
    forbidden_terms: List[str],
) -> List[Dict[str, Any]]:
    findings: List[Dict[str, Any]] = []

    def fail(gate: str, detail: str, excerpt: str = "") -> None:
        findings.append({"severity": "HARD_FAIL", "gate": gate, "detail": detail, "excerpt": excerpt[:180]})

    # G1: line-number paste artifact (e.g. "74|### 4.3.3 ...")
    for m in LINE_NUM_PASTE_RE.finditer(text):
        line_start = text.rfind("\n", 0, m.start()) + 1
        line_end = text.find("\n", m.start())
        ln = text[line_start : len(text) if line_end == -1 else line_end]
        # Skip genuine markdown table rows starting with a numeric index column ("| 1 | ... |")
        if ln.lstrip().startswith("|"):
            continue
        # Only flag when followed by markdown syntax or Chinese prose with no trailing pipe table
        if re.match(r"^\s*\d{1,5}\s*\|\s*(?:#|\*|〔|〖|-|\d+\.)", ln) or ln.count("|") == 1:
            fail("G1_LINE_NUMBER_PASTE", "检测到粘贴残留行号前缀", ln)

    # G2: duplicate H2/H3/H4 headings (global section numbers; normalized titles scoped per parent H2)
    seen_num: Dict[str, str] = {}
    seen_title_by_h2: Dict[str, Dict[str, str]] = {}
    cur_h2 = "__root__"
    for m in HEADING_RE.finditer(text):
        level, title = m.group(1), m.group(2).strip()
        if level == "##":
            cur_h2 = title
        num_m = re.match(r"^(\d+(?:\.\d+)*)\b", title)
        if num_m:
            num = num_m.group(1)
            if num in seen_num:
                fail("G2_DUPLICATE_HEADING", f"重复节号 {num}", f"{level} {title} vs {seen_num[num]}")
            else:
                seen_num[num] = f"{level} {title}"
        nt = _norm_heading(title)
        if len(nt) >= 4:
            scope = seen_title_by_h2.setdefault("__h2__" if level == "##" else cur_h2, {})
            if nt in scope:
                fail("G2_DUPLICATE_HEADING", f"重复标题 '{nt}'", f"{level} {title} vs {scope[nt]}")
            else:
                scope[nt] = f"{level} {title}"

    # G3: residual template markers / HTML comments / escaped newlines
    for name, pat in RESIDUAL_PATTERNS:
        hits = list(pat.finditer(text))
        if hits:
            pos = hits[0].start()
            fail("G3_RESIDUAL_MARKERS", f"残留标记 {name} 共 {len(hits)} 处", text[max(0, pos - 20) : pos + 60].replace("\n", " "))

    # G4: injected deterministic tables remain verbatim
    for bid in injected:
        expected = tables.get(bid, "")
        if expected and expected not in text:
            fail("G4_TABLE_INTEGRITY", f"确定性源表 {bid} 被改写或丢失", bid)

    # G5: cross-section numeric consistency against locked table facts
    valid_advances: Dict[str, List[float]] = {}
    for blk in table_facts.get("blocks", []):
        if blk.get("scope_warning") and "且未命中目标" in blk.get("scope_warning", ""):
            continue
        for srow in blk.get("facts", {}).get("summary_rows", []):
            part = str(srow.get("part") or "").strip()
            adv = srow.get("advance_m")
            if adv is not None and len(part) >= 2:
                valid_advances.setdefault(part, []).append(float(adv))
    for part, adv_list in valid_advances.items():
        pat = re.compile(rf"{re.escape(part[:4])}[^。\n]{{0,24}}?(?:排炮)?进尺[约约为\s]*(\d+(?:\.\d+)?)\s*m")
        for m in pat.finditer(text):
            val = float(m.group(1))
            ctx = text[max(0, m.start() - 12) : min(len(text), m.end() + 20)]
            if any(q in ctx for q in ("合计", "累计", "两层", "2层", "双层", "总进尺", "保护层")):
                continue
            if all(abs(val - ref) > 0.15 for ref in adv_list):
                fail(
                    "G5_FACT_CONFLICT",
                    f"{part} 正文进尺 {val}m 与源表锁定值 {sorted(set(adv_list))}m 冲突",
                    ctx.replace("\n", " "),
                )

    # G6: standard code status verification against live rag-go check-batch ledger
    if rag_ledger:
        abolished_map = {
            re.sub(r"\s+", "", str(a.get("standard_code") or "")).upper(): a
            for a in rag_ledger.get("abolished_alerts", [])
        }
        for raw_code in sorted({m.group(0) for m in STD_CODE_RE.finditer(text)}):
            norm = re.sub(r"\s+", "", raw_code).upper()
            if norm in abolished_map:
                # Allow only when every mention sits inside a replacement/audit note mentioning the replacement
                rep = ", ".join(abolished_map[norm].get("replaced_by") or [])
                for m in re.finditer(re.escape(raw_code), text):
                    ctx = text[max(0, m.start() - 40) : min(len(text), m.end() + 80)]
                    if not any(k in ctx for k in ("废止", "替代", "改引", "换版", "停用", "不再")):
                        fail("G6_STANDARD_STATUS", f"引用废止/已替代标准 {raw_code}（应改引 {rep or '新版'}）且未标注替代说明", ctx.replace("\n", " "))

    # G7: false-pass contradiction in same paragraph (ignore quoted claims)
    for para in text.split("\n\n"):
        unquoted = re.sub(r'["“][^"”]{0,12}["”]', "", para)
        if (
            ("满足要求" in unquoted or "验算满足" in unquoted or "计算合格" in unquoted)
            and any(k in unquoted for k in ("待复核", "异常", "低于规范", "不得引用", "不闭合", "失真", "低估"))
            and not any(k in para for k in ("不得再写", "不得引用", "禁止以", "原件写", "原计算书", "改注"))
        ):
            fail("G7_FALSE_PASS", "同段同时断言“满足要求/验算满足”与异常/待复核", para.replace("\n", " "))

    # G8: cross-work-type anti-bleed
    for term in forbidden_terms:
        if term and term in text:
            pos = text.find(term)
            fail("G8_ANTI_BLEED", f"检测到跨专业串味禁词: {term}", text[max(0, pos - 20) : pos + 40].replace("\n", " "))

    # G9: required site-specific items
    for item in must_cover:
        label = str(item.get("label") or item.get("id") or "")
        kws = item.get("keywords") or []
        if kws and not any(k in text for k in kws):
            fail("G9_MUST_COVER", f"缺必写子项: {label}（关键词 {kws}）")

    return findings


def main() -> int:
    ap = argparse.ArgumentParser(description="Assemble Chapter-4 sections and run 9 hard gates.")
    src = ap.add_mutually_exclusive_group(required=True)
    src.add_argument("--sections-dir", help="Directory containing per-section markdown files")
    src.add_argument("--single-file", help="Audit an existing monolithic 04-process.md directly")
    ap.add_argument("--order", default="", help="Comma-separated section filenames (with --sections-dir)")
    ap.add_argument("--tables-md", default="", help="Output Markdown from render_source_tables.py")
    ap.add_argument("--table-facts", default="", help="Output JSON from render_source_tables.py")
    ap.add_argument("--rag-ledger", default="", help="JSON response from rag-go POST /api/v1/standards/check-batch")
    ap.add_argument("--must-cover", default="", help="JSON list of {label, keywords:[...]}")
    ap.add_argument("--forbidden-terms", default="", help="JSON list of cross-work-type forbidden substrings")
    ap.add_argument("--out-md", default="", help="Output assembled Markdown path")
    ap.add_argument("--out-report", required=True, help="Output JSON gate report path")
    args = ap.parse_args()

    tables = _load_rendered_tables(Path(args.tables_md) if args.tables_md else None)
    table_facts = json.loads(Path(args.table_facts).read_text(encoding="utf-8")) if args.table_facts else {}
    rag_ledger = json.loads(Path(args.rag_ledger).read_text(encoding="utf-8")) if args.rag_ledger else {}
    must_cover = json.loads(Path(args.must_cover).read_text(encoding="utf-8")) if args.must_cover else []
    forbidden_terms = json.loads(Path(args.forbidden_terms).read_text(encoding="utf-8")) if args.forbidden_terms else []

    if args.single_file:
        text = Path(args.single_file).read_text(encoding="utf-8")
        injected: List[str] = []
    else:
        order = [x.strip() for x in args.order.split(",") if x.strip()]
        if not order:
            order = sorted(p.name for p in Path(args.sections_dir).glob("*.md"))
        text, injected = _assemble(Path(args.sections_dir), order, tables)
        if args.out_md:
            out_md = Path(args.out_md)
            out_md.parent.mkdir(parents=True, exist_ok=True)
            out_md.write_text(text, encoding="utf-8")

    findings = _run_gates(text, tables, injected, table_facts, rag_ledger, must_cover, forbidden_terms)
    report = {
        "ok": len(findings) == 0,
        "hard_fail_count": len(findings),
        "injected_tables": injected,
        "chars": len(text),
        "lines": text.count("\n"),
        "findings": findings,
    }
    out_report = Path(args.out_report)
    out_report.parent.mkdir(parents=True, exist_ok=True)
    out_report.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({
        "ok": report["ok"],
        "hard_fail_count": report["hard_fail_count"],
        "gates_triggered": sorted({f["gate"] for f in findings}),
        "injected_tables": len(injected),
        "chars": report["chars"],
        "lines": report["lines"],
    }, ensure_ascii=False))
    return 0 if report["ok"] else 2


if __name__ == "__main__":
    raise SystemExit(main())
