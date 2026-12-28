#!/usr/bin/env python3
"""V13 Dual-Channel Chapter-4 Prototype Runner (Clean Formal Prose + Structured Audit View).

Implements the 4 proven architectural fixes:
  1. Single-call structured JSON output:
       - `body_markdown`: pure GB/T 1.1 / ASD-STE100-style human prose (no hedging
         brackets, no inline disclaimers, no AI workflow words, tables for lists >= 4).
       - `issues`: structured list [{location, severity, summary, source_ref, action}].
  2. Deterministic dual rendering:
       - `<id>_formal.md` (clean human-facing text + verbatim {{TABLE:<id>}})
       - `<id>_review.md` (clean text + structured 待核与源件异常清单表)
  3. Deterministic G10 prose lint (`prose_lint.py`).
  4. Surgical single-sentence split/tighten pass ONLY on flagged long sentences,
     guarded by `check_numeric_conservation` (rejects any edit altering a number/code).
"""

from __future__ import annotations

import argparse
import concurrent.futures
import json
import re
import sys
import time
from pathlib import Path
from typing import Any, Dict, List

SCRIPT_DIR = Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import prose_lint  # noqa: E402
import run_ch4_v11_ab as base_runner  # noqa: E402

BLOCK_RE = re.compile(
    r"<!--BLOCK_START:([A-Za-z0-9_-]+)-->\s*\n(.*?)\n<!--BLOCK_END:\1-->",
    re.DOTALL,
)
ANCHOR_RE = re.compile(r"\{\{TABLE:([A-Za-z0-9_-]+)\}\}")
JSON_FENCE_RE = re.compile(r"```(?:json)?\s*(\{.*\})\s*```", re.DOTALL)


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


