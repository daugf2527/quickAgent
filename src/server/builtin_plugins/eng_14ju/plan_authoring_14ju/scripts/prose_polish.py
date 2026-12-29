#!/usr/bin/env python3
"""Deterministic post-generation polish, boilerplate suppression, and arithmetic reconciliation.

Grounded in:
- SHAD (`arXiv:2510.22679`): statistical suppression of zero-information repeating boilerplate clauses
- TabFaith (`ACL SURGeLLM 2026`): deterministic arithmetic backfill (dates, LEC) instead of LLM mental math
- Deep-Reporter (`arXiv:2604.10741`): single-host duplicate bibliography detection

Zero project names, zero hardcoded disclaimer strings, zero hardcoded standard numbers. Python 3.7+ compatible.
"""

import datetime
import re
from collections import Counter
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

from prose_lint import STD_PREFIX_RE

COMMENT_BUBBLE_RE = re.compile(r"〖批注[｜|][^〗]*〗")
ISO_DATE_RE = re.compile(r"(20\d{2})[-./年](\d{1,2})[-./月](\d{1,2})日?")

# Dependent/coordinating openings that indicate a chopped sentence fragment lacking a subject
FRAGMENT_START_RE = re.compile(
    r"^(?:成套|配套|以及|并且|并(?:应|须|需|在|按|于|与|同步|将|由|对|经|向)?|且|或|或者|其中|同时|而|但|但是|均|亦|也|及其|和|及|与|具体|上述|其余)"
)

# Phrases marking an explicit historical/transition mention where old standard codes must NOT be rewritten
TRANSITION_CTX_RE = re.compile(r"(?:废止|替代|旧版|原标准|已被|换版|由.{0,12}代替)")


def clean_punctuation_artifacts(md: str) -> str:
    """Fix punctuation glitches introduced by LLM editing or sentence splitting without touching numbers."""
    out = re.sub(r"[；;]\s*(和|及|与)(?=[《\u4e00-\u9fa5A-Za-z0-9])", r"\1", md)
    out = re.sub(r"。{2,}", "。", out)
    out = re.sub(r"，{2,}", "，", out)
    out = re.sub(r"；{2,}", "；", out)
    out = re.sub(r"、{2,}", "、", out)
    out = re.sub(r"[，；、]+。", "。", out)
    out = re.sub(r"。[，；、]+", "。", out)
    return out


def is_safe_sentence_split(original: str, shortened: str, min_fragment_len: int = 12) -> bool:
    """Reject surgical sentence splits that create stubby or subjectless coordinating fragments."""
    orig_parts = [p.strip() for p in original.split("。") if p.strip()]
    new_parts = [p.strip() for p in shortened.split("。") if p.strip()]
    if len(new_parts) <= len(orig_parts):
        return True
    orig_starts = {p[:4] for p in orig_parts}
    for idx, part in enumerate(new_parts):
        if len(part) < min_fragment_len:
            return False
        # Newly created split sentence (not present as an original sentence start)
        if idx > 0 and part[:4] not in orig_starts and FRAGMENT_START_RE.match(part):
            return False
    return True


def _is_boilerplate_eligible(seg: str) -> bool:
    """Only zero-digit, zero-standard-code plain Chinese clauses >= 6 chars may ever be deduplicated."""
    s = seg.strip()
    if len(s) < 6 or len(s) > 48:
        return False
    if re.search(r"\d", s):
        return False
    if STD_PREFIX_RE.search(s):
        return False
    return not ("〖" in s or "〗" in s or "**" in s or "|" in s)


def _norm_key(seg: str) -> str:
    return re.sub(r"[\s，。；：、（）()\"'“”‘’]+", "", seg)


