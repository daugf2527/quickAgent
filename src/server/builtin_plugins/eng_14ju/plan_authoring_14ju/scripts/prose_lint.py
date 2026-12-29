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
# Engineering-register hollow clichés lacking owner, action, or quantitative criteria
EMPTY_ENG_CLICHES = (
    "确保万无一失",
    "切实做好",
    "严格把关",
    "全面落实",
    "形成闭环",
    "闭环管理",
    "有效保障",
    "持续推进",
    "高度重视",
    "扎实推进",
    "进一步加强",
    "大力推进",
    "充分认识",
    "赋能",
    "抓手",
)
NOMINAL_VERB_RE = re.compile(r"进行|开展|实施|予以")
DISCLAIMER_ANCHOR_RE = re.compile(r"以[^，。；\d]{2,12}为准")
# Non-formal / overly colloquial wording inappropriate for stamped engineering submissions
COLLOQUIAL_TERMS = (
    "各按各的",
    "本节管",
    "先这么",
    "搞定",
    "卡死",
    "看着办",
    "没啥",
    "别瞎",
    "踩坑",
)
# Hanging/truncated sentence endings often produced by forced short-sentence chopping
DANGLING_TAIL_RE = re.compile(r"(?:[：:][^。！？；]{2,40}后|(?:合格|完成|验收|就位|确认|结束|浇筑|安装)后)[。！]$")
INLINE_HEDGE_RE = re.compile(r"〔待核|〔待复核|〔待原图|〖批注")
PROHIB_RE = re.compile(r"严禁|不得|禁止")
COORD_PAIR_RE = re.compile(r"[（(]\s*(?:E/X=)?\d{5,7}(?:\.\d+)?m?\s*[，,]\s*(?:N/Y=)?\d{6,8}(?:\.\d+)?m?\s*[）)]")
BROKEN_BRACKET_RE = re.compile(r"〔\s*\n")
DOUBLE_TILDE_RE = re.compile(r"EL?\d+(?:\.\d+)?～EL?\d+(?:\.\d+)?～EL?\d+(?:\.\d+)?")
DOUBLE_PUNCT_RE = re.compile(r"。{2,}|，{2,}|；{2,}|，。|。，")
INTERNAL_FILE_ID_RE = re.compile(
    r"(?:(?:按|见|依据|参照|对照|以|据|核对|自)\s*|（|\()\s*(F\d{1,3})"
    r"(?=(?:[\s，,。；;：:）)]|平面|施工|设计|技术|水泵|模拟|报告|方案|说明|图|表|第|复核|执行|为准))"
)
NUM_TOKEN_RE = re.compile(r"(?<![A-Za-z0-9])\d+(?:\.\d+)?")
# Mirrors rag-go/internal/server/std_code_grammar.go `stdIndustryPrefixes` (multi-letter prefixes before shorter ones)
STD_INDUSTRY_PREFIXES = (
    r"GBZ|GB|DL|SLG|SL|NB|JGJ|JG|CJJ|CJ|JTG|JTS|JTJ|JT|TB|AQ|SYJ|SY|YS|SH|HG|YB|JC|HJ|DZ|MT|LYJ|LY|NY|"
    r"WS|YY|JB|QB|GA|XF|FZ|MH|HY|YD|SC|SN|QX|TD|TSG|TS|CY|CH|MZ|LS|QC|SJG|SJ|BB|CB|HB|EJ|JR|GY|LB|WJ|"
    r"WH|GH|TY|WB|GM|YJ|TQ|XB|RB|WM|SB|HS|JY|DA|QJ|YC|LD|CECS|SDJ"
)
STD_PREFIX_RE = re.compile(rf"\b(?:GB/Z|{STD_INDUSTRY_PREFIXES})(?:/T)?\s*\d")
STD_CODE_RE = re.compile(rf"(?:GB/Z|(?:{STD_INDUSTRY_PREFIXES})(?:/T)?)\s*\d+(?:\.\d+)*-\d{{4}}")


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

    # Engineering-register human-readability metrics (borrowed from humanize-zh without blog/slang bias)
    if lens and avg_len > 0:
        var = sum((x - avg_len) ** 2 for x in lens) / len(lens)
        sent_len_cv = round((var ** 0.5) / avg_len, 3)
    else:
        sent_len_cv = 0.0
    short_12_count = sum(1 for x in lens if x <= 12)
    mid_21_35_count = sum(1 for x in lens if 21 <= x <= 35)
    mid_21_35_ratio_pct = round(mid_21_35_count * 100 / max(1, len(lens)), 1)
    sent_len_buckets = {
        "le_12": short_12_count,
        "b_13_20": sum(1 for x in lens if 13 <= x <= 20),
        "b_21_35": mid_21_35_count,
        "b_36_50": sum(1 for x in lens if 36 <= x <= 50),
        "gt_50": sum(1 for x in lens if x > 50),
    }
    prose_joined = "\n".join(lines)
    empty_cliche_hits = {w: prose_joined.count(w) for w in EMPTY_ENG_CLICHES if prose_joined.count(w) > 0}
    empty_cliche_total = sum(empty_cliche_hits.values())
    nominal_verb_count = len(NOMINAL_VERB_RE.findall(prose_joined))
    nominal_per_1k = round(nominal_verb_count * 1000 / max(1, len(prose_joined)), 2)
    disclaimer_hits = Counter(DISCLAIMER_ANCHOR_RE.findall(prose_joined))
    disclaimer_total = sum(disclaimer_hits.values())
    colloquial_hits = {w: prose_joined.count(w) for w in COLLOQUIAL_TERMS if prose_joined.count(w) > 0}
    colloquial_total = sum(colloquial_hits.values())
    dangling_fragments: List[str] = []
    adj_dup_count = 0
    for ln in lines:
        raw_ss = [x.strip() for x in re.split(r"(?<=[。！])", ln) if x.strip()]
        for s_item in raw_ss:
            if DANGLING_TAIL_RE.search(s_item) and ("：" in s_item or ":" in s_item or len(s_item) <= 18):
                dangling_fragments.append(s_item[:60])
        for k in range(len(raw_ss) - 1):
            a = re.sub(r"[\s，；、：:]+", "", raw_ss[k])
            b = re.sub(r"[\s，；、：:]+", "", raw_ss[k + 1])
            if len(a) >= 6 and len(b) >= 6 and a[:5] == b[:5]:
                adj_dup_count += 1
    # GB/T 1.1-2020 Annex C modal-verb discipline: track requirement ("应/不应"), recommendation ("宜/不宜"), vs mandatory ("严禁/不得/禁止/必须")
    narr_text = "\n".join(narr_lines)
    modal_req = len(re.findall(r"不应|应(?![用急该当对])", narr_text))
    modal_rec = len(re.findall(r"不宜|宜(?![人])", narr_text))
    modal_perm = len(re.findall(r"可(?![能靠用燃行见])", narr_text))
    modal_force = len(re.findall(r"严禁|不得|禁止|必须", narr_text))
    force_per_10k = round(modal_force * 10000 / max(1, len(narr_text)), 1) if narr_text else 0.0

    # 100-point formal engineering register score (GB/T 1.1-2020 + ASD-STE100; does NOT reward choppy slogans)
    style_score = 100
    style_score -= min(25, empty_cliche_total * 5)
    style_score -= min(20, colloquial_total * 5)
    style_score -= min(15, len(dangling_fragments) * 5)
    style_score -= min(10, adj_dup_count * 3)
    if len(lens) >= 20 and mid_21_35_ratio_pct > 55.0:
        style_score -= min(10, int(round((mid_21_35_ratio_pct - 55.0) * 0.5)))
    if nominal_per_1k > 4.0:
        style_score -= min(15, int(round((nominal_per_1k - 4.0) * 2.5)))
    if disclaimer_total > 2:
        style_score -= min(20, (disclaimer_total - 2) * 2)
    if force_per_10k > 28.0:
        style_score -= min(15, int(round((force_per_10k - 28.0) * 0.4)))
    if avg_len > 42.0:
        style_score -= min(10, int(round(avg_len - 42.0)))
    style_score = max(0, style_score)

    jargon_hits = [w for w in WORKFLOW_JARGON if w in text]
    hedge_count = len(INLINE_HEDGE_RE.findall(text))
    narr_text = "\n".join(narr_lines)
    prohib_count = len(PROHIB_RE.findall(narr_text))
    paren_count = text.count("（") + text.count("(")
    broken_brackets = len(BROKEN_BRACKET_RE.findall(text))
    double_tildes = DOUBLE_TILDE_RE.findall(text)
    double_punct_count = len(DOUBLE_PUNCT_RE.findall(text))
    internal_file_ids = sorted(set(INTERNAL_FILE_ID_RE.findall(text)))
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
    if double_punct_count:
        issues.append({"rule": "DOUBLE_PUNCT", "count": double_punct_count})
    if internal_file_ids:
        issues.append({"rule": "INTERNAL_FILE_ID", "hits": internal_file_ids})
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
        "internal_file_ids": internal_file_ids,
        "double_punct_count": double_punct_count,
        "broken_brackets": broken_brackets,
        "double_tildes": double_tildes,
        "coord_spam_count": len(coord_spam_paras),
        "eng_style_score": style_score,
        "sent_len_cv": sent_len_cv,
        "sent_len_buckets": sent_len_buckets,
        "short_12_count": short_12_count,
        "mid_21_35_ratio_pct": mid_21_35_ratio_pct,
        "empty_cliche_hits": empty_cliche_hits,
        "empty_cliche_total": empty_cliche_total,
        "nominal_verb_count": nominal_verb_count,
        "nominal_per_1k": nominal_per_1k,
        "disclaimer_anchor_total": disclaimer_total,
        "disclaimer_anchor_top": disclaimer_hits.most_common(3),
        "colloquial_hits": colloquial_hits,
        "colloquial_total": colloquial_total,
        "dangling_fragments": dangling_fragments[:10],
        "dangling_count": len(dangling_fragments),
        "adj_dup_count": adj_dup_count,
        "modal_verb_stats": {"应/不应": modal_req, "宜/不宜": modal_rec, "可": modal_perm, "强制(严禁/不得/禁止/必须)": modal_force, "force_per_10k": force_per_10k},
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
    ap = argparse.ArgumentParser(description="Lint Markdown prose readability with G10 + engineering style rules.")
    ap.add_argument("--input", default="", help="Markdown file to lint")
    ap.add_argument("--diff", nargs=2, metavar=("BEFORE_MD", "AFTER_MD"), help="Compare two Markdown files before/after")
    ap.add_argument("--max-len", type=int, default=75, help="Single sentence max length")
    ap.add_argument("--out", default="", help="Optional JSON report path")
    args = ap.parse_args()

    if args.diff:
        rep_b = lint_text(Path(args.diff[0]).read_text(encoding="utf-8"), max_sentence_len=args.max_len)
        rep_a = lint_text(Path(args.diff[1]).read_text(encoding="utf-8"), max_sentence_len=args.max_len)
        payload = json.dumps(
            {
                "before": {k: rep_b[k] for k in ("chars", "sentences", "avg_sentence_len", "eng_style_score", "colloquial_total", "dangling_count", "adj_dup_count", "empty_cliche_total", "nominal_per_1k", "disclaimer_anchor_total", "long_75_count", "modal_verb_stats")},
                "after": {k: rep_a[k] for k in ("chars", "sentences", "avg_sentence_len", "eng_style_score", "colloquial_total", "dangling_count", "adj_dup_count", "empty_cliche_total", "nominal_per_1k", "disclaimer_anchor_total", "long_75_count", "modal_verb_stats")},
                "delta": {
                    "eng_style_score": rep_a["eng_style_score"] - rep_b["eng_style_score"],
                    "colloquial_total": rep_a["colloquial_total"] - rep_b["colloquial_total"],
                    "dangling_count": rep_a["dangling_count"] - rep_b["dangling_count"],
                    "adj_dup_count": rep_a["adj_dup_count"] - rep_b["adj_dup_count"],
                    "empty_cliche_total": rep_a["empty_cliche_total"] - rep_b["empty_cliche_total"],
                    "disclaimer_anchor_total": rep_a["disclaimer_anchor_total"] - rep_b["disclaimer_anchor_total"],
                    "force_per_10k": round(rep_a["modal_verb_stats"]["force_per_10k"] - rep_b["modal_verb_stats"]["force_per_10k"], 1),
                },
            },
            ensure_ascii=False,
            indent=2,
        )
        if args.out:
            Path(args.out).write_text(payload, encoding="utf-8")
        print(payload)
        return 0
    if not args.input:
        ap.error("either --input or --diff is required")

    txt = Path(args.input).read_text(encoding="utf-8")
    rep = lint_text(txt, max_sentence_len=args.max_len)
    payload = json.dumps(rep, ensure_ascii=False, indent=2)
    if args.out:
        Path(args.out).write_text(payload, encoding="utf-8")
    print(payload)
    return 0 if rep["ok"] else 2


if __name__ == "__main__":
    raise SystemExit(main())