def _render_issues_table(issues: List[Dict[str, Any]]) -> str:
    if not issues:
        return "\n\n### 附：本节待核与源件异常清单\n\n（本节无待核项）\n"
    rows = [
        "",
        "",
        "### 附：本节待核与源件异常清单（审稿版专有，正式报审版已剥离）",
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
    for sent in long_sents[:12]:
        if sent not in cur:
            continue
        user_p = f"原长句：\n{sent}"
        try:
            rewritten, _ = base_runner.call_llm(
                base_url, api_key, model, sys_p, user_p, max_tokens=2048, temperature=0.1, timeout=60
            )
        except Exception as e:
            rejected += 1
            edits.append({"status": "error", "reason": str(e), "before": sent[:80]})
            continue
        rew = re.sub(r"\s*\n+\s*", "", rewritten.strip()).strip('"').strip("“”")
        cons = prose_lint.check_numeric_conservation(sent, rew)
        if cons["ok"] and len(rew) <= int(len(sent) * 1.25):
            cur = cur.replace(sent, rew, 1)
            accepted += 1
            edits.append({"status": "accepted", "before": sent, "after": rew})
        else:
            rejected += 1
            edits.append({"status": "rejected_conservation", "check": cons, "before": sent[:80], "after": rew[:80]})
    return {
        "text": cur,
        "attempted": accepted + rejected,
        "accepted": accepted,
        "rejected": rejected,
        "edits": edits,
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="Run V13 dual-channel prose prototype.")
    ap.add_argument("--spec", required=True)
    ap.add_argument("--config-dir", default="/home/user10/v2-deploy/quickagent-web/isolated/config")
    ap.add_argument("--rag-url", default="http://127.0.0.1:8082")
    ap.add_argument("--concurrency", type=int, default=3)
    args = ap.parse_args()

    spec = json.loads(Path(args.spec).read_text(encoding="utf-8"))
    run_dir = Path(spec["run_dir"])
    run_dir.mkdir(parents=True, exist_ok=True)
    tables = _load_tables(spec.get("tables_md", ""))
    table_facts = json.loads(Path(spec["table_facts"]).read_text(encoding="utf-8")) if spec.get("table_facts") else {}
    base_url, api_key, model = base_runner.load_provider(Path(args.config_dir))
    as_of_date = spec["as_of_date"]

    sys_p = (
        "你是中国水电十四局经验丰富的总工，编写专项施工方案的一个小节。\n"
        "请只输出一个合法 JSON 对象（不要 markdown 外框说明），固定两个字段：\n"
        "{\n"
        '  "body_markdown": "干净、直白、平实的施工方案正文（Markdown）",\n'
        '  "issues": [{"location": "节号或表名", "severity": "严重|重要|一般", "summary": "问题描述", "source_ref": "原件或台账", "action": "闭环建议"}]\n'
        "}\n"
        "写作规则（正向，简洁）：\n"
        "1. body_markdown 只写现场怎么干活和已确认的技术规定；平均每句 25～45 字，一句只说一件事，用自然连贯的工程短中句（避免碎成电报体），主动语态，先结论后细节。\n"
        "2. 坐标点 ≥4 个、构件规格 ≥4 项或规范对比 ≥3 项时，一律排成 Markdown 表格（过滤掉图签/图号/图框等非现场设施文字），正文只用 2～3 句按精确坐标分区概括方位（中北/北/东/西/南不可混写）。\n"
        "3. 所有待核实事项、源表异常、废止标准替换明细、计算书冲突与免责说明，全部放进 issues 数组，body_markdown 保持干净顺畅（仅可出现短句提示如“具体参数以设计确认单为准”）。\n"
        "4. 给定 Excel 锚点 {{TABLE:<id>}} 在对应位置原样独占一行插入。\n"
        "5. 规范口径以写前台账与实时原文为准，严禁编造任何数字、条号或标准名称。"
    )

    def _run_one(sec: Dict[str, Any]) -> Dict[str, Any]:
        sid = sec["id"]
        excerpts_txt = "\n\n".join(
            f"#### 原件：{Path(ex['path']).name}\n"
            f"{base_runner.slice_source_excerpt(Path(ex['path']), ex.get('keywords', []), ex.get('max_chars', 3500), int(ex.get('full_if_under', 0)))}"
            for ex in sec.get("sources", [])
        )
        excerpts_budget = max(9000, sum(int(ex.get("max_chars", 3500)) for ex in sec.get("sources", [])) + 1200)
        rag_txt, r_codes = base_runner.format_rag_snippets(sec.get("rag_queries", []), args.rag_url, as_of_date)
        pre_codes = sorted(
            set(r_codes)
            | {m.group(0) for m in base_runner.STD_CODE_RE.finditer(excerpts_txt)}
            | {m.group(0) for m in base_runner.STD_CODE_RE.finditer(" ".join(sec.get("must_cover", [])))}
        )
        pre_ledger = base_runner.rag_check_batch(args.rag_url, pre_codes, as_of_date) if pre_codes else {}
        pre_ledger_txt = base_runner.format_rag_ledger(pre_ledger)
        tbl_txt = base_runner.format_table_brief(table_facts, sec.get("table_ids", []))
        mc_txt = "\n".join(f"- {x}" for x in sec.get("must_cover", []))

        user_p = (
            f"项目：{spec['project_name']}｜报审基准日：{as_of_date}\n"
            f"本节标题：**{sec['heading']}**\n"
            f"本节重点：{sec['instruction']}\n\n"
            f"## 锁定源表锚点与源表异常\n{tbl_txt}\n\n"
            f"## 一手原件内容\n{excerpts_txt[:excerpts_budget]}\n\n"
            f"## 写前规范台账（现行/替代唯一口径）\n{pre_ledger_txt[:4000]}\n\n"
            f"## 实时规范检索原文\n{rag_txt[:4500]}\n\n"
            f"## 必含要点\n{mc_txt}\n"
        )
        raw, usage = base_runner.call_llm(
            base_url, api_key, model, sys_p, user_p, max_tokens=32768, temperature=0.2, timeout=300
        )
        parsed = _extract_json(raw)
        body = base_runner.ensure_section_heading(parsed["body_markdown"], sec["heading"])
        body_with_tbl = _strip_titleblock_table_rows(_inject_tables(body, tables))
        issues = parsed["issues"]

        lint_before = prose_lint.lint_text(body_with_tbl, max_sentence_len=75)
        surg = _surgical_shorten(body_with_tbl, lint_before["long_sentences_sample"], base_url, api_key, model)
        final_formal = surg["text"].strip() + "\n"
        lint_after = prose_lint.lint_text(final_formal, max_sentence_len=75)

        (run_dir / f"{sid}_raw.json").write_text(json.dumps(parsed, ensure_ascii=False, indent=2), encoding="utf-8")
        (run_dir / f"{sid}_formal.md").write_text(final_formal, encoding="utf-8")
        (run_dir / f"{sid}_review.md").write_text(final_formal + _render_issues_table(issues), encoding="utf-8")

        return {
            "section": sid,
            "prompt_tokens": usage.get("prompt_tokens"),
            "completion_tokens": usage.get("completion_tokens"),
            "elapsed_s": usage.get("elapsed_s"),
            "issues_count": len(issues),
            "surgical_edits": {"attempted": surg["attempted"], "accepted": surg["accepted"], "rejected": surg["rejected"]},
            "lint_before": {k: lint_before[k] for k in ("chars", "avg_sentence_len", "long_75_count", "long_75_ratio_pct", "hedge_count", "prohib_per_10k", "paren_per_10k", "jargon_hits", "coord_spam_count")},
            "lint_after": {k: lint_after[k] for k in ("chars", "avg_sentence_len", "long_75_count", "long_75_ratio_pct", "hedge_count", "prohib_per_10k", "paren_per_10k", "jargon_hits", "coord_spam_count")},
        }

    t0 = time.time()
    results: List[Dict[str, Any]] = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, min(args.concurrency, len(spec["sections"])))) as ex:
        futs = [ex.submit(_run_one, s) for s in spec["sections"]]
        for f in concurrent.futures.as_completed(futs):
            rec = f.result()
            results.append(rec)
            print(json.dumps(rec, ensure_ascii=False), flush=True)
    summary = {"wall_elapsed_s": round(time.time() - t0, 2), "sections": results}
    (run_dir / "v13_summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