def dedup_boilerplate_sentences(
    md_text: str, min_repeats: int = 3, max_keep: int = 2
) -> Tuple[str, Dict[str, Any]]:
    """Statistically suppress repeating zero-digit boilerplate sentences & trailing clauses across a document.

    Preserves headings, tables, code blocks, comment bubbles, and EVERY sentence containing numbers or standards.
    """
    # Temporarily mask comment bubbles so counting/stripping never alters citations
    bubbles: List[str] = []

    def _mask(m: Any) -> str:
        idx = len(bubbles)
        bubbles.append(m.group(0))
        return f"__BUB{idx}__"

    masked = COMMENT_BUBBLE_RE.sub(_mask, md_text)
    lines = masked.splitlines()

    # Pass 1: count candidate standalone sentences and trailing comma/semicolon clauses (prose lines only)
    sent_counter: Counter = Counter()
    trail_counter: Counter = Counter()
    in_code = False
    for ln in lines:
        st = ln.strip()
        if st.startswith("```"):
            in_code = not in_code
            continue
        if in_code or not st or st.startswith(("#", "|", "![", "注：", "注:")):
            continue
        for raw_s in st.split("。"):
            s = raw_s.strip()
            if not s or "__BUB" in s:
                continue
            if _is_boilerplate_eligible(s):
                sent_counter[_norm_key(s)] += 1
            # Trailing clause after last comma/semicolon
            parts = re.split(r"[，；]", s)
            if len(parts) >= 2:
                tail = parts[-1].strip()
                if _is_boilerplate_eligible(tail):
                    trail_counter[_norm_key(tail)] += 1

    # Also catch very frequent generic disclaimer templates by suffix pattern ONLY when frequency >= min_repeats
    # (purely statistical: key must appear >= min_repeats times verbatim with zero digits!)
    hot_sents = {k for k, cnt in sent_counter.items() if cnt >= min_repeats}
    hot_trails = {k for k, cnt in trail_counter.items() if cnt >= min_repeats}

    # Note: distinguish `具体参数以X为准` vs `具体以X为准` automatically via shared `以.*?为准` zero-digit skeleton count
    anchor_counter: Counter = Counter()
    anchor_re = re.compile(r"(?:具体|其他|相关|上述|各|本|其)?[^，。；\d]{0,6}(以[^，。；\d]{2,12}为准)$")
    for ln in lines:
        st = ln.strip()
        if not st or st.startswith(("#", "|", "![", "```")):
            continue
        for raw_s in st.split("。"):
            s = raw_s.strip()
            if not s or "__BUB" in s:
                continue
            m = anchor_re.search(s)
            if m:
                anchor_counter[m.group(1)] += 1
    hot_anchors = {k for k, cnt in anchor_counter.items() if cnt >= min_repeats}

    # Pass 2: strip repeats beyond `max_keep`
    seen_sent: Counter = Counter()
    seen_trail: Counter = Counter()
    seen_anchor: Counter = Counter()
    removed_sents = 0
    removed_trails = 0
    out_lines: List[str] = []
    in_code = False

    for ln in lines:
        st = ln.strip()
        if st.startswith("```"):
            in_code = not in_code
            out_lines.append(ln)
            continue
        if in_code or not st or st.startswith(("#", "|", "![", "注：", "注:")):
            out_lines.append(ln)
            continue

        new_sents: List[str] = []
        raw_parts = ln.split("。")
        for idx, raw_s in enumerate(raw_parts):
            is_last = idx == len(raw_parts) - 1
            s = raw_s.strip()
            if not s:
                continue
            if "__BUB" in s:
                new_sents.append(raw_s if not is_last else raw_s)
                continue

            sk = _norm_key(s)
            ma = anchor_re.search(s)
            # Standalone boilerplate sentence (either exact repeat OR matches hot zero-digit anchor skeleton & short)
            if sk in hot_sents:
                seen_sent[sk] += 1
                if seen_sent[sk] > max_keep:
                    removed_sents += 1
                    continue
            elif ma and ma.group(1) in hot_anchors and len(s) <= 22 and _is_boilerplate_eligible(s):
                ak = ma.group(1)
                seen_anchor[ak] += 1
                if seen_anchor[ak] > max_keep:
                    removed_sents += 1
                    continue
            else:
                # Check trailing clause after comma/semicolon
                segs = re.split(r"([，；])", s)
                if len(segs) >= 3:
                    tail = segs[-1].strip()
                    tk = _norm_key(tail)
                    m_ta = anchor_re.search(tail)
                    drop_tail = False
                    if m_ta and m_ta.group(1) in hot_anchors and len(tail) <= 20 and _is_boilerplate_eligible(tail):
                        ak = m_ta.group(1)
                        seen_anchor[ak] += 1
                        drop_tail = seen_anchor[ak] > max_keep
                    elif tk in hot_trails:
                        seen_trail[tk] += 1
                        drop_tail = seen_trail[tk] > max_keep
                    if drop_tail:
                        removed_trails += 1
                        s = "".join(segs[:-2]).strip()
            if s:
                new_sents.append(s)

        if not new_sents:
            continue
        ends_with_period = ln.rstrip().endswith("。")
        rebuilt = "。".join(x.strip("。") for x in new_sents if x.strip("。"))
        if ends_with_period and not rebuilt.endswith(("。", "：", ":", "！", "？")):
            rebuilt += "。"
        out_lines.append(rebuilt)

    restored = "\n".join(out_lines)
    for idx, bub in enumerate(bubbles):
        restored = restored.replace(f"__BUB{idx}__", bub)
    restored = clean_punctuation_artifacts(restored)
    if md_text.endswith("\n") and not restored.endswith("\n"):
        restored += "\n"
    stats = {
        "removed_sentences": removed_sents,
        "removed_trailing_clauses": removed_trails,
        "hot_anchors": sorted(hot_anchors),
        "hot_sentences_count": len(hot_sents),
    }
    return restored, stats


def _parse_iso_date(raw: str) -> Optional[datetime.date]:
    m = ISO_DATE_RE.search(raw or "")
    if not m:
        return None
    try:
        return datetime.date(int(m.group(1)), int(m.group(2)), int(m.group(3)))
    except ValueError:
        return None


