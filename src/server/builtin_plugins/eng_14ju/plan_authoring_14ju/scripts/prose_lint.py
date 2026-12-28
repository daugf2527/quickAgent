#!/usr/bin/env python3
"""Deterministic G10 prose readability linter and numeric/code conservation checker.

Enforces GB/T 1.1 / ASD-STE100-inspired engineering clarity on clean formal prose:
  - Sentence length (mean <= 42 chars, flags individual sentences >= 75 chars)
  - Zero AI workflow jargon ("实时检索", "库目", "摘录中", etc.)
  - Zero inline hedging/audit brackets in clean formal view
  - Zero coordinate-pair spam paragraphs (>= 4 coordinate pairs in one paragraph)
  - Zero broken brackets or stacked tildes ("～...～")
  - Defensive negation density ("严禁/不得/禁止" per 10k chars)
  - Strict numeric & standard-code conservation for surgical sentence rewrites
"""

from __future__ import annotations

import argparse
import json
import re
from collections import Counter
from pathlib import Path
from typing import Any, Dict, List, Tuple

WORKFLOW_JARGON = (
    "实时检索",
    "库目标题",
    "未返回条文原文",
    "本次检索",
    "摘录中",
    "一手原件摘录",
    "硬清单",
    "源表核对回执",
    "未见原文",
    "文字识别结果",
    "识读内容存在截断",
)
INLINE_HEDGE_RE = re.compile(r"〔待核|〔待复核|〔待原图|〖批注")
PROHIB_RE = re.compile(r"严禁|不得|禁止")
COORD_PAIR_RE = re.compile(r"[（(]\s*(?:E/X=)?\d{5,7}(?:\.\d+)?m?\s*[，,]\s*(?:N/Y=)?\d{6,8}(?:\.\d+)?m?\s*[）)]")
BROKEN_BRACKET_RE = re.compile(r"〔\s*\n")
DOUBLE_TILDE_RE = re.compile(r"EL?\d+(?:\.\d+)?～EL?\d+(?:\.\d+)?～EL?\d+(?:\.\d+)?")
NUM_TOKEN_RE = re.compile(r"(?<![A-Za-z0-9])\d+(?:\.\d+)?")
STD_CODE_RE = re.compile(
    r"(?:GB/T|GB|DL/T|DL|NB/T|NB|SL/T|SL|JGJ/T|JGJ|JTG/T|JTG|TB/T|TB|GA/T|GA|CJJ/T|CJJ|SH/T|SH)"
    r"\s*\d+(?:\.\d+)*-\d{4}"
)


def _prose_lines(text: str) -> List[str]:
    out: List[str] = []
    in_code = False
    for raw in text.splitlines():
        s = raw.strip()
        if s.startswith("```"):
            in_code = not in_code
            continue
        if in_code or not s:
            continue
        if s.startswith(("|", "#", ">", "<!--")):
            continue
        if s.startswith("表") and len(s) < 40 and "-" in s:
            continue
        out.append(s)
    return out


def _split_sentences(lines: List[str]) -> List[str]:
    sents: List[str] = []
    for ln in lines:
        # Strip leading markdown bullets/numbering markers
        cleaned = re.sub(r"^(?:[-*•]\s+|\d+[.、)）]\s*|\*\*\s*[（(]?\d+[）)]?\s*)", "", ln)
        for seg in re.split(r"[。！？；]+", cleaned):
            s = seg.strip()
            if len(s) >= 8:
                sents.append(s)
    return sents


def _narrative_lines(lines: List[str]) -> List[str]:
    """Exclude numbered safety/procedure steps when measuring defensive negation density."""
    return [ln for ln in lines if not re.match(r"^(?:\d+[.、)）]|[-*•])\s*", ln)]


