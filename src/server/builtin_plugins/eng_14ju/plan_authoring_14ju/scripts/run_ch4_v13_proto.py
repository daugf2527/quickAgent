#!/usr/bin/env python3
"""V13 Dual-Channel Chapter-4 Runner (Clean Formal Prose + Structured Audit View).

Implements the 4 proven architectural fixes with end-to-end auto assembly & export:
  1. Single-call structured JSON output per section:
       - `body_markdown`: pure GB/T 1.1 / ASD-STE100-style human prose (no hedging
         brackets, no inline disclaimers, no AI workflow words, tables for lists >= 4).
       - `issues`: structured list [{location, severity, summary, source_ref, action}].
  2. Deterministic dual rendering:
       - `<id>_formal.md` (clean human-facing text + verbatim {{TABLE:<id>}})
       - `<id>_review.md` (clean text + native Word bubble comment markers + structured
         待核与源件异常清单表)
  3. Deterministic G10 prose lint (`prose_lint.py`) + surgical single-sentence
     tighten pass ONLY on flagged long sentences, guarded by `check_numeric_conservation`.
  4. Optional `--assemble` (merges into `chapters/04-process.md` + `chapters_review/04-process.md`
     and runs all 10 deterministic gates G1-G9 + G10 with live rag-go check-batch ledger)
     and `--export-docx` (renders clean `正式报审版.docx` and annotated `溯源批注审稿版.docx`).
"""

from __future__ import annotations

import argparse
import concurrent.futures
import json
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

SCRIPT_DIR = Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import prose_lint  # noqa: E402
import prose_polish  # noqa: E402
import run_ch4_v11_ab as base_runner  # noqa: E402

BLOCK_RE = re.compile(
    r"<!--BLOCK_START:([A-Za-z0-9_-]+)-->\s*\n(.*?)\n<!--BLOCK_END:\1-->",
    re.DOTALL,
)
ANCHOR_RE = re.compile(r"\{\{TABLE:([A-Za-z0-9_-]+)\}\}")
JSON_FENCE_RE = re.compile(r"```(?:json)?\s*(\{.*\})\s*```", re.DOTALL)