def extract_schedule_span(md_text: str) -> Optional[Tuple[datetime.date, datetime.date]]:
    """Return `(min_start, max_end)` from a schedule table containing start/end/duration columns."""
    in_sched = False
    idx_s = idx_e = -1
    min_start: Optional[datetime.date] = None
    max_end: Optional[datetime.date] = None
    for ln in md_text.splitlines():
        st = ln.strip()
        if not st.startswith("|"):
            in_sched = False
            continue
        cells = [c.strip() for c in st.strip("|").split("|")]
        norm = [re.sub(r"\s+", "", c) for c in cells]
        if any("开始" in c for c in norm) and any(("完成" in c or "结束" in c) for c in norm) and any("工期" in c for c in norm):
            in_sched = True
            idx_s = next(i for i, c in enumerate(norm) if "开始" in c)
            idx_e = next(i for i, c in enumerate(norm) if "完成" in c or "结束" in c)
            continue
        if in_sched and set("".join(cells)) <= set("-: "):
            continue
        if in_sched and max(idx_s, idx_e) < len(cells):
            ds = _parse_iso_date(cells[idx_s])
            de = _parse_iso_date(cells[idx_e])
            if ds and de and de >= ds:
                if min_start is None or ds < min_start:
                    min_start = ds
                if max_end is None or de > max_end:
                    max_end = de
    if min_start and max_end:
        return (min_start, max_end)
    return None


def reconcile_total_days_text(
    md_text: str,
    min_start: datetime.date,
    max_end: datetime.date,
    inclusive: bool = True,
) -> Tuple[str, List[Dict[str, Any]]]:
    """Update `总日历天数N天` safely: use a line's own date pair if present, never clobber single-row sub-spans."""
    edits: List[Dict[str, Any]] = []
    span_expected = (max_end - min_start).days + (1 if inclusive else 0)
    out_lines: List[str] = []

    for ln in md_text.splitlines():
        if "总日历天数" in ln:
            dates_on_line = [
                _parse_iso_date(m.group(0))
                for m in ISO_DATE_RE.finditer(ln)
            ]
            dates_on_line = [d for d in dates_on_line if d is not None]
            if len(dates_on_line) >= 2 and dates_on_line[1] >= dates_on_line[0]:
                line_expected = (dates_on_line[1] - dates_on_line[0]).days + (1 if inclusive else 0)
            elif re.search(r"表\s*\d+(?:\.\d+)*-\d+\s*第\s*\d+\s*项", ln):
                # Line refers to one specific sub-row without repeating its dates — leave untouched!
                out_lines.append(ln)
                continue
            else:
                line_expected = span_expected

            def _fix_total(m: Any, exp: int = line_expected) -> str:
                old_t = m.group(2)
                if int(old_t) != exp:
                    edits.append({"field": "total_days", "old": old_t, "new": str(exp)})
                return f"{m.group(1)}{exp}{m.group(3)}"

            ln = re.sub(r"(总日历天数\s*)(\d+)(\s*天)", _fix_total, ln)
        out_lines.append(ln)

    res = "\n".join(out_lines)
    if md_text.endswith("\n") and not res.endswith("\n"):
        res += "\n"
    if inclusive:
        for old_phrase, new_phrase in (
            ("按起止日期之差计", "按起止日期含首尾日历天计"),
            ("按日历天差计", "按含首尾日历天计"),
        ):
            if old_phrase in res:
                res = res.replace(old_phrase, new_phrase)
                edits.append({"field": "duration_wording", "old": old_phrase, "new": new_phrase})
    return res, edits


def reconcile_schedule_durations(
    md_text: str, inclusive: bool = True
) -> Tuple[str, List[Dict[str, Any]]]:
    """Deterministically compute schedule table durations (`(end-start).days + 1` when inclusive)."""
    lines = md_text.splitlines()
    out: List[str] = []
    edits: List[Dict[str, Any]] = []
    in_sched = False
    idx_s = idx_e = idx_d = -1
    min_start: Optional[datetime.date] = None
    max_end: Optional[datetime.date] = None

    for ln in lines:
        st = ln.strip()
        if not st.startswith("|"):
            in_sched = False
            out.append(ln)
            continue
        cells = [c.strip() for c in st.strip("|").split("|")]
        norm = [re.sub(r"\s+", "", c) for c in cells]
        has_s = any("开始" in c for c in norm)
        has_e = any(("完成" in c or "结束" in c) for c in norm)
        has_d = any("工期" in c for c in norm)
        if has_s and has_e and has_d:
            in_sched = True
            idx_s = next(i for i, c in enumerate(norm) if "开始" in c)
            idx_e = next(i for i, c in enumerate(norm) if "完成" in c or "结束" in c)
            idx_d = next(i for i, c in enumerate(norm) if "工期" in c)
            out.append(ln)
            continue
        if in_sched and set("".join(cells)) <= set("-: "):
            out.append(ln)
            continue
        if in_sched and max(idx_s, idx_e, idx_d) < len(cells):
            ds = _parse_iso_date(cells[idx_s])
            de = _parse_iso_date(cells[idx_e])
            if ds and de and de >= ds:
                if min_start is None or ds < min_start:
                    min_start = ds
                if max_end is None or de > max_end:
                    max_end = de
                expected = (de - ds).days + (1 if inclusive else 0)
                old_raw = cells[idx_d]
                m_old = re.search(r"\d+", old_raw)
                if m_old and int(m_old.group(0)) != expected:
                    edits.append(
                        {"row": cells[0][:16], "start": str(ds), "end": str(de), "old": m_old.group(0), "new": str(expected)}
                    )
                    cells[idx_d] = re.sub(r"\d+", str(expected), old_raw, count=1)
                    out.append("| " + " | ".join(cells) + " |")
                    continue
        out.append(ln)

    res = "\n".join(out)
    if md_text.endswith("\n") and not res.endswith("\n"):
        res += "\n"
    if min_start and max_end:
        res, total_edits = reconcile_total_days_text(res, min_start, max_end, inclusive=inclusive)
        edits.extend(total_edits)
    return res, edits