def lint_text(text: str, max_sentence_len: int = 75) -> Dict[str, Any]:
    lines = _prose_lines(text)
    narr_lines = _narrative_lines(lines)
    sents = _split_sentences(lines)
    lens = [len(s) for s in sents]
    avg_len = round(sum(lens) / len(lens), 1) if lens else 0.0
    long_sents = [s for s in sents if len(s) >= max_sentence_len]
    long_100 = [s for s in sents if len(s) >= 100]

    jargon_hits = [w for w in WORKFLOW_JARGON if w in text]
    hedge_count = len(INLINE_HEDGE_RE.findall(text))
    narr_text = "\n".join(narr_lines)
    prohib_count = len(PROHIB_RE.findall(narr_text))
    paren_count = text.count("（") + text.count("(")
    broken_brackets = len(BROKEN_BRACKET_RE.findall(text))
    double_tildes = DOUBLE_TILDE_RE.findall(text)
    coord_spam_paras = [
        ln[:80] for ln in lines if len(COORD_PAIR_RE.findall(ln)) >= 4
    ]

    denom = max(1, len(text))
    narr_denom = max(1, len(narr_text))
    prohib_per_10k = round(prohib_count * 10000 / narr_denom, 1) if narr_text else 0.0
    hedge_per_10k = round(hedge_count * 10000 / denom, 1)
    paren_per_10k = round(paren_count * 10000 / denom, 1)

    issues: List[Dict[str, Any]] = []
    if avg_len > 42.0:
        issues.append({"rule": "AVG_SENT_LEN", "value": avg_len, "limit": 42.0})
    if long_sents:
        issues.append({"rule": "LONG_SENTENCES", "count": len(long_sents), "limit_len": max_sentence_len})
    if jargon_hits:
        issues.append({"rule": "WORKFLOW_JARGON", "hits": jargon_hits})
    if hedge_count:
        issues.append({"rule": "INLINE_HEDGE_BRACKETS", "count": hedge_count})
    if broken_brackets:
        issues.append({"rule": "BROKEN_BRACKETS", "count": broken_brackets})
    if double_tildes:
        issues.append({"rule": "DOUBLE_TILDE", "hits": double_tildes[:5]})
    if coord_spam_paras:
        issues.append({"rule": "COORD_SPAM_PROSE", "count": len(coord_spam_paras)})
    if prohib_per_10k > 22.0:
        issues.append({"rule": "PROHIB_DENSITY", "value": prohib_per_10k, "limit": 22.0})

    return {
        "ok": len(issues) == 0,
        "chars": len(text),
        "sentences": len(sents),
        "avg_sentence_len": avg_len,
        "long_75_count": len(long_sents),
        "long_75_ratio_pct": round(len(long_sents) * 100 / max(1, len(sents)), 1),
        "long_100_count": len(long_100),
        "hedge_count": hedge_count,
        "hedge_per_10k": hedge_per_10k,
        "prohib_count": prohib_count,
        "prohib_per_10k": prohib_per_10k,
        "paren_per_10k": paren_per_10k,
        "jargon_hits": jargon_hits,
        "broken_brackets": broken_brackets,
        "double_tildes": double_tildes,
        "coord_spam_count": len(coord_spam_paras),
        "long_sentences_sample": long_sents[:20],
        "issues": issues,
    }


def _norm_tokens(text: str) -> Tuple[Counter, Counter]:
    codes = Counter(re.sub(r"\s+", "", m.group(0)).upper() for m in STD_CODE_RE.finditer(text))
    # Strip standard codes before counting bare numeric tokens to avoid double counting
    bare = STD_CODE_RE.sub(" ", text)
    nums = Counter(m.group(0) for m in NUM_TOKEN_RE.finditer(bare))
    return nums, codes


def check_numeric_conservation(before: str, after: str) -> Dict[str, Any]:
    """Ensure every number and standard code from `before` appears intact in `after`."""
    n_before, c_before = _norm_tokens(before)
    n_after, c_after = _norm_tokens(after)
    lost_nums = list((n_before - n_after).elements())
    added_nums = list((n_after - n_before).elements())
    lost_codes = list((c_before - c_after).elements())
    added_codes = list((c_after - c_before).elements())
    ok = not (lost_nums or added_nums or lost_codes or added_codes)
    return {
        "ok": ok,
        "lost_nums": lost_nums,
        "added_nums": added_nums,
        "lost_codes": lost_codes,
        "added_codes": added_codes,
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="Lint Markdown prose readability with G10 rules.")
    ap.add_argument("--input", required=True, help="Markdown file to lint")
    ap.add_argument("--max-len", type=int, default=75, help="Single sentence max length")
    ap.add_argument("--out", default="", help="Optional JSON report path")
    args = ap.parse_args()

    txt = Path(args.input).read_text(encoding="utf-8")
    rep = lint_text(txt, max_sentence_len=args.max_len)
    payload = json.dumps(rep, ensure_ascii=False, indent=2)
    if args.out:
        Path(args.out).write_text(payload, encoding="utf-8")
    print(payload)
    return 0 if rep["ok"] else 2


if __name__ == "__main__":
    raise SystemExit(main())