def _pick_python_with(module_name: str) -> str:
    candidates = [
        sys.executable,
        "/home/user10/v2-deploy/.venv-ooxml/bin/python",
        shutil.which("python3") or "",
    ]
    seen = set()
    for exe in candidates:
        if not exe or exe in seen or not Path(exe).is_file():
            continue
        seen.add(exe)
        rc = subprocess.run(
            [exe, "-c", f"import {module_name}"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            check=False,
        ).returncode
        if rc == 0:
            return exe
    return sys.executable


def _extract_json(raw: str) -> Dict[str, Any]:
    s = raw.strip()
    m = JSON_FENCE_RE.search(s)
    if m:
        s = m.group(1)
    elif not s.startswith("{"):
        i = s.find("{")
        j = s.rfind("}")
        if i != -1 and j != -1 and j > i:
            s = s[i : j + 1]
    data = json.loads(s)
    if not isinstance(data, dict) or "body_markdown" not in data:
        raise ValueError("JSON missing required field body_markdown")
    if not isinstance(data.get("issues"), list):
        data["issues"] = []
    return data


def _load_tables(tables_md: str) -> Dict[str, str]:
    p = Path(tables_md) if tables_md else None
    if not p or not p.is_file():
        return {}
    return {m.group(1): m.group(2).strip() for m in BLOCK_RE.finditer(p.read_text(encoding="utf-8"))}


def _inject_tables(text: str, tables: Dict[str, str]) -> str:
    return ANCHOR_RE.sub(lambda m: tables.get(m.group(1), m.group(0)), text)


def _normalize_heading_level(body: str, target_heading: str) -> str:
    """Ensure the leading heading uses the exact markdown depth declared in `target_heading`."""
    out = base_runner.ensure_section_heading(body, target_heading)
    m_tgt = re.match(r"^(#{2,4})\s+", target_heading.strip())
    if not m_tgt:
        return out
    tgt_hashes = m_tgt.group(1)
    lines = out.splitlines()
    if lines:
        m_cur = re.match(r"^(#{1,6})(\s+.+)$", lines[0].strip())
        if m_cur:
            lines[0] = f"{tgt_hashes}{m_cur.group(2)}"
            return "\n".join(lines)
    return out


def _clean_comment_text(val: Any) -> str:
    s = str(val or "—").replace("\n", " ").strip()
    for bad in ("〖", "〗", "【", "】"):
        s = s.replace(bad, "")
    return s.replace("｜", "|")


def _inject_word_bubble_comments(formal_md: str, issues: List[Dict[str, Any]]) -> str:
    """Attach Word right-side comment markers cleanly at the end of the section heading line."""
    if not issues:
        return formal_md
    markers: List[str] = []
    for it in issues:
        sev = _clean_comment_text(it.get("severity") or "一般")
        loc = _clean_comment_text(it.get("location") or "本节")
        summ = _clean_comment_text(it.get("summary") or "")
        src = _clean_comment_text(it.get("source_ref") or "—")
        act = _clean_comment_text(it.get("action") or "—")
        if not summ:
            continue
        markers.append(f"〖批注｜[{sev}] {loc}：{summ}；依据：{src}；建议：{act}〗")
    if not markers:
        return formal_md
    lines = formal_md.splitlines()
    if lines:
        # Place after first non-empty body paragraph (or heading if single line) so Word bubbles stay compact
        insert_idx = 0
        for i in range(1, len(lines)):
            if lines[i].strip() and not lines[i].strip().startswith(("#", "|", "```")):
                insert_idx = i
                break
        lines[insert_idx] = lines[insert_idx].rstrip() + " " + " ".join(markers)
        return "\n".join(lines) + "\n"
    return formal_md


def _render_issues_table(issues: List[Dict[str, Any]]) -> str:
    if not issues:
        return "\n\n#### 附：本节待核与源件异常清单\n\n（本节无待核项）\n"
    rows = [
        "",
        "",
        "#### 附：本节待核与源件异常清单（审稿版专有，正式报审版已剥离）",
        "",
        "| 序号 | 位置 | 等级 | 问题/异常 | 依据来源 | 建议闭环动作 |",
        "|---:|---|---|---|---|---|",
    ]
    for idx, it in enumerate(issues, 1):
        def _cell(k: str, row: Dict[str, Any] = it) -> str:
            return str(row.get(k) or "—").replace("|", "｜").replace("\n", " ").strip()
        rows.append(
            f"| {idx} | {_cell('location')} | {_cell('severity')} | {_cell('summary')} | {_cell('source_ref')} | {_cell('action')} |"
        )
    return "\n".join(rows) + "\n"


def _strip_titleblock_table_rows(md: str) -> str:
    """Drop drawing titleblock / border metadata rows mistakenly emitted into site facility tables."""
    drop_markers = ("（图签）", "（图号）", "图签文字", "图框区")
    out: List[str] = []
    for ln in md.splitlines():
        if ln.lstrip().startswith("|") and any(m in ln for m in drop_markers):
            continue
        out.append(ln)
    return "\n".join(out)


def _normalize_punctuation(md: str) -> str:
    """Collapse doubled Chinese punctuation and `;和` glitches without touching numbers."""
    return prose_polish.clean_punctuation_artifacts(md)


def _strip_inline_residual_markers(md: str) -> str:
    """Clean rare model-leaked inline hedging tags and doubled Chinese punctuation without altering numbers."""
    out = re.sub(r"〔\s*待(?:核实|复核|原图核定)[：:][^〕]*〕", "", md)
    return _normalize_punctuation(out)


def _surgical_shorten(
    text: str,
    long_sents: List[str],
    base_url: str,
    api_key: str,
    model: str,
) -> Dict[str, Any]:
    if not long_sents:
        return {"text": text, "attempted": 0, "accepted": 0, "rejected": 0, "edits": []}
    sys_p = (
        "你是工程中文句子拆分编辑。只做一件事：把输入的单个长句拆成 2～4 个连贯短中句（每句 20～42 字），"
        "保留**全部原有数字、小数点、单位、标准号、构件名与事实含义，一字不增不减**。"
        "只输出单行纯文本短句（不要换行、解释、标题或引号）。"
    )
    cur = text
    accepted = 0
    rejected = 0
    edits: List[Dict[str, Any]] = []
    for sent in long_sents[:20]:
        if sent not in cur:
            continue
        user_p = f"原长句：\n{sent}"
        try:
            rewritten, _ = base_runner.call_llm(
                base_url, api_key, model, sys_p, user_p, max_tokens=2048, temperature=0.1, timeout=90
            )
        except Exception as e:
            rejected += 1
            edits.append({"status": "error", "reason": str(e), "before": sent[:80]})
            continue
        rew = re.sub(r"\s*\n+\s*", "", rewritten.strip()).strip('"').strip("“”")
        cons = prose_lint.check_numeric_conservation(sent, rew)
        safe_split = prose_polish.is_safe_sentence_split(sent, rew)
        if cons["ok"] and safe_split and len(rew) <= int(len(sent) * 1.25):
            cur = cur.replace(sent, rew, 1)
            accepted += 1
            edits.append({"status": "accepted", "before": sent, "after": rew})
        else:
            rejected += 1
            reason = "rejected_fragment_split" if (cons["ok"] and not safe_split) else "rejected_conservation"
            edits.append({"status": reason, "check": cons, "before": sent[:80], "after": rew[:80]})
    return {
        "text": cur,
        "attempted": accepted + rejected,
        "accepted": accepted,
        "rejected": rejected,
        "edits": edits,
    }


def _load_shared_facts_brief(spec: Dict[str, Any]) -> str:
    sf_raw = str(spec.get("shared_facts_path") or "").strip()
    if not sf_raw:
        return "（无共享事实锁）"
    sp = Path(sf_raw)
    if not sp.is_file():
        return "（无共享事实锁）"
    try:
        obj = json.loads(sp.read_text(encoding="utf-8"))
    except Exception:
        return "（无共享事实锁）"
    lines: List[str] = []
    for f in (obj.get("facts") or [])[:28]:
        lines.append(f"- {f.get('item')}：**{f.get('value')}**（来源：{f.get('source', '原件')}）")
    params = obj.get("parameters") or []
    if params:
        lines.append("\n### PatchBoard 强类型参数锁（全章并行小节严禁偏离；unresolved 项保留“待设计确认”，严禁各自编值！）")
        for p in params[:30]:
            st = p.get("status") or "locked"
            u = f"{p.get('unit')}" if p.get("unit") else ""
            lines.append(
                f"- [{st}|{p.get('category', 'general')}] `{p.get('param_id', '')}` {p.get('name', '')} = "
                f"**{p.get('value', '待设计确认')}{u}**｜适用：{p.get('scope', '全本')}（来源：{p.get('source', '原件')}）"
            )
    sched_lock = obj.get("schedule_lock") or {}
    sched_tasks = sched_lock.get("matched_tasks") or []
    if sched_lock:
        lines.append("\n### 进度真源锁（schedule_nodes.json，严禁无依据编造起止日期/流水步距/模板周转节拍！）")
        if sched_tasks:
            for tk in sched_tasks[:12]:
                q_parts = list(tk.get("inline_quantities") or []) + [
                    f"{q.get('resource')}:{q.get('qty')}" for q in (tk.get("quantities") or [])[:4]
                ]
                q_str = f"｜量:{','.join(str(x) for x in q_parts)}" if q_parts else ""
                lines.append(
                    f"- `{tk.get('code', '')}` {tk.get('name', '')}｜{tk.get('start', '?')}～{tk.get('finish', '?')}｜"
                    f"{tk.get('duration_days', '?')}d{q_str}（来源：{tk.get('source', '')}）"
                )
        else:
            lines.append("- （未匹配到本项目进度节点；第三章表3.1-1 起止日期与工期须标“待总进度确认”，禁止编造！）")
    scope_mx = obj.get("scope_matrix") or []
    if scope_mx:
        lines.append("\n### 界区与责任划分锁（严禁跨章自相矛盾；业主负责项若需在本方案描述工艺衔接，必须明确写“由业主负责施工并办理交面验收，本标配合接口复核”，不得写成由本标承建！）")
        for sm in scope_mx[:12]:
            lines.append(
                f"- [{sm.get('responsible', '待定')}] {sm.get('work_package')}：{sm.get('boundary', '')}（来源：{sm.get('source', '原件')}）"
            )
    eq_ledger = obj.get("equipment_ledger") or []
    if eq_ledger:
        lines.append("\n### 分站设备实体台账锁（严禁跨站合并、严禁把不同名称设备凑总数、严禁把待核改写为确定台数、permanent 类永久设备不得混入施工机械表或施工材料表！）")
        for eq in eq_ledger[:35]:
            lines.append(
                f"- [{eq.get('category', 'permanent')}] {eq.get('site', '通用')}｜{eq.get('name')}｜"
                f"{eq.get('spec', '')}｜{eq.get('qty', '待核')}{eq.get('unit', '')}（{eq.get('source', '原件')}）"
            )
    conflicts = obj.get("conflicts") or []
    if conflicts:
        lines.append("\n### 原件口径冲突仲裁（统一采用 chosen；status=unresolved 项在正文保留“待设计确认”占位并记入 issues，禁止臆测！）")
        for c in conflicts[:16]:
            vals = "；".join(str(v) for v in (c.get("values") or []))
            st_lbl = c.get("status") or "unresolved"
            lines.append(
                f"- [{st_lbl}] {c.get('item')}：冲突值=[{vals}] → 统一口径：**{c.get('chosen')}**（{c.get('reason', '')}）"
            )
    return "\n".join(lines) if lines else "（未提取到共享事实）"


def _load_version_conflicts_brief(spec: Dict[str, Any]) -> str:
    vc_raw = str(spec.get("version_conflicts_path") or "").strip()
    if not vc_raw:
        return "（无记录）"
    vp = Path(vc_raw)
    if not vp.is_file():
        return "（无记录）"
    try:
        obj = json.loads(vp.read_text(encoding="utf-8"))
    except Exception:
        return "（无记录）"
    lines: List[str] = []
    for vc in (obj.get("version_conflicts") or [])[:10]:
        lines.append(
            f"- 新版覆盖旧版：{Path(str(vc.get('canonical_new') or '')).name} "
            f"覆盖 {Path(str(vc.get('legacy_old') or '')).name}（共享图号 {vc.get('shared_drawing_nos_count', 0)} 个）"
        )
    unp = obj.get("unprovided_referenced_docs") or []
    if unp:
        lines.append(f"- 引用但未提供的附件（须记入 issues 而非正文中臆造）：{', '.join(str(x)[:60] for x in unp[:12])}")
    return "\n".join(lines) if lines else "（无版本冲突或未附文档）"


def _load_exemplar_text(sec: Dict[str, Any]) -> str:
    ex_raw = str(sec.get("exemplar") or "").strip()
    if not ex_raw:
        return "（本工程无对应范本，直接按工程短中句与表格规范撰写）"
    ep = Path(ex_raw)
    if not ep.is_file():
        return "（本工程无对应范本）"
    return ep.read_text(encoding="utf-8", errors="ignore")[:3200]


def load_industry_blocked_patterns(industry: str) -> List[Dict[str, str]]:
    """Load industry-scoped blocked regex rules from the SSOT `rules/compliance-redlines.json`."""
    rp = SCRIPT_DIR.parent / "rules" / "compliance-redlines.json"
    if not rp.is_file():
        return []
    try:
        data = json.loads(rp.read_text(encoding="utf-8"))
    except Exception:
        return []
    out: List[Dict[str, str]] = []
    for rset in (data.get("ruleSets") or {}).values():
        for rule in rset.get("rules") or []:
            for bp in rule.get("blockedPatterns") or []:
                apps = bp.get("appliesToIndustries") or ["*"]
                if "*" not in apps and industry not in apps:
                    continue
                if bp.get("allowNegation"):
                    continue
                pat = str(bp.get("pattern") or "").strip()
                if pat:
                    out.append({"pattern": pat, "reason": str(bp.get("reason") or "")})
    return out


def format_industry_rules_brief(industry: str) -> str:
    """Render SSOT industry redlines dynamically for LLM prompts (zero hardcoded standard codes)."""
    pats = load_industry_blocked_patterns(industry)
    if not pats:
        return "（无额外行业禁用规则）"
    return "\n".join(f"- 禁用模式 `{p['pattern']}`：{p['reason']}" for p in pats)


def filter_craft_cards_live(
    cards: List[Dict[str, Any]],
    rag_url: str,
    as_of_date: str,
    industry: str = "pumped_storage_power",
) -> Tuple[List[Dict[str, Any]], List[Dict[str, str]]]:
    """Validate EVERY cached craft-card clause live against `rag-go` `check-batch` & SSOT industry rules.

    Automatically drops any clause whose standard is no longer `active`, has an abolished/upcoming alert,
    or matches `compliance-redlines.json` `blockedPatterns` for `industry`. Zero stale static cards!
    """
    if not cards:
        return [], []
    cdir = SCRIPT_DIR.parent / "references" / "craft_cards"
    blocked = [
        (re.compile(p["pattern"]), p["reason"])
        for p in load_industry_blocked_patterns(industry)
    ]
    loaded: List[Dict[str, Any]] = []
    all_codes: set = set()
    for c in cards:
        jp = cdir / str(c.get("json_file") or "")
        if jp.is_file():
            try:
                obj = json.loads(jp.read_text(encoding="utf-8"))
                clauses = obj.get("clauses") or []
                for cl in clauses:
                    sc = str(cl.get("standard_code") or "").strip()
                    if sc:
                        all_codes.add(sc)
                loaded.append({**c, "clauses": clauses})
            except Exception:
                continue
        else:
            for cl in c.get("clauses") or []:
                sc = str(cl.get("standard_code") or "").strip()
                if sc:
                    all_codes.add(sc)
            loaded.append(dict(c))

    active_norm: set = set()
    abolished_norm: set = set()
    upcoming_norm: set = set()
    live_ok = False
    if all_codes and rag_url:
        try:
            ledger = base_runner.rag_check_batch(rag_url, sorted(all_codes), as_of_date)
            live_ok = True
            for al in ledger.get("abolished_alerts") or []:
                abolished_norm.add(re.sub(r"\s+", "", str(al.get("standard_code") or "")).upper())
            for un in ledger.get("upcoming_notices") or []:
                uc = str(un.get("standard_code") or "").strip()
                if uc:
                    upcoming_norm.add(re.sub(r"\s+", "", uc).upper())
            for rec in ledger.get("lifecycle_records") or []:
                if rec.get("match_kind") != "exact" or rec.get("superseded_by"):
                    continue
                nc = re.sub(r"\s+", "", str(rec.get("standard_code") or "")).upper()
                st = str(rec.get("registry_norm_status") or rec.get("norm_status") or "").lower()
                if st == "active":
                    active_norm.add(nc)
        except Exception as exc:
            print(f"[CRAFT_CARDS_LIVE_FAIL] {exc} -> dropping cached cards for safety", flush=True)
            return [], [{"reason": f"rag_check_batch_failed:{exc}"}]

    kept_cards: List[Dict[str, Any]] = []
    dropped: List[Dict[str, str]] = []
    for c in loaded:
        kept_clauses: List[Dict[str, Any]] = []
        for cl in c.get("clauses") or []:
            sc = str(cl.get("standard_code") or "").strip()
            nc = re.sub(r"\s+", "", sc).upper()
            snip = str(cl.get("snippet") or "")
            if any(rx.search(sc) or rx.search(snip) for rx, _ in blocked):
                dropped.append({"card": str(c.get("id") or ""), "code": sc, "reason": "industry_blocked"})
                continue
            if live_ok and (nc in abolished_norm or nc in upcoming_norm or nc not in active_norm):
                dropped.append({"card": str(c.get("id") or ""), "code": sc, "reason": "not_live_active"})
                continue
            kept_clauses.append(cl)
        if kept_clauses:
            ncard = dict(c)
            ncard["clauses"] = kept_clauses
            ncard["use_inline_clauses"] = True
            kept_cards.append(ncard)
    return kept_cards, dropped


def _load_craft_cards_index(craft_dir: Optional[Path] = None) -> List[Dict[str, Any]]:
    cdir = craft_dir or (SCRIPT_DIR.parent / "references" / "craft_cards")
    idx_p = cdir / "index.json"
    if not idx_p.is_file():
        return []
    try:
        data = json.loads(idx_p.read_text(encoding="utf-8"))
        return [c for c in (data.get("cards") or []) if isinstance(c, dict) and c.get("verified_active_only")]
    except Exception:
        return []


def match_craft_cards_brief(query_text: str, cards: List[Dict[str, Any]], max_cards: int = 2, max_chars: int = 2600) -> str:
    """Match live-verified standard craft cards by keyword overlap; returns empty note when none match."""
    if not cards or not (query_text or "").strip():
        return "（未启用预制标准工艺卡，完全以本次实时 rag-go 检索原文为准）"
    q = query_text
    scored: List[Any] = []
    for c in cards:
        kws = [str(k).strip() for k in (c.get("keywords") or []) if str(k).strip()]
        hits = sum(1 for k in kws if k in q)
        if hits > 0:
            scored.append((hits, c))
    if not scored:
        return "（本节未命中已核验标准工艺卡，以实时检索规范原文为准）"
    scored.sort(key=lambda pair: pair[0], reverse=True)
    blocks: List[str] = []
    used = 0
    for _score, c in scored[:max_cards]:
        if c.get("use_inline_clauses") or not c.get("md_file"):
            txt = f"### {c.get('title', '')}\n" + "\n".join(
                f"- [{it.get('standard_code', '')} | {it.get('standard_name', '')} | p.{it.get('page_start', '')}] {it.get('snippet', '')}"
                for it in (c.get("clauses") or [])[:4]
            )
        else:
            md_p = SCRIPT_DIR.parent / "references" / "craft_cards" / str(c["md_file"])
            txt = md_p.read_text(encoding="utf-8", errors="ignore").strip() if md_p.is_file() else ""
        if not txt:
            continue
        seg = txt[:max(600, max_chars - used)]
        blocks.append(seg)
        used += len(seg)
        if used >= max_chars:
            break
    return "\n\n".join(blocks)


def _run_assemble_and_gates(
    spec: Dict[str, Any],
    run_dir: Path,
    results_by_id: Dict[str, Dict[str, Any]],
    rag_url: str,
    as_of_date: str,
) -> Dict[str, Any]:
    formal_parts = ["# 第四章 施工工艺方法"]
    review_parts = ["# 第四章 施工工艺方法"]
    seen_h2 = set()
    total_issues = 0
    for sec in spec["sections"]:
        sid = sec["id"]
        parent_h2 = str(sec.get("parent_heading") or "").strip()
        if parent_h2 and not parent_h2.startswith("##"):
            parent_h2 = "## " + parent_h2.lstrip("#").strip()
        m_ph = re.match(r"^##\s+(\d+\.\d+)", parent_h2)
        if m_ph and m_ph.group(1) not in seen_h2:
            seen_h2.add(m_ph.group(1))
            formal_parts.append(parent_h2)
            review_parts.append(parent_h2)
        m_sh = re.match(r"^##\s+(\d+\.\d+)", str(sec.get("heading") or "").strip())
        if m_sh:
            seen_h2.add(m_sh.group(1))
        fp = run_dir / f"{sid}_formal.md"
        rp = run_dir / f"{sid}_review.md"
        if fp.is_file():
            formal_parts.append(fp.read_text(encoding="utf-8").strip())
        if rp.is_file():
            review_parts.append(rp.read_text(encoding="utf-8").strip())
        total_issues += int((results_by_id.get(sid) or {}).get("issues_count") or 0)

    chapters_dir = run_dir / "chapters"
    chapters_review_dir = run_dir / "chapters_review"
    chapters_dir.mkdir(parents=True, exist_ok=True)
    chapters_review_dir.mkdir(parents=True, exist_ok=True)
    formal_path = chapters_dir / "04-process.md"
    review_path = chapters_review_dir / "04-process.md"
    formal_text, bp_formal = prose_polish.dedup_boilerplate_sentences(
        _normalize_punctuation("\n\n".join(formal_parts)) + "\n", min_repeats=3, max_keep=1
    )
    review_text, bp_review = prose_polish.dedup_boilerplate_sentences(
        _normalize_punctuation("\n\n".join(review_parts)) + "\n", min_repeats=3, max_keep=1
    )
    formal_text, dedup_f = prose_polish.dedup_chapter_tables(formal_text)
    review_text, _dedup_r = prose_polish.dedup_chapter_tables(review_text)
    formal_text, tbl_meta_f = prose_polish.renumber_chapter_tables(formal_text, 4)
    review_text, _tbl_meta_r = prose_polish.renumber_chapter_tables(review_text, 4)
    geom_errs = prose_polish.audit_structure_geometry(formal_text)
    print(
        f"[CH4_POLISH] formal_bp={bp_formal} review_bp={bp_review} dedup_tbl={dedup_f['removed_count']} "
        f"tables={tbl_meta_f['tables_total']} renamed={tbl_meta_f['renamed_count']} "
        f"anon={len(tbl_meta_f['anonymous_tables'])} geom_errs={len(geom_errs)}",
        flush=True,
    )
    if geom_errs:
        print(f"[CH4_GEOM_ERRS] {geom_errs}", flush=True)
    formal_path.write_text(formal_text, encoding="utf-8")
    review_path.write_text(review_text, encoding="utf-8")

    # Fetch live rag-go check-batch ledger across all cited codes in the assembled chapter
    cited_codes = sorted({m.group(0) for m in base_runner.STD_CODE_RE.finditer(formal_text)})
    ledger: Dict[str, Any] = {}
    if cited_codes:
        try:
            ledger = base_runner.rag_check_batch(rag_url, cited_codes, as_of_date)
        except Exception as exc:
            print(f"[WARN] assembled check-batch failed: {exc}", flush=True)
    if ledger:
        formal_up, up_f = prose_polish.replace_superseded_standards(formal_text, ledger)
        if up_f:
            review_up, _up_r = prose_polish.replace_superseded_standards(review_text, ledger)
            formal_text, review_text = formal_up, review_up
            formal_path.write_text(formal_text, encoding="utf-8")
            review_path.write_text(review_text, encoding="utf-8")
            print(f"[CH4_STD_UPGRADE] {up_f}", flush=True)
    ledger_path = run_dir / "rag_ledger.json"
    ledger_path.write_text(json.dumps(ledger, ensure_ascii=False, indent=2), encoding="utf-8")

    # G1-G9 deterministic hard gates on assembled formal chapter
    gate_report_path = run_dir / "ch4_v13_gate_report.json"
    cmd_g = [
        sys.executable,
        str(SCRIPT_DIR / "ch4_assemble_and_gate.py"),
        "--single-file", str(formal_path),
        "--out-report", str(gate_report_path),
    ]
    if spec.get("tables_md"):
        cmd_g += ["--tables-md", str(spec["tables_md"])]
    if spec.get("table_facts"):
        cmd_g += ["--table-facts", str(spec["table_facts"])]
    if spec.get("must_cover_file"):
        cmd_g += ["--must-cover", str(spec["must_cover_file"])]
    if spec.get("forbidden_terms_file"):
        cmd_g += ["--forbidden-terms", str(spec["forbidden_terms_file"])]
    if cited_codes and ledger:
        cmd_g += ["--rag-ledger", str(ledger_path)]
    subprocess.run(cmd_g, check=False)
    gate_rep = json.loads(gate_report_path.read_text(encoding="utf-8")) if gate_report_path.is_file() else {}

    # G4 verbatim table check across bound table_ids in spec
    bound_tables = [
        tid
        for sec in spec["sections"]
        for tid in (sec.get("table_ids") or [])
    ]
    tables_map = _load_tables(spec.get("tables_md", ""))
    missing_tables = [tid for tid in bound_tables if tid in tables_map and tables_map[tid] not in formal_text]

    # G10 readability lint on assembled formal chapter
    lint_report_path = run_dir / "ch4_v13_lint_report.json"
    lint_rep = prose_lint.lint_text(formal_text, max_sentence_len=75)
    lint_report_path.write_text(json.dumps(lint_rep, ensure_ascii=False, indent=2), encoding="utf-8")

    return {
        "formal_md": str(formal_path),
        "review_md": str(review_path),
        "cited_codes_count": len(cited_codes),
        "issues_total": total_issues,
        "tables_bound": len(bound_tables),
        "tables_verbatim_ok": len(missing_tables) == 0,
        "tables_missing_or_altered": missing_tables,
        "gate_g1_g9": {
            "ok": gate_rep.get("ok"),
            "hard_fail_count": gate_rep.get("hard_fail_count"),
            "gates_triggered": sorted({f["gate"] for f in gate_rep.get("findings") or []}),
            "report_path": str(gate_report_path),
        },
        "gate_g10_prose": {
            "ok": lint_rep.get("ok"),
            "chars": lint_rep.get("chars"),
            "sentences": lint_rep.get("sentences"),
            "avg_sentence_len": lint_rep.get("avg_sentence_len"),
            "long_75_count": lint_rep.get("long_75_count"),
            "long_75_ratio_pct": lint_rep.get("long_75_ratio_pct"),
            "hedge_count": lint_rep.get("hedge_count"),
            "prohib_per_10k": lint_rep.get("prohib_per_10k"),
            "jargon_hits": lint_rep.get("jargon_hits"),
            "internal_file_ids": lint_rep.get("internal_file_ids"),
            "double_punct_count": lint_rep.get("double_punct_count"),
            "coord_spam_count": lint_rep.get("coord_spam_count"),
            "issues": lint_rep.get("issues"),
            "report_path": str(lint_report_path),
        },
    }


def _export_dual_docx(
    run_dir: Path,
    title: str,
    as_of_date: str,
    org_name: str,
) -> Dict[str, Any]:
    py_exe = _pick_python_with("docx")
    export_py = SCRIPT_DIR / "export_annotated_docx.py"
    safe_title = re.sub(r'[\\/:*?"<>|]+', "_", title).strip("_ ") or "第四章_施工工艺方法"
    date_label = ""
    m_d = re.match(r"^(\d{4})-(\d{2})", as_of_date or "")
    if m_d:
        date_label = f"{m_d.group(1)}年{int(m_d.group(2))}月"

    formal_docx = run_dir / f"{safe_title}_第四章_正式报审版.docx"
    review_docx = run_dir / f"{safe_title}_第四章_溯源批注审稿版.docx"

    def _run_export(ch_dir: Path, out_docx: Path) -> str:
        cmd = [
            py_exe, str(export_py),
            "--chapters-dir", str(ch_dir),
            "--out", str(out_docx),
            "--title", f"{title}（第四章 施工工艺方法）",
        ]
        if date_label:
            cmd += ["--date", date_label]
        if org_name:
            cmd += ["--org", org_name]
        res = subprocess.run(cmd, capture_output=True, text=True, check=False)
        if res.returncode != 0:
            raise RuntimeError(
                f"export_annotated_docx.py failed for {out_docx.name}: {res.stderr[-800:] or res.stdout[-800:]}"
            )
        return res.stdout.strip()

    formal_log = _run_export(run_dir / "chapters", formal_docx)
    review_log = _run_export(run_dir / "chapters_review", review_docx)
    return {
        "formal_docx": str(formal_docx),
        "formal_log": formal_log,
        "review_docx": str(review_docx),
        "review_log": review_log,
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="Run V13 dual-channel Chapter-4 pipeline.")
    ap.add_argument("--spec", required=True)
    ap.add_argument("--config-dir", default="/home/user10/v2-deploy/quickagent-web/isolated/config")
    ap.add_argument("--rag-url", default="http://127.0.0.1:8082")
    ap.add_argument("--libraries", default="", help="Optional comma-separated rag-go library override")
    ap.add_argument("--concurrency", type=int, default=3)
    ap.add_argument("--resume", action="store_true", help="Reuse existing <id>_formal.md and <id>_raw.json outputs")
    ap.add_argument("--assemble", action="store_true", help="Assemble chapters/04-process.md and run G1-G10 gates")
    ap.add_argument("--export-docx", action="store_true", help="Export dual Word deliverables (implies --assemble)")
    ap.add_argument("--title", default="", help="Optional Word title override (defaults to spec project_name)")
    ap.add_argument("--org", default="", help="Optional compiling organization name for Word cover")
    ap.add_argument("--industry", default="pumped_storage_power", help="Industry profile for live redline/card filtering")
    ap.add_argument("--no-craft-cards", action="store_true", help="Skip cached craft_cards completely (pure live rag-go retrieval)")
    args = ap.parse_args()

    spec = json.loads(Path(args.spec).read_text(encoding="utf-8"))
    run_dir = Path(spec["run_dir"])
    run_dir.mkdir(parents=True, exist_ok=True)
    tables = _load_tables(spec.get("tables_md", ""))
    table_facts = json.loads(Path(spec["table_facts"]).read_text(encoding="utf-8")) if spec.get("table_facts") else {}
    base_url, api_key, model = base_runner.load_provider(Path(args.config_dir))
    as_of_date = spec["as_of_date"]
    lib_override = [x.strip() for x in args.libraries.split(",") if x.strip()] or spec.get("selected_libraries")
    active_libs = base_runner.fetch_controlled_libraries(args.rag_url, lib_override)
    vc_brief = _load_version_conflicts_brief(spec)
    sf_brief = _load_shared_facts_brief(spec)
    ind_rules_brief = format_industry_rules_brief(args.industry)
    if args.no_craft_cards or (spec.get("blind_no_exemplar") and not spec.get("force_craft_cards")):
        craft_cards: List[Dict[str, Any]] = []
        print("[CRAFT_CARDS_SKIPPED] strict blind or --no-craft-cards active (pure live rag-go)", flush=True)
    else:
        raw_cards = _load_craft_cards_index()
        craft_cards, dropped_cc = filter_craft_cards_live(raw_cards, args.rag_url, as_of_date, args.industry)
        if dropped_cc:
            print(f"[CRAFT_CARDS_LIVE_DROPPED] {json.dumps(dropped_cc, ensure_ascii=False)}", flush=True)
    print(f"[V13] model={model} sections={len(spec['sections'])} libs={active_libs} craft_cards={len(craft_cards)} industry={args.industry}", flush=True)

    sys_p = (
        "你是中国水电十四局经验丰富的总工，编写专项施工方案的一个小节。\n"
        "请只输出一个合法 JSON 对象（不要 markdown 外框说明），固定两个字段：\n"
        "{\n"
        '  "body_markdown": "干净、直白、平实的施工方案正文（Markdown）",\n'
        '  "issues": [{"location": "节号或表名", "severity": "严重|重要|一般", "summary": "问题描述", "source_ref": "原件或台账", "action": "闭环建议"}]\n'
        "}\n"
        "写作规则（正向，简洁）：\n"
        "1. body_markdown 采用正式工程报审公文语体（遵循 GB/T 1.1—2020 附录 C 与 ASD-STE100 原则）：主谓宾完整、一词一义、克制平实、主动语态，自然工程短中句（20～45 字为主）；**严禁口语简称（如“本节管”“各按各的”“卡死”“搞定”）、喊口号式碎句或未说完的断句**，少用“进行/开展/实施/予以”等虚动词。\n"
        "2. 能愿动词纪律（GB/T 1.1—2020 附录 C）：工艺动作直接用动词步骤陈述（“复核标高→支设模具→浇筑振捣”）；一般技术要求用“应 / 不应”，推荐做法用“宜 / 不宜”，允许做法用“可”；“严禁 / 不得 / 禁止 / 必须”仅用于强制性条文和安全红线（每万字 ≤18 次，禁止通篇刷屏）。\n"
        "3. 现场实干工艺契约（建办质〔2021〕48 号 + QuASAR 表文正交 + arXiv:2611.11348 精简 SOP 原则）：第四章只写给施工班组照着干活的 5 要素——**技术参数、工艺流程、施工方法、操作手艺、关键实测检查点**；**轻重按风险与复杂度自然分配**：常规辅助工序（测量放线、准备、墙背回填、清理等）直接用简洁 3～6 条写清料源、厚度、控制值和检测项即可；危大与核心工序（脚手架/支模、吊装工况、主体结构、各型设备安装、安全监测）把操作手艺、工具、实测限差和防通病细节写实。\n"
        "   - **老总工紧实排版（禁拆碎四级标题）**：普通单一工序 `### X.X.X` 小节**直接用 `（1）…（2）…` 或 `1）…2）…` 顺序短条写完，每条 1～3 句，严禁把“准备/敷设/连接/保护/验收”等常规词逐词拆成 `####` 四级小标题**；仅含多个独立设备或子系统的大型综合节才允许设少量 `####`；放哪个工地都一样的教科书常识点到为止，不凑篇幅。\n"
        "   - **硬参数直引规范原文（禁止空话打太极）**：凡图纸未明确、但「实时规范检索原文」已给出可操作施工数值（允许偏差、倾角、烘干温度、点焊/咬边限值、试压系数/稳压时间、拆架顺序/风级、检测频率等），**直接写实该数值并标注现行标准号**（禁止泛写“按设计要求”“按规范规定”“满足产品说明”）；仅当图纸和本次规范原文**都未给出**的项目定制参数（如未附管道材质、阀门型号、孔底标高）才写“待设计确认”并写入 `issues`。\n"
        "   - **标准适用范围核对（严禁跨专业/跨地质硬套）**：引用前必核检索头中的完整规范书名、行业归口及适用提示；凡与本项目地区地质、工程类别或工艺介质明显不符的专门规范（如特殊土质/气候、非本工程专业系统），**严禁写入正文或参数表**，宁可在 `issues` 注明缺对口规范依据并保留“待设计确认”。\n"
        "   - **流程框图按需**：仅总体施工程序或跨多专业长主线画 1 张 ` ```text ` 流程图；普通子工序直接用 `（1）…（2）…` 或 `1）…2）…` 顺序步骤，**禁止为小动作反复画碎框图**。\n"
        "   - **表格只为真多维查数（表文零复读）**：仅在允许偏差矩阵、吊车臂长×半径载荷表、监测频率/阈值表、多字段清单确有多维对照价值时才排表（表题 `**表X.X-N 名称**`，池顶减池底=池深）；**严禁把普通一句动作拆成“控制项目｜控制要求”凑数表，严禁表里写了正文再复读一遍**。\n"
        "   - **跨章剥离管理八股**：三检制、报监理验收签认、特种作业持证台账、三级安全教育、资料归档等属于第 5/6/7 章的内容，**严禁在第四章各小节反复复读**（仅在不可逆的转序卡点带半句“验收合格后转序”）。\n"
        "4. 所有待核实事项、源表异常、废止标准替换明细、计算书冲突与免责说明，全部放进 issues 数组；body_markdown 保持干净克制，严禁反复复读免责套话（不要每节写“以……为准”“待开工前复核”）；禁用“确保万无一失”“切实做好”“严格把关”“全面落实”“形成闭环”“有效保障”等空话，禁用“〔待核实〕”“实时检索”“摘录中”“硬清单”等 AI 工作流词。\n"
        "5. 给定 Excel 锚点 {{TABLE:<id>}} 在对应位置原样独占一行插入，严禁手抄或改动表格数值；若有源表异常，只把异常说明写进 issues。\n"
        "6. Claim-Locked 实体、PatchBoard 参数锁与界区铁律：严格按「跨小节共享事实锁」中的 `parameters`、界区矩阵与分站设备台账引用环境类别、混凝土标号/抗渗等级、保护层厚度、马凳筋间距、脚手架体系、安全电压、站别、设备规格数量和责任主体，**严禁跨站合并、严禁把不同名称设备凑总数、严禁把 `待核` 改为确定台数、严禁同一章内防水与满水先后自相矛盾**；业主负责项若涉及工序衔接，必须写明“由业主负责施工、本标协同配合交面”，不得写成由本标承建。规范口径以写前台账与实时原文为准，严禁编造任何数字、条号或标准名称，严禁写 F3/F8/F17 等内部编号；水电及电力工程正文禁用“有限空间/受限空间”术语（相关池体/洞室通风检测按有毒有害气体监测写）；若原件计算书在 issues 中标为模型矛盾、荷载偏低或缺少验算，结论列不得写“满足”，改写“待复核”；跨项目风格范本仅学习语气与颗粒度，严禁抄入任何示例名称或数字。"
    )

    def _run_one(sec: Dict[str, Any]) -> Dict[str, Any]:
        sid = sec["id"]
        raw_p = run_dir / f"{sid}_raw.json"
        formal_p = run_dir / f"{sid}_formal.md"
        review_p = run_dir / f"{sid}_review.md"
        if args.resume and raw_p.is_file() and formal_p.is_file() and formal_p.stat().st_size > 100:
            parsed = json.loads(raw_p.read_text(encoding="utf-8"))
            final_formal = formal_p.read_text(encoding="utf-8")
            if not review_p.is_file():
                review_p.write_text(
                    _inject_word_bubble_comments(final_formal, parsed.get("issues") or [])
                    + _render_issues_table(parsed.get("issues") or []),
                    encoding="utf-8",
                )
            lint_cur = prose_lint.lint_text(final_formal, max_sentence_len=75)
            return {
                "section": sid,
                "resumed": True,
                "issues_count": len(parsed.get("issues") or []),
                "lint_after": {k: lint_cur[k] for k in ("chars", "avg_sentence_len", "long_75_count", "long_75_ratio_pct", "hedge_count", "prohib_per_10k", "paren_per_10k", "jargon_hits", "internal_file_ids", "double_punct_count", "coord_spam_count")},
            }

        excerpts_txt = "\n\n".join(
            f"#### 原件：{Path(ex['path']).name}\n"
            f"{base_runner.slice_source_excerpt(Path(ex['path']), ex.get('keywords', []), ex.get('max_chars', 3500), int(ex.get('full_if_under', 0)))}"
            for ex in sec.get("sources", [])
        )
        excerpts_budget = max(9000, sum(int(ex.get("max_chars", 3500)) for ex in sec.get("sources", [])) + 1200)
        rag_txt, r_codes = base_runner.format_rag_snippets(
            sec.get("rag_queries", []), args.rag_url, as_of_date, active_libs
        )
        pre_codes = sorted(
            set(r_codes)
            | {m.group(0) for m in base_runner.STD_CODE_RE.finditer(excerpts_txt)}
            | {m.group(0) for m in base_runner.STD_CODE_RE.finditer(" ".join(sec.get("must_cover", [])))}
        )
        pre_ledger = base_runner.rag_check_batch(args.rag_url, pre_codes, as_of_date) if pre_codes else {}
        pre_ledger_txt = base_runner.format_rag_ledger(pre_ledger)
        tbl_txt = base_runner.format_table_brief(table_facts, sec.get("table_ids", []))
        mc_txt = "\n".join(f"- {x}" for x in sec.get("must_cover", []))
        exemplar_txt = _load_exemplar_text(sec)
        craft_q = " ".join([sec.get("heading", ""), sec.get("instruction", "")] + list(sec.get("must_cover", [])))
        craft_txt = match_craft_cards_brief(craft_q, craft_cards)

        user_p = (
            f"项目：{spec['project_name']}｜报审基准日：{as_of_date}\n"
            f"本节标题：**{sec['heading']}**\n"
            f"本节重点：{sec['instruction']}\n\n"
            f"## 锁定源表锚点与源表异常\n{tbl_txt}\n\n"
            f"## 跨小节共享事实锁（全章唯一口径，防并发小节自相矛盾）\n{sf_brief}\n\n"
            f"## 新旧图覆盖与未附引用文档\n{vc_brief}\n\n"
            f"## 跨项目脱敏风格范本（严禁抄入任何示例名称/数字）\n{exemplar_txt}\n\n"
            f"## 经核验标准工艺卡（仅现行有效规范原文，引用前仍须核对本项目适用范围）\n{craft_txt}\n\n"
            f"## 一手原件内容\n{excerpts_txt[:excerpts_budget]}\n\n"
            f"## 写前规范台账（现行/替代唯一口径）\n{pre_ledger_txt[:4000]}\n\n"
            f"## 行业禁用规范与术语红线（源自规则真源，严禁违反）\n{ind_rules_brief}\n\n"
            f"## 实时规范检索原文\n{rag_txt[:8000]}\n\n"
            f"## 必含要点\n{mc_txt}\n"
        )

        parsed: Optional[Dict[str, Any]] = None
        usage: Dict[str, Any] = {}
        last_err: Optional[Exception] = None
        for attempt in range(2):
            try:
                raw, usage = base_runner.call_llm(
                    base_url, api_key, model, sys_p, user_p, max_tokens=32768, temperature=0.2, timeout=300, json_mode=True
                )
                parsed = _extract_json(raw)
                break
            except Exception as exc:
                last_err = exc
                print(f"[RETRY] {sid} attempt={attempt+1} err={exc}", flush=True)
        if parsed is None:
            raise RuntimeError(f"Section {sid} failed after retries: {last_err}")

        body = _normalize_heading_level(parsed["body_markdown"], sec["heading"])
        body_clean = _strip_inline_residual_markers(_strip_titleblock_table_rows(_inject_tables(body, tables)))
        issues = parsed["issues"]

        lint_before = prose_lint.lint_text(body_clean, max_sentence_len=75)
        surg = _surgical_shorten(body_clean, lint_before["long_sentences_sample"], base_url, api_key, model)
        final_formal = _normalize_punctuation(surg["text"]).strip() + "\n"
        lint_after = prose_lint.lint_text(final_formal, max_sentence_len=75)

        review_md = _inject_word_bubble_comments(final_formal, issues) + _render_issues_table(issues)
        raw_p.write_text(json.dumps(parsed, ensure_ascii=False, indent=2), encoding="utf-8")
        formal_p.write_text(final_formal, encoding="utf-8")
        review_p.write_text(review_md, encoding="utf-8")

        return {
            "section": sid,
            "prompt_tokens": usage.get("prompt_tokens"),
            "completion_tokens": usage.get("completion_tokens"),
            "elapsed_s": usage.get("elapsed_s"),
            "issues_count": len(issues),
            "surgical_edits": {"attempted": surg["attempted"], "accepted": surg["accepted"], "rejected": surg["rejected"]},
            "lint_before": {k: lint_before[k] for k in ("chars", "avg_sentence_len", "long_75_count", "long_75_ratio_pct", "hedge_count", "prohib_per_10k", "paren_per_10k", "jargon_hits", "internal_file_ids", "double_punct_count", "coord_spam_count")},
            "lint_after": {k: lint_after[k] for k in ("chars", "avg_sentence_len", "long_75_count", "long_75_ratio_pct", "hedge_count", "prohib_per_10k", "paren_per_10k", "jargon_hits", "internal_file_ids", "double_punct_count", "coord_spam_count")},
        }

    t0 = time.time()
    results: List[Dict[str, Any]] = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, min(args.concurrency, len(spec["sections"])))) as ex:
        futs = [ex.submit(_run_one, s) for s in spec["sections"]]
        for f in concurrent.futures.as_completed(futs):
            rec = f.result()
            results.append(rec)
            print(json.dumps(rec, ensure_ascii=False), flush=True)

    results_by_id = {r["section"]: r for r in results}
    summary: Dict[str, Any] = {
        "wall_elapsed_s": round(time.time() - t0, 2),
        "model": model,
        "sections_count": len(results),
        "total_prompt_tokens": sum(int(r.get("prompt_tokens") or 0) for r in results),
        "total_completion_tokens": sum(int(r.get("completion_tokens") or 0) for r in results),
        "sections": results,
    }

    do_assemble = args.assemble or args.export_docx
    if do_assemble:
        summary["assembled"] = _run_assemble_and_gates(spec, run_dir, results_by_id, args.rag_url, as_of_date)
        print("[ASSEMBLED]", json.dumps(summary["assembled"], ensure_ascii=False), flush=True)

    if args.export_docx:
        title = args.title.strip() or spec["project_name"]
        summary["docx"] = _export_dual_docx(run_dir, title, as_of_date, args.org.strip())
        print("[DOCX]", json.dumps(summary["docx"], ensure_ascii=False), flush=True)

    (run_dir / "v13_summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