def _norm_std_key(code: str) -> str:
    return re.sub(r"\s+", "", code or "").upper()


def replace_superseded_standards(
    md_text: str, ledger: Dict[str, Any]
) -> Tuple[str, List[Dict[str, str]]]:
    """Upgrade superseded standard codes (and paired titles) using rag-go's structured check-batch output.

    Supports both rag-go's native schema (`abolished_alerts` + `lifecycle_records`) and legacy `items`/`results`.
    Only applies unambiguous single-successor exact-version replacements outside transition context.
    """
    superseded_statuses = ("superseded", "abolished", "deprecated", "replaced", "obsolete", "废止", "已替代")
    upgrades_map: Dict[str, Tuple[str, str]] = {}
    exact_names: Dict[str, str] = {}

    # 1. Exact names from rag-go `lifecycle_records` (for upgrading paired《旧标准名》→《新标准名》)
    for rec in ledger.get("lifecycle_records") or []:
        if not isinstance(rec, dict) or rec.get("match_kind") != "exact":
            continue
        code = str(rec.get("standard_code") or "").strip()
        name = str(rec.get("standard_name") or "").strip()
        if code and name:
            exact_names[_norm_std_key(code)] = name
        new_c = str(rec.get("superseded_by") or "").strip()
        st = str(rec.get("norm_status") or "").lower()
        if (
            code
            and new_c
            and code != new_c
            and st in superseded_statuses
            and not re.search(r"[,;/、]", new_c)
            and re.search(r"\d{4}$", code)
            and re.search(r"\d{4}$", new_c)
        ):
            upgrades_map[_norm_std_key(code)] = (code, new_c)

    # 2. Explicit red-card alerts from rag-go `abolished_alerts` (single unambiguous `replaced_by` only)
    for al in ledger.get("abolished_alerts") or []:
        if not isinstance(al, dict):
            continue
        old_c = str(al.get("standard_code") or "").strip()
        rep = al.get("replaced_by") or []
        if isinstance(rep, str):
            rep = [rep]
        rep = [str(x).strip() for x in rep if str(x).strip()]
        st = str(al.get("status") or "").lower()
        if (
            old_c
            and len(rep) == 1
            and rep[0] != old_c
            and st in superseded_statuses
            and re.search(r"\d{4}$", old_c)
            and re.search(r"\d{4}$", rep[0])
        ):
            upgrades_map[_norm_std_key(old_c)] = (old_c, rep[0])

    # 3. Fallback for legacy `items` / `results` schema if ever passed in unit tests
    for it in ledger.get("items") or ledger.get("results") or []:
        if not isinstance(it, dict):
            continue
        old_c = str(it.get("input") or it.get("code") or it.get("standard_code") or "").strip()
        new_c = str(it.get("superseded_by") or it.get("new_code") or "").strip()
        st = str(it.get("status") or it.get("norm_status") or "").lower()
        if (
            old_c
            and new_c
            and old_c != new_c
            and st in superseded_statuses
            and re.search(r"\d{4}$", old_c)
            and re.search(r"\d{4}$", new_c)
        ):
            upgrades_map[_norm_std_key(old_c)] = (old_c, new_c)

    if not upgrades_map:
        return md_text, []

    upgrades = list(upgrades_map.values())
    applied: List[Dict[str, str]] = []
    out_lines: List[str] = []
    for ln in md_text.splitlines():
        cur = ln
        if not TRANSITION_CTX_RE.search(cur):
            for old_c, new_c in upgrades:
                pat = re.escape(old_c).replace(r"\ ", r"\s*")
                old_name = exact_names.get(_norm_std_key(old_c), "")
                new_name = exact_names.get(_norm_std_key(new_c), "")
                n_total = 0
                if old_name and new_name and old_name != new_name:
                    cur, n1 = re.subn(pat + r"(《)" + re.escape(old_name) + r"(》)", rf"{new_c}\1{new_name}\2", cur)
                    cur, n2 = re.subn(r"(《)" + re.escape(old_name) + r"(》\s*)" + pat, rf"\1{new_name}\2{new_c}", cur)
                    n_total += n1 + n2
                cur, n3 = re.subn(pat, new_c, cur)
                n_total += n3
                if n_total > 0:
                    applied.append({"old": old_c, "new": new_c, "count": str(n_total)})
        out_lines.append(cur)
    res = "\n".join(out_lines)
    if md_text.endswith("\n") and not res.endswith("\n"):
        res += "\n"
    return res, applied


def audit_lec_table(md_text: str) -> Dict[str, Any]:
    """Deterministically verify D = L * E * C, D < 160, and risk-grade bands (handles `0.5×6×15=45`)."""
    errors: List[Dict[str, Any]] = []
    checked = 0
    in_lec = False
    idx_l = idx_e = idx_c = idx_d = idx_lvl = -1

    def _num(raw: str, take_rhs: bool = False) -> Optional[float]:
        target = raw
        if take_rhs and "=" in raw:
            # Handle both `0.5×6×15=45` and `90=1×6×15` by picking the single-value side (no multiplication sign)
            sides = [s.strip() for s in raw.split("=") if s.strip()]
            non_expr = [s for s in sides if not re.search(r"[×*xX]", s)]
            target = non_expr[0] if non_expr else sides[-1]
        m = re.search(r"\d+(?:\.\d+)?", target)
        return float(m.group(0)) if m else None

    for ln in md_text.splitlines():
        s = ln.strip()
        if not s.startswith("|"):
            if in_lec and s:
                in_lec = False
            continue
        cells = [c.strip() for c in s.strip("|").split("|")]
        norm = [re.sub(r"\s+", "", c).upper() for c in cells]
        if (
            any(c in ("L", "L值") for c in norm)
            and any(c in ("E", "E值") for c in norm)
            and any(c in ("C", "C值") for c in norm)
            and any(c in ("D", "D值", "D=L×E×C") for c in norm)
        ):
            in_lec = True
            idx_l = next(i for i, c in enumerate(norm) if c in ("L", "L值"))
            idx_e = next(i for i, c in enumerate(norm) if c in ("E", "E值"))
            idx_c = next(i for i, c in enumerate(norm) if c in ("C", "C值"))
            idx_d = next(i for i, c in enumerate(norm) if c in ("D", "D值", "D=L×E×C"))
            idx_lvl = next((i for i, c in enumerate(norm) if "等级" in c or "级别" in c), -1)
            continue
        if in_lec and set("".join(cells)) <= set("-: "):
            continue
        if in_lec and max(idx_l, idx_e, idx_c, idx_d) < len(cells):
            lv = _num(cells[idx_l])
            ev = _num(cells[idx_e])
            cv = _num(cells[idx_c])
            dv = _num(cells[idx_d], take_rhs=True)
            if lv is None or ev is None or cv is None or dv is None:
                continue
            checked += 1
            prod = round(lv * ev * cv, 4)
            if abs(prod - dv) > max(0.1, 0.02 * abs(prod)):
                errors.append({"row": cells[0][:30], "issue": f"D={dv} != L*E*C={prod} ({lv}*{ev}*{cv})"})
            if dv >= 160.0:
                errors.append({"row": cells[0][:30], "issue": f"剩余风险 D={dv} >= 160（超管控红线）"})
            if 0 <= idx_lvl < len(cells):
                lvl = cells[idx_lvl]
                # Support both Graham 5-band and hydropower 4-color risk labels; catch inverted grades without false alarms
                if 70 <= dv < 160 and not any(k in lvl for k in ("显著", "明显", "较大", "重大", "高", "一般", "黄", "橙")):
                    errors.append({"row": cells[0][:30], "issue": f"D={dv} 属较大/显著或一般(黄)风险，但表写 '{lvl}'"})
                elif 20 <= dv < 70 and not any(k in lvl for k in ("一般", "注意", "中", "低", "蓝", "黄")):
                    errors.append({"row": cells[0][:30], "issue": f"D={dv} 属一般或低(蓝)风险，但表写 '{lvl}'"})
                elif dv < 20 and any(k in lvl for k in ("显著", "较大", "重大", "高", "红", "橙")):
                    errors.append({"row": cells[0][:30], "issue": f"D={dv} 属稍有/低风险，但表写 '{lvl}'"})
    return {"ok": checked > 0 and len(errors) == 0, "checked_rows": checked, "errors": errors}


def check_duplicate_standards_tables(ch_dir: Path) -> List[Dict[str, Any]]:
    """Detect duplicate bibliography tables placed outside Chapter 2 (`02-basis.md`)."""
    findings: List[Dict[str, Any]] = []
    for fp in sorted(ch_dir.glob("*.md")):
        if fp.name.startswith("02-"):
            continue
        lines = fp.read_text(encoding="utf-8", errors="ignore").splitlines()
        i = 0
        while i < len(lines):
            st = lines[i].strip()
            if st.startswith("|") and ("标准编号" in st or "标准名称" in st) and ("用途" in st or "依据" in st or "类别" in st):
                j = i + 1
                codes = 0
                while j < len(lines) and lines[j].strip().startswith("|"):
                    if STD_PREFIX_RE.search(lines[j]):
                        codes += 1
                    j += 1
                if codes >= 6:
                    findings.append({"file": fp.name, "line": i + 1, "std_rows": codes, "header": st[:80]})
                i = j
                continue
            i += 1
    return findings


def audit_structure_geometry(md_text: str) -> List[Dict[str, Any]]:
    """Deterministically verify `top_elevation - bottom_elevation == depth` in Markdown tables."""
    errors: List[Dict[str, Any]] = []
    in_tbl = False
    expect_header = True
    idx_top = idx_bot = idx_dep = -1

    def _signed_num(raw: str) -> Optional[float]:
        s = raw.replace("＋", "+").replace("－", "-").replace("—", "-")
        m = re.search(r"[+-]?\d+(?:\.\d+)?", s)
        return float(m.group(0)) if m else None

    for ln_no, ln in enumerate(md_text.splitlines(), 1):
        st = ln.strip()
        if not st.startswith("|"):
            in_tbl = False
            expect_header = True
            continue
        cells = [c.strip() for c in st.strip("|").split("|")]
        if expect_header:
            expect_header = False
            norm = [re.sub(r"\s+", "", c) for c in cells]
            has_top = any(("池顶" in c or "顶标高" in c) for c in norm)
            has_bot = any(("池底" in c or "底标高" in c or "底板顶" in c) for c in norm)
            has_dep = any(("池深" in c or "净深" in c or "深(" in c or "深度" in c) for c in norm)
            if has_top and has_bot and has_dep:
                i_t = next(i for i, c in enumerate(norm) if "池顶" in c or "顶标高" in c)
                i_b = next(i for i, c in enumerate(norm) if "池底" in c or "底标高" in c or "底板顶" in c)
                i_d = next(i for i, c in enumerate(norm) if "池深" in c or "净深" in c or "深(" in c or "深度" in c)
                if len({i_t, i_b, i_d}) == 3:
                    in_tbl = True
                    idx_top, idx_bot, idx_dep = i_t, i_b, i_d
            continue
        if in_tbl and set("".join(cells)) <= set("-: "):
            continue
        if in_tbl and max(idx_top, idx_bot, idx_dep) < len(cells):
            top_v = _signed_num(cells[idx_top])
            bot_v = _signed_num(cells[idx_bot])
            dep_v = _signed_num(cells[idx_dep])
            if top_v is not None and bot_v is not None and dep_v is not None and dep_v > 0:
                calc = round(top_v - bot_v, 3)
                if abs(calc - dep_v) > 0.05:
                    errors.append(
                        {
                            "line": ln_no,
                            "row": cells[0][:24],
                            "top": top_v,
                            "bottom": bot_v,
                            "stated_depth": dep_v,
                            "expected_depth": calc,
                        }
                    )
    return errors


def audit_material_vs_equipment(ch3_md: str, equipment_ledger: List[Dict[str, Any]]) -> List[Dict[str, Any]]:
    """Flag discrete permanent equipment (unit in 台/套/组/辆) mixed into the construction materials table."""
    perm_names = []
    for eq in equipment_ledger or []:
        if str(eq.get("category") or "").lower() != "permanent":
            continue
        unit = str(eq.get("unit") or "").strip()
        if unit and unit not in ("台", "套", "组", "辆", "台套"):
            continue
        nm = str(eq.get("name") or "").strip()
        # Exclude passive civil/embedded items even if the ledger omitted unit
        if any(k in nm for k in ("预埋", "沟", "池", "孔", "基础", "垫层", "填料")):
            continue
        if len(nm) >= 3 and nm not in perm_names:
            perm_names.append(nm)
    if not perm_names:
        return []
    findings: List[Dict[str, Any]] = []
    in_mat_sec = False
    in_tbl = False
    for ln_no, ln in enumerate(ch3_md.splitlines(), 1):
        st = ln.strip()
        if st.startswith("#"):
            in_mat_sec = "材料" in st and "计划" in st
            in_tbl = False
            continue
        if not in_mat_sec:
            continue
        if not st.startswith("|"):
            in_tbl = False
            continue
        if set(st.replace("|", "")) <= set("-: "):
            in_tbl = True
            continue
        if in_tbl:
            cells = [c.strip() for c in st.strip("|").split("|")]
            row_name = cells[1] if len(cells) > 1 else cells[0]
            for nm in perm_names:
                if nm == row_name or (len(nm) >= 4 and nm in row_name):
                    findings.append({"line": ln_no, "row_name": row_name[:32], "matched_permanent": nm})
                    break
    return findings


def _extract_caption_parts(raw_line: str) -> Optional[Tuple[str, str, str]]:
    """Match a standalone table caption line and return `(old_label, title_tail, comment_tail)`."""
    s = re.sub(r"^[-*]\s+(?=(?:\*\*)?表\s*\d+)", "", raw_line.strip()).strip()
    m_cmt = COMMENT_BUBBLE_RE.search(s)
    cmt = ""
    if m_cmt:
        cmt = s[m_cmt.start() :].strip()
        s = s[: m_cmt.start()].strip()
    s_nobold = re.sub(r"^\*\*|\*\*$", "", s).strip()
    m = re.match(r"^(表\s*\d+(?:\.\d+)*-\d+|表\s*\d+)\s*(.*)$", s_nobold)
    if not m or len(s_nobold) >= 95:
        return None
    old_lbl = re.sub(r"\s+", "", m.group(1))
    title = m.group(2).strip().lstrip(":：、").strip()
    return (old_lbl, title, cmt)


def dedup_chapter_tables(md_text: str) -> Tuple[str, Dict[str, Any]]:
    """Remove exact duplicate Markdown tables inside the same chapter (same normalized body cells).

    Replaces subsequent duplicate blocks with a cross-reference to the first table label and
    rewrites references to the dropped label. Zero hardcoding, zero data loss.
    """
    lines = md_text.splitlines()
    keep_mask = [True] * len(lines)
    seen_sigs: Dict[str, Tuple[str, str]] = {}
    dup_replacements: List[Tuple[int, str]] = []
    old_to_first: Dict[str, str] = {}
    removed_info: List[Dict[str, str]] = []
    in_code = False

    i = 0
    while i < len(lines):
        st = lines[i].strip()
        if st.startswith("```"):
            in_code = not in_code
            i += 1
            continue
        if in_code:
            i += 1
            continue
        if st.startswith("|") and i + 1 < len(lines) and re.match(r"^\|\s*:?-{2,}", lines[i + 1].strip()):
            t_start = i
            j = i + 2
            while j < len(lines) and lines[j].strip().startswith("|"):
                j += 1
            t_end = j
            # Find caption line immediately above (up to 1 non-empty line)
            cap_idx: Optional[int] = None
            cap_lbl = ""
            cap_title = ""
            for k in range(t_start - 1, -1, -1):
                pv = lines[k].strip()
                if not pv:
                    continue
                if pv.startswith("#"):
                    break
                parts = _extract_caption_parts(pv)
                if parts:
                    cap_idx = k
                    cap_lbl, cap_title, _ = parts
                break
            # Build normalized cell signatures: (1) full header+body, (2) caption-title + body rows
            norm_rows: List[str] = []
            for r_ln in [lines[t_start]] + lines[t_start + 2 : t_end]:
                cells = [re.sub(r"\s+", "", c) for c in r_ln.strip().strip("|").split("|")]
                norm_rows.append("|".join(cells))
            body_sig = "\n".join(norm_rows[1:])
            norm_title = re.sub(r"[\s（）()]+", "", cap_title)
            full_key = "FULL::" + "\n".join(norm_rows)
            title_body_key = f"TB::{norm_title}::{body_sig}" if (norm_title and len(norm_rows) >= 3) else ""
            matched_ref: Optional[Tuple[str, str]] = None
            if len(norm_rows) >= 2 and full_key in seen_sigs:
                matched_ref = seen_sigs[full_key]
            elif title_body_key and title_body_key in seen_sigs:
                matched_ref = seen_sigs[title_body_key]
            if matched_ref is not None:
                first_lbl, first_title = matched_ref
                if cap_idx is not None:
                    for k in range(cap_idx, t_end):
                        keep_mask[k] = False
                else:
                    for k in range(t_start, t_end):
                        keep_mask[k] = False
                ref_note = f"（{cap_title or first_title}见{first_lbl}，此处不重复列示。）" if first_lbl else "（同前表，此处不重复列示。）"
                dup_replacements.append((cap_idx if cap_idx is not None else t_start, ref_note))
                if cap_lbl and first_lbl and cap_lbl != first_lbl:
                    old_to_first[cap_lbl] = first_lbl
                removed_info.append({"dropped": cap_lbl, "kept": first_lbl, "title": cap_title or first_title})
            elif len(norm_rows) >= 2:
                seen_sigs[full_key] = (cap_lbl, cap_title)
                if title_body_key:
                    seen_sigs[title_body_key] = (cap_lbl, cap_title)
            i = t_end
            continue
        i += 1

    if not dup_replacements:
        return md_text, {"removed_count": 0, "removed": []}

    rep_map = dict(dup_replacements)
    out: List[str] = []
    for idx, ln in enumerate(lines):
        if idx in rep_map:
            out.append(rep_map[idx])
        elif keep_mask[idx]:
            out.append(ln)

    if old_to_first:
        keys = sorted(old_to_first.keys(), key=len, reverse=True)
        alt = "|".join(re.escape(k) for k in keys)
        ref_re = re.compile(r"(?<![A-Za-z0-9表])(" + alt + r")(?![.\d-])")
        for idx, ln in enumerate(out):
            if ln.strip().startswith("**表"):
                continue
            out[idx] = ref_re.sub(lambda m: old_to_first[m.group(1)], ln)

    res = re.sub(r"\n{3,}", "\n\n", "\n".join(out))
    if md_text.endswith("\n") and not res.endswith("\n"):
        res += "\n"
    return res, {"removed_count": len(removed_info), "removed": removed_info}


def renumber_chapter_tables(md_text: str, chapter_no: int) -> Tuple[str, Dict[str, Any]]:
    """Deterministically unify Markdown table captions to `表{ch}.{sec}-{n}` and rewrite same-chapter refs.

    Never touches cross-chapter references (e.g., `表3.1-1` inside Chapter 1 stays untouched).
    """
    lines = md_text.splitlines()
    out: List[str] = list(lines)
    cur_sec_key = str(chapter_no)
    sec_counters: Counter = Counter()
    old_to_new: Dict[str, str] = {}
    table_index: List[Dict[str, Any]] = []
    anonymous_tables: List[Dict[str, Any]] = []
    in_code = False

    # Pass 1: discover every Markdown table and unify its caption line
    i = 0
    while i < len(lines):
        st = lines[i].strip()
        if st.startswith("```"):
            in_code = not in_code
            i += 1
            continue
        if in_code:
            i += 1
            continue
        m_h2 = re.match(r"^##\s+(\d+)\.(\d+)(?:\s|$)", st)
        if m_h2 and int(m_h2.group(1)) == chapter_no:
            cur_sec_key = f"{chapter_no}.{m_h2.group(2)}"
            i += 1
            continue
        # Detect start of a Markdown table block (header row + separator row)
        if st.startswith("|") and i + 1 < len(lines) and re.match(r"^\|\s*:?-{2,}", lines[i + 1].strip()):
            # Look backwards up to 2 non-empty lines for an existing caption
            cap_idx: Optional[int] = None
            cap_parts: Optional[Tuple[str, str, str]] = None
            is_review_appendix = False
            checked = 0
            for j in range(i - 1, -1, -1):
                prev = lines[j].strip()
                if not prev:
                    continue
                if prev.startswith("#"):
                    if "待核与源件异常清单" in prev:
                        is_review_appendix = True
                    break
                parts = _extract_caption_parts(prev)
                if parts:
                    cap_idx = j
                    cap_parts = parts
                    break
                checked += 1
                if checked >= 1:
                    break
            if is_review_appendix:
                # Skip review-only inline issue tables so formal & review table numbers stay 1:1 aligned
                i += 2
                while i < len(lines) and lines[i].strip().startswith("|"):
                    i += 1
                continue
            sec_counters[cur_sec_key] += 1
            new_lbl = f"表{cur_sec_key}-{sec_counters[cur_sec_key]}"
            if cap_idx is not None and cap_parts is not None:
                old_lbl, title_tail, cmt_tail = cap_parts
                # Only record old->new rewrite mapping for same-chapter or chapter-less `表1` labels
                is_same_ch = bool(
                    re.fullmatch(r"表\d+", old_lbl) or old_lbl.startswith((f"表{chapter_no}.", f"表{chapter_no}-"))
                )
                if is_same_ch and old_lbl != new_lbl:
                    old_to_new[old_lbl] = new_lbl
                rebuilt = f"**{new_lbl} {title_tail}**" if title_tail else f"**{new_lbl}**"
                if cmt_tail:
                    rebuilt = f"{rebuilt} {cmt_tail}"
                out[cap_idx] = rebuilt
                table_index.append({"line": cap_idx + 1, "old": old_lbl, "new": new_lbl, "title": title_tail})
            else:
                # Record anonymous table without fabricating a fake title in prose
                anonymous_tables.append({"line": i + 1, "suggested_label": new_lbl, "header": st[:60]})
                table_index.append({"line": i + 1, "old": "", "new": new_lbl, "title": ""})
            # Skip rest of this table block
            i += 2
            while i < len(lines) and lines[i].strip().startswith("|"):
                i += 1
            continue
        i += 1

    # Pass 2: rewrite same-chapter prose references (`见表1`, `见表4.2.6-3`) using longest-first regex
    ref_rewrites = 0
    if old_to_new:
        sorted_keys = sorted(old_to_new.keys(), key=len, reverse=True)
        alt = "|".join(re.escape(k) for k in sorted_keys)
        ref_re = re.compile(r"(?<![A-Za-z0-9表])(" + alt + r")(?![.\d-])")
        for idx, ln in enumerate(out):
            if ln.strip().startswith("**表") and "表" in ln[:6]:
                continue
            new_ln, n = ref_re.subn(lambda m: old_to_new[m.group(1)], ln)
            if n > 0:
                out[idx] = new_ln
                ref_rewrites += n

    res = "\n".join(out)
    if md_text.endswith("\n") and not res.endswith("\n"):
        res += "\n"
    return res, {
        "tables_total": len(table_index),
        "renamed_count": len(old_to_new),
        "ref_rewrites": ref_rewrites,
        "anonymous_tables": anonymous_tables,
        "mapping": old_to_new,
        "table_index": table_index,
    }
