#!/usr/bin/env python3
"""Generic V13 Dual-Channel Multi-Chapter Orchestrator (Chief-Engineer Order: 4 -> 3 -> 1 -> 2).

Extends the proven V13 Chapter-4 dual-channel architecture (`body_markdown` clean short
human prose + structured `issues` list + `shared_facts.json` lock + `G1-G10` gates +
numeric-conserving single-sentence surgery + dual Word export) to Chapters 1, 2, and 3.

Zero project names, standard numbers, or eval keywords hardcoded. Python 3.7+ compatible.
Reuses helpers from `build_ch4_spec.py`, `run_ch4_v11_ab.py`, `run_ch4_v13_proto.py`,
`prose_lint.py`, and `ch4_assemble_and_gate.py`.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path
from typing import Any, Dict, List, Optional

SCRIPT_DIR = Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import build_ch4_spec as spec_builder  # noqa: E402
import auto_figures  # noqa: E402
import cross_audit  # noqa: E402
import plan_dag  # noqa: E402
import plan_v13_ch5_10  # noqa: E402
import prose_lint  # noqa: E402
import prose_polish  # noqa: E402
import run_ch4_v11_ab as base_runner  # noqa: E402
import run_ch4_v13_proto as v13_ch4  # noqa: E402

LEC_ROW_RE = re.compile(r"^\s*\|(.+)\|\s*$")
DATE_RE = re.compile(r"20\d{2}[-./年]\d{1,2}[-./月]\d{1,2}日?")
CH_FILES = {
    1: ("01-overview.md", "# 第一章 工程概况"),
    2: ("02-basis.md", "# 第二章 编制依据及原则"),
    3: ("03-construction-plan.md", "# 第三章 施工进度计划及主要资源配置计划"),
    4: ("04-process.md", "# 第四章 施工工艺方法"),
    **plan_v13_ch5_10.CH5_10_FILES,
}
DUAL_SYS_PROMPT = (
    "你是中国水电十四局经验丰富的项目总工，正在编制专项施工方案的一个独立小节。\n"
    "请只输出一个合法 JSON 对象（不要 markdown 外框说明），固定两个字段：\n"
    "{\n"
    '  "body_markdown": "干净、直白、平实的施工方案正文（Markdown）",\n'
    '  "issues": [{"location": "节号或表名", "severity": "严重|重要|一般", "summary": "问题描述", "source_ref": "原件或台账", "action": "闭环建议"}]\n'
    "}\n"
    "写作规则：\n"
    "1. body_markdown 采用正式工程报审公文语体（遵循 GB/T 1.1—2020 附录 C 与 ASD-STE100 原则）：主谓宾完整、一词一义、克制平实、主动语态，自然工程短中句（20～45 字为主）；**严禁口语简称（如“本节管”“各按各的”“卡死”“搞定”）、喊口号式碎句或未说完的断句**，少用“进行/开展/实施/予以”等虚动词，先结论后细节。\n"
    "2. 能愿动词纪律：一般技术要求统一用“应 / 不应”，推荐做法用“宜 / 不宜”，允许做法用“可”；“严禁 / 不得 / 禁止 / 必须”仅用于安全红线与强条底线，禁止通篇刷屏。并列参数/构件/标准/人员/设备 ≥4 项时排成 Markdown 表格，表题统一写 `**表X.X-N 名称**`，池顶减池底必须等于池深；永久工艺设备只进主要设备表，不混入施工机械表或施工材料表。\n"
    "3. 所有待核实事项、源件异常、缺件、过期标准替换、计算书冲突与免责说明，全部放进 issues 数组（每条 summary 简洁 ≤80 字，最多列最核心 12 条）；body_markdown 保持干净克制，严禁反复复读免责套话（不要每节写“以……为准”或“待开工前复核”）；禁用“确保万无一失”“切实做好”“严格把关”“全面落实”“形成闭环”“有效保障”等空话，禁用“〔待核实〕”“实时检索”“摘录中”“硬清单”“F3/F8/F17”等内部编号或 AI 黑话。\n"
    "4. Claim-Locked 实体、PatchBoard 参数锁与界区铁律：严格按「跨小节共享事实锁」中的 `parameters`、`schedule_lock`、界区矩阵与分站设备台账引用环境类别、混凝土标号/抗渗等级、保护层厚度、马凳筋间距、脚手架体系、安全电压、工期起止日、设备型号台数、标高尺寸与责任主体；**严禁跨站合并或把不同名称设备凑总数，严禁把 `待核` 改为确定台数，严禁在进度真源缺失时编造起止日期/流水步距/模板周转节拍/关键线路**；业主负责项须写明“由业主负责施工、本标协同配合交面”，不得自相矛盾；遇冲突项统一采用 chosen 口径（unresolved 项保留“待设计确认”占位并记入 issues），无实据处绝不编造数字、姓名、证书号或标准号。\n"
    "5. 标准适用范围核对：引用规范前必核检索头中的完整规范书名、行业归口及适用提示；凡与本项目地区地质、工程类别或工艺介质明显不符的专门规范，严禁写入正文或参数表。\n"
    "6. 水电及电力工程正文禁用“有限空间/受限空间”术语（相关池体/洞室通风检测按有毒有害气体监测写）；严禁写“由建设单位组织危大验收”（须由施工总承包单位组织）；区分局部照明安全电压（≤36V/24V）与动力（380V/220V）；严禁对危废/有害物掩埋填埋或使用卤代烷灭火器。"
)


def _extract_ch_digest(md_path: Path, max_chars: int = 4500) -> str:
    """Compact digest of an already-written chapter: headings + compact tables/key paragraphs."""
    if not md_path.is_file():
        return "（前序章节尚未生成）"
    txt = md_path.read_text(encoding="utf-8", errors="ignore")
    out: List[str] = []
    used = 0
    in_table = False
    tbl_rows = 0
    for raw in txt.splitlines():
        s = raw.strip()
        if not s:
            in_table = False
            tbl_rows = 0
            continue
        if s.startswith("#"):
            line = s
            in_table = False
            tbl_rows = 0
        elif s.startswith("|"):
            in_table = True
            tbl_rows += 1
            if tbl_rows > 12:
                continue
            line = s[:140]
        elif not in_table and any(k in s for k in ("表", "工期", "开始", "完成", "规模", "高程", "标高", "数量", "台", "人", "设备", "材料", "功率", "电压", "水泵", "吊车", "锚杆", "爆破", "混凝土", "钢")):
            line = s[:160]
        else:
            continue
        if used + len(line) + 1 > max_chars:
            break
        out.append(line)
        used += len(line) + 1
    return "\n".join(out) or txt[:max_chars]


def _pick_sources_by_planner(
    chapter_no: int,
    chapter_title: str,
    title: str,
    as_of_date: str,
    file_prompt_rows: List[Dict[str, Any]],
    file_map: Dict[str, Dict[str, Any]],
    shared_facts_brief: str,
    prev_digest: str,
    section_blueprint: List[Dict[str, Any]],
    base_url: str,
    api_key: str,
    model: str,
) -> List[Dict[str, Any]]:
    """Ask the LLM once per chapter to map exact `file_id`s, `keywords`, and `rag_queries` onto the chapter's sections."""
    sec_skeleton = [
        {"id": s["id"], "heading": s["heading"], "instruction": s["instruction"]}
        for s in section_blueprint
    ]
    sys_p = (
        f"你是中国水电十四局总工兼资料匹配器。请为《{chapter_title}》的每个小节从给定 `files` 中挑选最相关的 1～4 个原件 `file_id`、"
        "具体搜索关键词与 1～3 条现行规范检索词。\n"
        "只输出一个合法 JSON 对象：\n"
        '{"sections": [{"id": "原样抄入给定id", "sources": [{"file_id": "F1", "keywords": ["词1","词2"], "max_chars": 3800}], "rag_queries": ["短检索词"], "must_cover": ["3～5条本项目必写要点"]}]}\n'
        "铁律：\n"
        "1. `id` 必须与输入小节 1:1 对应，不得增删或改名。\n"
        "2. `file_id` 必须严格来自输入 `files` 列表（优先选最新版、非 `superseded_by` 旧图）；**严禁把 `F1/F2` 编号写进 `must_cover`**。若为 `01-1_1-overview` 挑技术方案/工程量文件，务必把 `主要设备清单`、`设备清单`、`工程量表`、`主要工程量` 等词放入 `keywords` 并给足 `max_chars`（6000～8000）。\n"
        "3. `must_cover` 只写本项目真实存在的内容；不存在的设施/工艺（如无爆破不设炸药库）不要塞进来。"
    )
    user_p = (
        f"方案正式全称：{title}｜报审基准日：{as_of_date}\n"
        f"目标章节：{chapter_title}\n\n"
        f"## 固定小节骨架\n{json.dumps(sec_skeleton, ensure_ascii=False)}\n\n"
        f"## 跨小节共享事实锁\n{shared_facts_brief[:2500]}\n\n"
        f"## 前序章节摘要\n{prev_digest[:2500]}\n\n"
        f"## 可用文件目录（共 {len(file_prompt_rows)} 个）\n{json.dumps(file_prompt_rows, ensure_ascii=False)}\n"
    )
    obj: Optional[Dict[str, Any]] = None
    usage: Dict[str, Any] = {}
    last_err: Optional[Exception] = None
    for attempt in range(2):
        try:
            raw, usage = base_runner.call_llm(
                base_url, api_key, model, sys_p, user_p, max_tokens=24576, temperature=0.1, timeout=240, json_mode=True
            )
            obj = spec_builder._extract_json(raw)
            break
        except Exception as exc:
            last_err = exc
            print(f"[PLAN_CH{chapter_no}_RETRY] attempt={attempt+1} err={exc}", flush=True)
    if obj is None:
        raise RuntimeError(f"Planner ch{chapter_no} failed: {last_err}")
    plan_by_id = {
        str(x.get("id") or ""): x for x in (obj.get("sections") or []) if isinstance(x, dict)
    }
    print(
        f"[PLAN_CH{chapter_no}] sections={len(section_blueprint)} matched={len(plan_by_id)} "
        f"elapsed={usage.get('elapsed_s')}s",
        flush=True,
    )

    resolved: List[Dict[str, Any]] = []
    for bp in section_blueprint:
        sid = bp["id"]
        matched = plan_by_id.get(sid) or {}
        sources_out: List[Dict[str, Any]] = []
        seen_paths = set()
        for src in matched.get("sources") or []:
            fid = str(src.get("file_id") or "").strip()
            finfo = file_map.get(fid)
            if not finfo:
                continue
            kws = [str(k).strip() for k in (src.get("keywords") or []) if str(k).strip()][:12]
            max_chars = max(1200, min(8500, int(src.get("max_chars") or 3800)))
            parts = finfo["parts"]
            for p_idx, pp in enumerate(parts[:2]):
                ps = str(pp)
                if ps in seen_paths:
                    continue
                seen_paths.add(ps)
                entry: Dict[str, Any] = {
                    "path": ps,
                    "keywords": kws,
                    "max_chars": max_chars if len(parts) == 1 else max(1800, max_chars // (p_idx + 1)),
                }
                if finfo["chars"] and finfo["chars"] <= 10000 and len(parts) == 1:
                    entry["full_if_under"] = 10000
                sources_out.append(entry)
        resolved.append({
            "id": sid,
            "heading": bp["heading"],
            "instruction": bp["instruction"],
            "sources": sources_out,
            "rag_queries": [str(q).strip() for q in (matched.get("rag_queries") or []) if str(q).strip()][:3],
            "must_cover": [
                spec_builder._scrub_internal_file_ids(str(m).strip(), file_map)
                for m in (matched.get("must_cover") or [])
                if str(m).strip()
            ][:6],
        })
    return resolved


def _run_dual_section(
    sec: Dict[str, Any],
    chapter_title: str,
    title: str,
    as_of_date: str,
    shared_facts_brief: str,
    vc_brief: str,
    extra_context: str,
    active_libs: List[str],
    rag_url: str,
    base_url: str,
    api_key: str,
    model: str,
    out_dir: Path,
    resume: bool,
    extra_context_budget: int = 9000,
) -> Dict[str, Any]:
    sid = sec["id"]
    raw_p = out_dir / f"{sid}_raw.json"
    formal_p = out_dir / f"{sid}_formal.md"
    review_p = out_dir / f"{sid}_review.md"
    if resume and raw_p.is_file() and formal_p.is_file() and formal_p.stat().st_size > 80:
        parsed = json.loads(raw_p.read_text(encoding="utf-8"))
        final_formal = formal_p.read_text(encoding="utf-8")
        if not review_p.is_file():
            review_p.write_text(
                v13_ch4._inject_word_bubble_comments(final_formal, parsed.get("issues") or [])
                + v13_ch4._render_issues_table(parsed.get("issues") or []),
                encoding="utf-8",
            )
        lint_cur = prose_lint.lint_text(final_formal, max_sentence_len=75)
        return {
            "section": sid,
            "resumed": True,
            "issues_count": len(parsed.get("issues") or []),
            "lint_after": lint_cur,
        }

    excerpts_txt = "\n\n".join(
        f"#### 原件：{Path(ex['path']).name}\n"
        f"{base_runner.slice_source_excerpt(Path(ex['path']), ex.get('keywords', []), ex.get('max_chars', 3500), int(ex.get('full_if_under', 0)))}"
        for ex in sec.get("sources", [])
    )
    excerpts_budget = max(9000, sum(int(ex.get("max_chars", 3500)) for ex in sec.get("sources", [])) + 1500)
    rag_txt, r_codes = base_runner.format_rag_snippets(
        sec.get("rag_queries", []), rag_url, as_of_date, active_libs
    )
    pre_codes = sorted(
        set(r_codes)
        | {m.group(0) for m in base_runner.STD_CODE_RE.finditer(excerpts_txt)}
        | {m.group(0) for m in base_runner.STD_CODE_RE.finditer(" ".join(sec.get("must_cover", [])))}
        | {m.group(0) for m in base_runner.STD_CODE_RE.finditer(extra_context)}
    )
    pre_ledger = {}
    if pre_codes:
        try:
            pre_ledger = base_runner.rag_check_batch(rag_url, pre_codes[:60], as_of_date)
        except Exception as exc:
            print(f"[WARN] {sid} check-batch failed: {exc}", flush=True)
    pre_ledger_txt = base_runner.format_rag_ledger(pre_ledger)
    mc_txt = "\n".join(f"- {x}" for x in sec.get("must_cover", []))

    user_p = (
        f"项目：{title}｜报审基准日：{as_of_date}\n"
        f"所属章节：{chapter_title}｜本节标题：**{sec['heading']}**\n"
        f"本节重点：{sec['instruction']}\n\n"
        f"## 跨小节共享事实锁（全书唯一口径）\n{shared_facts_brief}\n\n"
        f"## 前序锁定与专项核验输入\n{extra_context[:extra_context_budget]}\n\n"
        f"## 新旧图覆盖与未附引用文档\n{vc_brief}\n\n"
        f"## 一手原件内容\n{excerpts_txt[:excerpts_budget]}\n\n"
        f"## 写前规范台账（现行/替代唯一口径）\n{pre_ledger_txt[:4500]}\n\n"
        f"## 实时规范检索原文\n{rag_txt[:4000]}\n\n"
        f"## 本节必含要点\n{mc_txt}\n"
    )

    parsed: Optional[Dict[str, Any]] = None
    usage: Dict[str, Any] = {}
    last_err: Optional[Exception] = None
    for attempt in range(2):
        try:
            raw, usage = base_runner.call_llm(
                base_url, api_key, model, DUAL_SYS_PROMPT, user_p,
                max_tokens=32768, temperature=0.2, timeout=300, json_mode=True,
            )
            parsed = v13_ch4._extract_json(raw)
            break
        except Exception as exc:
            last_err = exc
            print(f"[RETRY] {sid} attempt={attempt+1} finish={usage.get('finish_reason')} tok={usage.get('completion_tokens')} err={exc}", flush=True)
    if parsed is None:
        raise RuntimeError(f"Section {sid} failed: {last_err}")

    body = v13_ch4._normalize_heading_level(parsed["body_markdown"], sec["heading"])
    body_clean = v13_ch4._strip_inline_residual_markers(v13_ch4._strip_titleblock_table_rows(body))
    issues = parsed["issues"]

    lint_before = prose_lint.lint_text(body_clean, max_sentence_len=75)
    surg = v13_ch4._surgical_shorten(body_clean, lint_before["long_sentences_sample"], base_url, api_key, model)
    final_formal = v13_ch4._normalize_punctuation(surg["text"]).strip() + "\n"
    lint_after = prose_lint.lint_text(final_formal, max_sentence_len=75)

    review_md = v13_ch4._inject_word_bubble_comments(final_formal, issues) + v13_ch4._render_issues_table(issues)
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
        "lint_after": {k: lint_after[k] for k in ("chars", "avg_sentence_len", "long_75_count", "long_75_ratio_pct", "hedge_count", "jargon_hits", "internal_file_ids", "double_punct_count", "coord_spam_count")},
    }


def _audit_lec_table(md_text: str) -> Dict[str, Any]:
    """Deterministically verify D = L * E * C, D < 160, and risk-grade bands (handles `0.5×6×15=45`)."""
    return prose_polish.audit_lec_table(md_text)


def _load_project_profile(run_dir: Path, contract: Dict[str, Any]) -> Dict[str, Any]:
    pp = run_dir / "project_profile.json"
    if pp.is_file():
        try:
            raw = json.loads(pp.read_text(encoding="utf-8"))
            return plan_dag.normalize_feature_profile(raw, contract)
        except Exception:
            pass
    return plan_dag.normalize_feature_profile({}, contract)


def _load_outline_plan(run_dir: Path) -> Optional[Dict[str, Any]]:
    op = run_dir / "outline_plan.json"
    if op.is_file():
        try:
            return json.loads(op.read_text(encoding="utf-8"))
        except Exception:
            pass
    return None


def _assemble_chapter(
    ch_no: int,
    sections: List[Dict[str, Any]],
    ch_out_dir: Path,
    run_dir: Path,
    rag_url: str,
    as_of_date: str,
) -> Dict[str, Any]:
    fname, h1 = CH_FILES[ch_no]
    formal_parts = [h1]
    review_parts = [h1]
    issues_total = 0
    for sec in sections:
        sid = sec["id"]
        fp = ch_out_dir / f"{sid}_formal.md"
        rp = ch_out_dir / f"{sid}_review.md"
        raw_p = ch_out_dir / f"{sid}_raw.json"
        if fp.is_file():
            formal_parts.append(fp.read_text(encoding="utf-8").strip())
        if rp.is_file():
            review_parts.append(rp.read_text(encoding="utf-8").strip())
        if raw_p.is_file():
            issues_total += len(json.loads(raw_p.read_text(encoding="utf-8")).get("issues") or [])

    formal_text, bp_formal = prose_polish.dedup_boilerplate_sentences(
        v13_ch4._normalize_punctuation("\n\n".join(formal_parts)) + "\n", min_repeats=3, max_keep=1
    )
    review_text, bp_review = prose_polish.dedup_boilerplate_sentences(
        v13_ch4._normalize_punctuation("\n\n".join(review_parts)) + "\n", min_repeats=3, max_keep=1
    )
    sched_edits: List[Dict[str, Any]] = []
    if ch_no == 3:
        formal_text, sched_edits = prose_polish.reconcile_schedule_durations(formal_text, inclusive=True)
        review_text, _ = prose_polish.reconcile_schedule_durations(review_text, inclusive=True)
        if sched_edits:
            print(f"[CH3_SCHED_RECONCILE] edits={len(sched_edits)}", flush=True)
    if bp_formal["removed_sentences"] or bp_formal["removed_trailing_clauses"]:
        print(f"[CH{ch_no}_POLISH] formal_bp={bp_formal} review_bp={bp_review}", flush=True)

    ch_dir = run_dir / "chapters"
    chr_dir = run_dir / "chapters_review"
    ch_dir.mkdir(parents=True, exist_ok=True)
    chr_dir.mkdir(parents=True, exist_ok=True)
    fp_all = ch_dir / fname
    rp_all = chr_dir / fname
    fp_all.write_text(formal_text, encoding="utf-8")
    rp_all.write_text(review_text, encoding="utf-8")

    cited_codes = sorted({m.group(0) for m in base_runner.STD_CODE_RE.finditer(formal_text)})
    ledger: Dict[str, Any] = {}
    if cited_codes:
        try:
            ledger = base_runner.rag_check_batch(rag_url, cited_codes[:80], as_of_date)
        except Exception as exc:
            print(f"[WARN] ch{ch_no} check-batch failed: {exc}", flush=True)
    if ledger and ch_no != 9:
        # Never auto-rewrite verbatim mandatory clause text inside Ch9 (old inner refs use formal parenthetical notes)
        formal_up, up_f = prose_polish.replace_superseded_standards(formal_text, ledger)
        if up_f:
            review_up, _ = prose_polish.replace_superseded_standards(review_text, ledger)
            formal_text, review_text = formal_up, review_up
            fp_all.write_text(formal_text, encoding="utf-8")
            rp_all.write_text(review_text, encoding="utf-8")
            print(f"[CH{ch_no}_STD_UPGRADE] {up_f}", flush=True)
    ledger_p = ch_out_dir / "rag_ledger.json"
    ledger_p.write_text(json.dumps(ledger, ensure_ascii=False, indent=2), encoding="utf-8")

    gate_p = ch_out_dir / "gate_report.json"
    cmd_g = [
        sys.executable, str(SCRIPT_DIR / "ch4_assemble_and_gate.py"),
        "--single-file", str(fp_all),
        "--out-report", str(gate_p),
    ]
    if cited_codes and ledger:
        cmd_g += ["--rag-ledger", str(ledger_p)]
    subprocess.run(cmd_g, check=False)
    gate_rep = json.loads(gate_p.read_text(encoding="utf-8")) if gate_p.is_file() else {}

    lint_rep = prose_lint.lint_text(formal_text, max_sentence_len=75)
    (ch_out_dir / "lint_report.json").write_text(json.dumps(lint_rep, ensure_ascii=False, indent=2), encoding="utf-8")

    summary: Dict[str, Any] = {
        "chapter": ch_no,
        "formal_md": str(fp_all),
        "review_md": str(rp_all),
        "issues_total": issues_total,
        "cited_codes_count": len(cited_codes),
        "gate_g1_g9": {
            "ok": gate_rep.get("ok"),
            "hard_fail_count": gate_rep.get("hard_fail_count"),
            "gates_triggered": sorted({f["gate"] for f in gate_rep.get("findings") or []}),
        },
        "gate_g10": {
            "chars": lint_rep.get("chars"),
            "sentences": lint_rep.get("sentences"),
            "avg_sentence_len": lint_rep.get("avg_sentence_len"),
            "long_75_count": lint_rep.get("long_75_count"),
            "long_75_ratio_pct": lint_rep.get("long_75_ratio_pct"),
            "hedge_count": lint_rep.get("hedge_count"),
            "jargon_hits": lint_rep.get("jargon_hits"),
            "internal_file_ids": lint_rep.get("internal_file_ids"),
            "double_punct_count": lint_rep.get("double_punct_count"),
            "coord_spam_count": lint_rep.get("coord_spam_count"),
        },
    }
    if ch_no == 1:
        lec = _audit_lec_table(formal_text)
        (ch_out_dir / "lec_audit.json").write_text(json.dumps(lec, ensure_ascii=False, indent=2), encoding="utf-8")
        summary["lec_audit"] = lec
        bad_ph = [tok for tok in ("本部位工程概况", "本部位概况", "<本部位>") if tok in formal_text]
        summary["placeholder_headings"] = bad_ph
    return summary


def _run_chapter2_basis(
    title: str,
    as_of_date: str,
    catalog: Dict[str, Any],
    shared_facts_brief: str,
    vc_brief: str,
    run_dir: Path,
    rag_url: str,
    base_url: str,
    api_key: str,
    model: str,
    scan_chapters: Optional[List[int]] = None,
) -> Dict[str, Any]:
    """Generate Chapter 2 AFTER body chapters so 2.2.2 closes 100% against real cited standards."""
    ch2_dir = run_dir / "ch2"
    ch2_dir.mkdir(parents=True, exist_ok=True)
    ch_dir = run_dir / "chapters"

    # Collect EVERY standard code cited across all written body chapters
    cited_map: Dict[str, List[str]] = {}
    targets = scan_chapters or [1, 3, 4]
    for ch_no in targets:
        if ch_no == 2 or ch_no not in CH_FILES:
            continue
        p = ch_dir / CH_FILES[ch_no][0]
        if not p.is_file():
            continue
        txt = p.read_text(encoding="utf-8", errors="ignore")
        try:
            ext_resp = base_runner.rag_check_batch(rag_url, [txt], as_of_date)
            for c_raw in ext_resp.get("extracted_codes") or []:
                code = re.sub(r"\s+", " ", str(c_raw)).strip()
                norm = re.sub(r"\s+", "", code).upper()
                if not norm:
                    continue
                cited_map.setdefault(norm, [code, []])
                tag = f"第{ch_no}章"
                if tag not in cited_map[norm][1]:
                    cited_map[norm][1].append(tag)
        except Exception:
            for m in base_runner.STD_CODE_RE.finditer(txt):
                code = re.sub(r"\s+", " ", m.group(0)).strip()
                norm = re.sub(r"\s+", "", code).upper()
                cited_map.setdefault(norm, [code, []])
                tag = f"第{ch_no}章"
                if tag not in cited_map[norm][1]:
                    cited_map[norm][1].append(tag)

    raw_codes = sorted({v[0] for v in cited_map.values()})
    ledger: Dict[str, Any] = {}
    if raw_codes:
        try:
            ledger = base_runner.rag_check_batch(rag_url, raw_codes, as_of_date)
        except Exception as exc:
            print(f"[WARN] ch2 check-batch failed: {exc}", flush=True)
    (ch2_dir / "rag_ledger.json").write_text(json.dumps(ledger, ensure_ascii=False, indent=2), encoding="utf-8")

    # Classify exact active standards vs abolished vs upcoming
    abolished_norms = {
        re.sub(r"\s+", "", str(a.get("standard_code") or "")).upper(): a
        for a in (ledger.get("abolished_alerts") or [])
    }
    upcoming_list = ledger.get("upcoming_notices") or []
    active_rows: List[Dict[str, str]] = []
    seen_active = set()
    for rec in ledger.get("lifecycle_records") or []:
        if rec.get("match_kind") != "exact" or rec.get("superseded_by"):
            continue
        code = str(rec.get("standard_code") or "").strip()
        norm = re.sub(r"\s+", "", code).upper()
        if not code or norm in abolished_norms or norm in seen_active:
            continue
        status = str(rec.get("registry_norm_status") or rec.get("norm_status") or "").lower()
        if status != "active":
            continue
        seen_active.add(norm)
        active_rows.append({
            "code": code,
            "name": str(rec.get("standard_name") or "").strip(),
            "status": status or "active",
            "cited_in": ",".join((cited_map.get(norm) or ["", []])[1]) or "待核",
        })
    unmatched_codes = sorted(set(ledger.get("unmatched_codes") or []))

    # Partition real received project files from materials_catalog.json (non-superseded)
    admin_files: List[str] = []
    design_files: List[str] = []
    for f in catalog.get("files") or []:
        if f.get("superseded_by"):
            continue
        rel = str(f.get("rel") or "")
        cat = str(f.get("category") or "")
        name = Path(rel).name
        if any(k in rel or k in cat for k in ("合同", "批复", "策划", "进度", "管理", "台账", "人员", "证书")):
            admin_files.append(name[:80])
        elif any(k in rel or k in cat for k in ("设计", "图纸", "技术要求", "技联", "通知单", "计算", "CAD", "地质", "水文", "试验")):
            design_files.append(name[:80])

    # Extract 1-line Ch1 overview summary for 2.1/2.4 scope
    ch1_digest = _extract_ch_digest(ch_dir / CH_FILES[1][0], max_chars=1800)

    user_p = (
        f"项目：{title}｜报审基准日：{as_of_date}\n"
        "请编写完整的《第二章 编制依据及原则》（`body_markdown` 以 `# 第二章 编制依据及原则` 开头），严格按以下四节：\n"
        "1. `## 2.1 编制说明`（1段120～200字公文，点明工程属性、编制目的；若有即将实施换版标准，仅补1句换版衔接说明，严禁列进2.2.2现行表）。\n"
        "2. `## 2.2 编制依据`：\n"
        "   - `### 2.2.1 国家、部委和地方现行法律法规、条例及规范性文件`（按本项目行业仅列真实适用且确定存在的现行法规，不瞎编文号）。\n"
        "   - `### 2.2.2 国家和行业现行标准、规范和规程`（**必须全量收录下方 `active_standards` 中的每一条现行标准，编号与官方书名100%照录**；排成序号|标准编号|标准名称三列表格；废止项严禁入表，记入 issues；`unmatched_codes` 若需提示则记入 issues 不臆断现行有效）。\n"
        "   - `### 2.2.3 项目合同及管理批复文件`（只列下方真实已收件，不得虚构未提供批复）。\n"
        "   - `### 2.2.4 设计文件、技术要求及施工图纸`（只列下方真实已收件，**严禁另设资料对比或纠偏对照表**）。\n"
        "3. `## 2.3 编制原则`（5条精炼公文条目，每条1句）。\n"
        "4. `## 2.4 编制范围`（1～2段写明适用范围、起止边界及与后续专业接口）。\n\n"
        f"## 跨小节共享事实锁\n{shared_facts_brief[:2500]}\n\n"
        f"## 第一章概况摘要\n{ch1_digest}\n\n"
        f"## 实时台账核实 active_standards（共 {len(active_rows)} 条，须100%收录进 2.2.2）\n"
        f"{json.dumps(active_rows, ensure_ascii=False)}\n\n"
        f"## 废止预警（禁入 2.2.2，记入 issues）\n{json.dumps(list(abolished_norms.values()), ensure_ascii=False)[:1500]}\n\n"
        f"## 即将实施预警（仅在 2.1 写1句衔接说明，禁入 2.2.2）\n{json.dumps(upcoming_list, ensure_ascii=False)[:1000]}\n\n"
        f"## 未匹配标准号（记入 issues 待核）\n{json.dumps(unmatched_codes, ensure_ascii=False)}\n\n"
        f"## 已收合同及管理文件\n{json.dumps(admin_files[:35], ensure_ascii=False)}\n\n"
        f"## 已收设计文件、技术要求及施工图\n{json.dumps(design_files[:45], ensure_ascii=False)}\n\n"
        f"## 新旧图覆盖与未附引用文档\n{vc_brief}\n"
    )
    raw, usage = base_runner.call_llm(
        base_url, api_key, model, DUAL_SYS_PROMPT, user_p,
        max_tokens=24576, temperature=0.15, timeout=300, json_mode=True,
    )
    parsed = v13_ch4._extract_json(raw)
    body = v13_ch4._normalize_heading_level(parsed["body_markdown"], "# 第二章 编制依据及原则")
    # Ensure H1 exact prefix
    lines = body.splitlines()
    if lines and lines[0].lstrip().startswith("#"):
        lines[0] = "# 第二章 编制依据及原则"
        body = "\n".join(lines)
    body_clean = v13_ch4._strip_inline_residual_markers(v13_ch4._strip_titleblock_table_rows(body))
    issues = parsed["issues"]

    lint_before = prose_lint.lint_text(body_clean, max_sentence_len=75)
    surg = v13_ch4._surgical_shorten(body_clean, lint_before["long_sentences_sample"], base_url, api_key, model)
    final_formal = v13_ch4._normalize_punctuation(surg["text"]).strip() + "\n"
    review_md = v13_ch4._inject_word_bubble_comments(final_formal, issues) + v13_ch4._render_issues_table(issues)

    (ch2_dir / "ch2_raw.json").write_text(json.dumps(parsed, ensure_ascii=False, indent=2), encoding="utf-8")
    fp_all = ch_dir / CH_FILES[2][0]
    rp_all = run_dir / "chapters_review" / CH_FILES[2][0]
    rp_all.parent.mkdir(parents=True, exist_ok=True)
    fp_all.write_text(final_formal, encoding="utf-8")
    rp_all.write_text(review_md, encoding="utf-8")

    # Zero-orphan closure verification: every active_row code should appear in Ch2
    ch2_norm = re.sub(r"\s+", "", final_formal).upper()
    missing_active = [r["code"] for r in active_rows if re.sub(r"\s+", "", r["code"]).upper() not in ch2_norm]

    gate_p = ch2_dir / "gate_report.json"
    subprocess.run(
        [
            sys.executable, str(SCRIPT_DIR / "ch4_assemble_and_gate.py"),
            "--single-file", str(fp_all),
            "--rag-ledger", str(ch2_dir / "rag_ledger.json"),
            "--out-report", str(gate_p),
        ],
        check=False,
    )
    gate_rep = json.loads(gate_p.read_text(encoding="utf-8")) if gate_p.is_file() else {}
    lint_rep = prose_lint.lint_text(final_formal, max_sentence_len=75)
    (ch2_dir / "lint_report.json").write_text(json.dumps(lint_rep, ensure_ascii=False, indent=2), encoding="utf-8")

    return {
        "chapter": 2,
        "elapsed_s": usage.get("elapsed_s"),
        "formal_md": str(fp_all),
        "review_md": str(rp_all),
        "issues_total": len(issues),
        "active_standards_expected": len(active_rows),
        "missing_active_in_ch2": missing_active,
        "unmatched_codes": unmatched_codes,
        "gate_g1_g9": {
            "ok": gate_rep.get("ok"),
            "hard_fail_count": gate_rep.get("hard_fail_count"),
            "gates_triggered": sorted({f["gate"] for f in gate_rep.get("findings") or []}),
        },
        "gate_g10": {
            "chars": lint_rep.get("chars"),
            "sentences": lint_rep.get("sentences"),
            "avg_sentence_len": lint_rep.get("avg_sentence_len"),
            "long_75_count": lint_rep.get("long_75_count"),
            "hedge_count": lint_rep.get("hedge_count"),
            "jargon_hits": lint_rep.get("jargon_hits"),
            "internal_file_ids": lint_rep.get("internal_file_ids"),
            "double_punct_count": lint_rep.get("double_punct_count"),
        },
    }


def _find_pil_python() -> str:
    if os.environ.get("PLAN_FIGURES_PYTHON") and Path(os.environ["PLAN_FIGURES_PYTHON"]).is_file():
        return os.environ["PLAN_FIGURES_PYTHON"]
    if auto_figures.PIL_AVAILABLE:
        return sys.executable
    for cand in (
        "/home/user10/v2-deploy/rag-v2/anydoc_service/.venv/bin/python",
        "/home/user10/v2-deploy/.venv-ooxml/bin/python",
    ):
        if Path(cand).is_file():
            chk = subprocess.run([cand, "-c", "import PIL"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            if chk.returncode == 0:
                return cand
    return sys.executable


def _export_combined_docx(
    run_dir: Path,
    title: str,
    as_of_date: str,
    org_name: str,
    label: str,
) -> Dict[str, Any]:
    py_exe = spec_builder.pick_python_with("docx")
    export_py = SCRIPT_DIR / "export_annotated_docx.py"
    safe_title = re.sub(r'[\\/:*?"<>|]+', "_", title).strip("_ ") or "专项施工方案"
    date_label = ""
    m_d = re.match(r"^(\d{4})-(\d{2})", as_of_date or "")
    if m_d:
        date_label = f"{m_d.group(1)}年{int(m_d.group(2))}月"

    formal_docx = run_dir / f"{safe_title}_{label}_正式报审版.docx"
    review_docx = run_dir / f"{safe_title}_{label}_溯源批注审稿版.docx"

    def _run(ch_dir: Path, out_p: Path) -> str:
        cmd = [py_exe, str(export_py), "--chapters-dir", str(ch_dir), "--out", str(out_p), "--title", title]
        if date_label:
            cmd += ["--date", date_label]
        if org_name:
            cmd += ["--org", org_name]
        res = subprocess.run(cmd, capture_output=True, text=True, check=False)
        if res.returncode != 0:
            raise RuntimeError(f"export_annotated_docx failed ({out_p.name}): {res.stderr[-800:] or res.stdout[-800:]}")
        return res.stdout.strip()

    return {
        "formal_docx": str(formal_docx),
        "formal_log": _run(run_dir / "chapters", formal_docx),
        "review_docx": str(review_docx),
        "review_log": _run(run_dir / "chapters_review", review_docx),
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="Run V13 Dual-Channel Chapters 1-4 (order: 4 -> 3 -> 1 -> 2).")
    ap.add_argument("--title", required=True)
    ap.add_argument("--as-of-date", required=True)
    ap.add_argument("--ingest-dir", required=True)
    ap.add_argument("--run-dir", required=True)
    ap.add_argument("--materials-dir", default="")
    ap.add_argument("--schedule-dir", default="", help="Optional extra directory containing .xer/Gantt PDF/.xlsx schedules")
    ap.add_argument("--schedule-json", default="", help="Optional pre-extracted schedule_nodes.json")
    ap.add_argument("--reuse-ch4-dir", default="", help="Optional existing V13 Ch4 run dir to reuse (copies chapters/04-process.md & shared_facts.json)")
    ap.add_argument("--config-dir", default="/home/user10/v2-deploy/quickagent-web/isolated/config")
    ap.add_argument("--rag-url", default="http://127.0.0.1:8082")
    ap.add_argument("--libraries", default="")
    ap.add_argument("--concurrency", type=int, default=4)
    ap.add_argument("--resume", action="store_true")
    ap.add_argument("--export-docx", action="store_true")
    ap.add_argument("--no-auto-figures", action="store_true", help="Skip automatic Chinese flowchart rendering and blueprint cropping")
    ap.add_argument("--org", default="")
    ap.add_argument("--exclude-case-id", default="", help="Exclude case IDs from toc_case_bank.json (leave-one-out blind tests)")
    ap.add_argument("--blind-no-exemplar", action="store_true", help="Disable style exemplars AND cached craft cards for strict zero-prior blind tests")
    ap.add_argument("--no-craft-cards", action="store_true", help="Skip cached craft_cards completely (pure live rag-go retrieval)")
    ap.add_argument("--industry", default="pumped_storage_power", help="Industry profile for SSOT redline & live craft-card filtering")
    ap.add_argument("--chapters", default="1-4", help="Target chapter range: '1-4' (default) or '1-10'")
    ap.add_argument("--full-10", action="store_true", help="Run full 10-chapter V13 pipeline (alias for --chapters 1-10)")
    ap.add_argument("--calcs-receipt", default="", help="Optional calcs_receipt.json path for Chapter 10")
    ap.add_argument("--run-redline", action="store_true", help="Run run_redline_audit.py --strict after assembly")
    ap.add_argument("--plan-only", action="store_true", help="Only run Stage-1 feature profile + TOC retrieval + DAG solve + outline_plan checkpoint")
    args = ap.parse_args()
    full_10 = bool(args.full_10) or str(args.chapters).strip() == "1-10"
    active_ch_nos = list(range(1, 11)) if full_10 else [1, 2, 3, 4]

    contract = plan_dag.load_chapter_contract()
    t0 = time.time()
    ingest_dir = Path(args.ingest_dir)
    run_dir = Path(args.run_dir)
    ch_dir = run_dir / "chapters"
    chr_dir = run_dir / "chapters_review"
    ch_dir.mkdir(parents=True, exist_ok=True)
    chr_dir.mkdir(parents=True, exist_ok=True)

    catalog = json.loads((ingest_dir / "materials_catalog.json").read_text(encoding="utf-8"))
    file_map, file_prompt_rows = spec_builder._build_file_index(catalog, ingest_dir)
    if len(file_prompt_rows) > 90:
        file_prompt_rows = sorted(file_prompt_rows, key=lambda r: (r["tier"], r["rel"]))[:90]

    base_url, api_key, model = base_runner.load_provider(Path(args.config_dir))
    lib_override = [x.strip() for x in args.libraries.split(",") if x.strip()]
    active_libs = base_runner.fetch_controlled_libraries(args.rag_url, lib_override)
    vc_path = ingest_dir / "version_conflicts.json"
    vc_brief = v13_ch4._load_version_conflicts_brief({"version_conflicts_path": str(vc_path) if vc_path.is_file() else ""})
    ind_rules_brief = v13_ch4.format_industry_rules_brief(args.industry)
    vc_brief = f"{vc_brief}\n\n### 行业禁用规范与术语红线（源自规则真源，严禁引用）\n{ind_rules_brief}"

    # Generic schedule extraction (zero project/company/filename hardcoding)
    sched_json_path = Path(args.schedule_json) if args.schedule_json else (ingest_dir / "schedule_nodes.json")
    if not args.schedule_json and not sched_json_path.is_file():
        scan_dirs = [d for d in (Path(args.schedule_dir) if args.schedule_dir else None, Path(args.materials_dir) if args.materials_dir else None, ingest_dir) if d and d.is_dir()]
        if scan_dirs:
            sched_out = run_dir / "schedule_nodes.json"
            cmd_sch = [sys.executable, str(SCRIPT_DIR / "schedule_parser.py"), "--title", args.title, "--out", str(sched_out)]
            for sd in scan_dirs:
                cmd_sch += ["--source", str(sd)]
            if subprocess.run(cmd_sch, check=False).returncode == 0 and sched_out.is_file():
                sched_json_path = sched_out
    if sched_json_path.is_file():
        print(f"[SCHEDULE_NODES] using {sched_json_path}", flush=True)

    summary: Dict[str, Any] = {"title": args.title, "model": model, "libs": active_libs, "chapters": {}}

    # ---- Wave 1: Chapter 4 (reuse existing V13 Ch4 dir or build+run fresh) ----
    if args.reuse_ch4_dir:
        src4 = Path(args.reuse_ch4_dir)
        shutil.copy2(str(src4 / "chapters" / "04-process.md"), str(ch_dir / "04-process.md"))
        shutil.copy2(str(src4 / "chapters_review" / "04-process.md"), str(chr_dir / "04-process.md"))
        for aux in ("shared_facts.json", "project_profile.json", "outline_plan.json", "outline_plan.md"):
            if (src4 / aux).is_file():
                shutil.copy2(str(src4 / aux), str(run_dir / aux))
        summary["chapters"]["4"] = {"reused_from": str(src4)}
        print(f"[CH4] reused from {src4}", flush=True)
    else:
        ch4_dir = run_dir / "ch4_v13"
        cmd_spec = [
            sys.executable, str(SCRIPT_DIR / "build_ch4_spec.py"),
            "--title", args.title, "--as-of-date", args.as_of_date,
            "--ingest-dir", str(ingest_dir), "--run-dir", str(ch4_dir),
            "--config-dir", args.config_dir, "--rag-url", args.rag_url,
        ]
        if args.materials_dir:
            cmd_spec += ["--materials-dir", args.materials_dir]
        if sched_json_path.is_file():
            cmd_spec += ["--schedule-json", str(sched_json_path)]
        if args.libraries:
            cmd_spec += ["--libraries", args.libraries]
        if args.exclude_case_id:
            cmd_spec += ["--exclude-case-id", args.exclude_case_id]
        if args.blind_no_exemplar:
            cmd_spec.append("--blind-no-exemplar")
        if args.plan_only:
            cmd_spec.append("--plan-only")
        subprocess.run(cmd_spec, check=True)
        for aux in ("project_profile.json", "outline_plan.json", "outline_plan.md"):
            if (ch4_dir / aux).is_file():
                shutil.copy2(str(ch4_dir / aux), str(run_dir / aux))
        if args.plan_only:
            print(f"[PLAN_ONLY_DONE] {run_dir / 'outline_plan.md'}", flush=True)
            return 0
        cmd_run = [
            sys.executable, str(SCRIPT_DIR / "run_ch4_v13_proto.py"),
            "--spec", str(ch4_dir / "ch4_v13_spec.json"),
            "--config-dir", args.config_dir, "--rag-url", args.rag_url,
            "--industry", args.industry,
            "--concurrency", str(args.concurrency), "--assemble",
        ]
        if args.no_craft_cards or args.blind_no_exemplar:
            cmd_run.append("--no-craft-cards")
        if args.resume:
            cmd_run.append("--resume")
        subprocess.run(cmd_run, check=True)
        shutil.copy2(str(ch4_dir / "chapters" / "04-process.md"), str(ch_dir / "04-process.md"))
        shutil.copy2(str(ch4_dir / "chapters_review" / "04-process.md"), str(chr_dir / "04-process.md"))
        if (ch4_dir / "shared_facts.json").is_file():
            shutil.copy2(str(ch4_dir / "shared_facts.json"), str(run_dir / "shared_facts.json"))
        summary["chapters"]["4"] = json.loads((ch4_dir / "v13_summary.json").read_text(encoding="utf-8")).get("assembled")

    project_profile = _load_project_profile(run_dir, contract)
    outline_plan = _load_outline_plan(run_dir)
    summary["project_profile"] = project_profile
    print("[PROFILE_ACTIVE]", json.dumps(project_profile, ensure_ascii=False), flush=True)

    sf_path = run_dir / "shared_facts.json"
    shared_facts_brief = v13_ch4._load_shared_facts_brief({"shared_facts_path": str(sf_path) if sf_path.is_file() else ""})
    ch4_digest = _extract_ch_digest(ch_dir / "04-process.md", max_chars=5200)

    # ---- Wave 2: Chapter 3 (derived from Chapter 4 + contract) ----
    ch3_out = run_dir / "ch3"
    ch3_out.mkdir(parents=True, exist_ok=True)
    ch3_spec_p = ch3_out / "ch3_spec.json"
    if args.resume and ch3_spec_p.is_file():
        ch3_secs = json.loads(ch3_spec_p.read_text(encoding="utf-8"))
        print(f"[PLAN_CH3] resumed {len(ch3_secs)} sections", flush=True)
    else:
        ch3_secs = _pick_sources_by_planner(
            3, "第三章 施工进度计划及主要资源配置计划", args.title, args.as_of_date,
            file_prompt_rows, file_map, shared_facts_brief, ch4_digest,
            plan_dag.build_ch3_sections_from_contract(project_profile, contract), base_url, api_key, model,
        )
        ch3_spec_p.write_text(json.dumps(ch3_secs, ensure_ascii=False, indent=2), encoding="utf-8")
    with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, min(args.concurrency, len(ch3_secs)))) as ex:
        futs = [
            ex.submit(
                _run_dual_section, sec, "第三章 施工进度计划及主要资源配置计划", args.title, args.as_of_date,
                shared_facts_brief, vc_brief, f"### 第四章施工工艺摘要\n{ch4_digest}",
                active_libs, args.rag_url, base_url, api_key, model, ch3_out, args.resume,
            )
            for sec in ch3_secs
        ]
        for f in concurrent.futures.as_completed(futs):
            print("[CH3]", json.dumps(f.result(), ensure_ascii=False), flush=True)
    summary["chapters"]["3"] = _assemble_chapter(3, ch3_secs, ch3_out, run_dir, args.rag_url, args.as_of_date)
    # Ontology-to-tools feedback loop: auto-repair Ch3 materials table if permanent equipment leaked in
    eq_ledger_for_ch3: List[Dict[str, Any]] = []
    if sf_path.is_file():
        try:
            eq_ledger_for_ch3 = json.loads(sf_path.read_text(encoding="utf-8")).get("equipment_ledger") or []
        except Exception:
            eq_ledger_for_ch3 = []
    mat_sec = next((s for s in ch3_secs if "materials" in s["id"]), None)
    if mat_sec and eq_ledger_for_ch3:
        ch3_txt_chk = (ch_dir / "03-construction-plan.md").read_text(encoding="utf-8", errors="ignore")
        mix_chk = prose_polish.audit_material_vs_equipment(ch3_txt_chk, eq_ledger_for_ch3)
        if mix_chk:
            print(f"[CH3_MATERIAL_REPAIR] offending={len(mix_chk)} -> targeted single-section retry", flush=True)
            bad_names = "、".join(sorted({str(x.get("row_name") or "") for x in mix_chk if x.get("row_name")}))
            mat_fix = dict(mat_sec)
            mat_fix["instruction"] = (
                mat_sec["instruction"]
                + f"\n【门禁打回必改】：上一稿表3.3-1 混入了永久设备/成品件（{bad_names}），请彻底移出表3.3-1（仅在表下文字注明另见永久设备台账），表3.3-1 只保留施工消耗性材料与周转材料！"
            )
            _run_dual_section(
                mat_fix, "第三章 施工进度计划及主要资源配置计划", args.title, args.as_of_date,
                shared_facts_brief, vc_brief, f"### 第四章施工工艺摘要\n{ch4_digest}",
                active_libs, args.rag_url, base_url, api_key, model, ch3_out, False,
            )
            summary["chapters"]["3"] = _assemble_chapter(3, ch3_secs, ch3_out, run_dir, args.rag_url, args.as_of_date)
    print("[CH3_ASSEMBLED]", json.dumps(summary["chapters"]["3"], ensure_ascii=False), flush=True)

    # ---- Wave 3a: Chapter 1 (backfilled from Chapter 4 + Chapter 3 + contract) ----
    ch3_digest = _extract_ch_digest(ch_dir / "03-construction-plan.md", max_chars=4000)
    ch1_out = run_dir / "ch1"
    ch1_out.mkdir(parents=True, exist_ok=True)
    ch1_blueprint, _ch1_trace = plan_dag.build_ch1_sections_from_contract(args.title, project_profile, contract)
    ch1_secs = _pick_sources_by_planner(
        1, "第一章 工程概况", args.title, args.as_of_date,
        file_prompt_rows, file_map, shared_facts_brief,
        f"{ch4_digest[:2000]}\n\n{ch3_digest[:2000]}",
        ch1_blueprint, base_url, api_key, model,
    )
    (ch1_out / "ch1_spec.json").write_text(json.dumps(ch1_secs, ensure_ascii=False, indent=2), encoding="utf-8")
    extra_ch1 = f"### 第三章锁定进度与设备人员摘要\n{ch3_digest}\n\n### 第四章施工工艺摘要\n{ch4_digest[:3200]}"
    with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, min(args.concurrency, len(ch1_secs)))) as ex:
        futs = [
            ex.submit(
                _run_dual_section, sec, "第一章 工程概况", args.title, args.as_of_date,
                shared_facts_brief, vc_brief, extra_ch1,
                active_libs, args.rag_url, base_url, api_key, model, ch1_out, args.resume,
            )
            for sec in ch1_secs
        ]
        for f in concurrent.futures.as_completed(futs):
            print("[CH1]", json.dumps(f.result(), ensure_ascii=False), flush=True)
    summary["chapters"]["1"] = _assemble_chapter(1, ch1_secs, ch1_out, run_dir, args.rag_url, args.as_of_date)
    # Ontology-to-tools feedback loop: auto-repair Ch1 LEC risk table if D != L*E*C or grade mismatch
    lec_chk = summary["chapters"]["1"].get("lec_audit") or {}
    risk_sec = next((s for s in ch1_secs if "risk" in s["id"]), None)
    if risk_sec and lec_chk and not lec_chk.get("ok", True):
        bad_rows = lec_chk.get("errors") or []
        print(f"[CH1_LEC_REPAIR] errors={len(bad_rows)} -> targeted single-section retry", flush=True)
        risk_fix = dict(risk_sec)
        risk_fix["instruction"] = (
            risk_sec["instruction"]
            + "\n【门禁打回必改】：上一稿 LEC 风险表计算或分级有误，请严格逐行保证 **D = L × E × C 精确相等**，且严格按表头区间定级（D<20=稍有危险/低风险，20≤D<70=一般危险，70≤D<160=显著危险，且每行 D<160）！上一稿错误明细："
            + json.dumps(bad_rows[:12], ensure_ascii=False)
        )
        _run_dual_section(
            risk_fix, "第一章 工程概况", args.title, args.as_of_date,
            shared_facts_brief, vc_brief, extra_ch1,
            active_libs, args.rag_url, base_url, api_key, model, ch1_out, False,
        )
        summary["chapters"]["1"] = _assemble_chapter(1, ch1_secs, ch1_out, run_dir, args.rag_url, args.as_of_date)
    sched_span = prose_polish.extract_schedule_span((ch_dir / "03-construction-plan.md").read_text(encoding="utf-8"))
    if sched_span:
        for base_d in (ch_dir, run_dir / "chapters_review"):
            p01 = base_d / "01-overview.md"
            if p01.is_file():
                t01, e01 = prose_polish.reconcile_total_days_text(
                    p01.read_text(encoding="utf-8"), sched_span[0], sched_span[1], inclusive=True
                )
                if e01:
                    p01.write_text(t01, encoding="utf-8")
                    if base_d == ch_dir:
                        print(f"[CH1_TOTAL_DAYS_RECONCILE] {e01}", flush=True)
    print("[CH1_ASSEMBLED]", json.dumps(summary["chapters"]["1"], ensure_ascii=False), flush=True)

    # Generate figures early when running full 10 chapters so Ch10 10.1 lists exact embedded figures
    fig_rep_early: Optional[Dict[str, Any]] = None
    if full_10 and not args.no_auto_figures:
        fig_py = _find_pil_python()
        if fig_py == sys.executable:
            fig_rep_early = auto_figures.run_auto_figures(
                run_dir,
                ingest_dir=ingest_dir,
                schedule_json=sched_json_path if sched_json_path and sched_json_path.is_file() else None,
            )
        else:
            cmd_fig = [fig_py, str(SCRIPT_DIR / "auto_figures.py"), "--run-dir", str(run_dir), "--ingest-dir", str(ingest_dir)]
            if sched_json_path and sched_json_path.is_file():
                cmd_fig += ["--schedule-json", str(sched_json_path)]
            res_fig = subprocess.run(cmd_fig, capture_output=True, text=True, timeout=180)
            if res_fig.returncode == 0 and res_fig.stdout.strip():
                fig_rep_early = json.loads(res_fig.stdout)
            else:
                fig_rep_early = {"ok": False, "error": (res_fig.stderr or res_fig.stdout)[-500:]}
        summary["auto_figures"] = fig_rep_early
        print("[AUTO_FIGURES_PRE_CH10]", json.dumps(fig_rep_early, ensure_ascii=False), flush=True)

    # ---- Wave 2/3 extension: Chapters 5-10 BEFORE final Ch2 zero-orphan closure ----
    if full_10:
        ch5_10_res = plan_v13_ch5_10.run_chapters_5_to_10(
            title=args.title,
            as_of_date=args.as_of_date,
            project_profile=project_profile,
            catalog=catalog,
            file_prompt_rows=file_prompt_rows,
            file_map=file_map,
            shared_facts_brief=shared_facts_brief,
            vc_brief=vc_brief,
            run_dir=run_dir,
            rag_url=args.rag_url,
            active_libs=active_libs,
            base_url=base_url,
            api_key=api_key,
            model=model,
            concurrency=args.concurrency,
            resume=args.resume,
            pick_sources_fn=_pick_sources_by_planner,
            run_dual_section_fn=_run_dual_section,
            assemble_chapter_fn=_assemble_chapter,
            extract_digest_fn=_extract_ch_digest,
            schedule_json=sched_json_path if sched_json_path and sched_json_path.is_file() else None,
            calcs_receipt_path=Path(args.calcs_receipt) if args.calcs_receipt else None,
            industry=args.industry,
            run_ch2_basis_fn=lambda scan_chs: _run_chapter2_basis(
                args.title, args.as_of_date, catalog, shared_facts_brief, vc_brief,
                run_dir, args.rag_url, base_url, api_key, model,
                scan_chapters=scan_chs,
            ),
        )
        summary["chapters"].update(ch5_10_res["chapters"])
        summary["ch5_10_validation"] = ch5_10_res["validation"]
        print("[CH5_10_VALIDATION]", json.dumps(ch5_10_res["validation"], ensure_ascii=False), flush=True)

    # ---- Wave 3b: Chapter 2 closure check (if full_10 already locked Ch2 before Ch5-8, only re-run if new active codes appeared) ----
    if full_10 and (ch_dir / CH_FILES[2][0]).is_file():
        all_body_codes = set()
        for cno_b in active_ch_nos:
            if cno_b == 2:
                continue
            pb = ch_dir / CH_FILES[cno_b][0]
            if pb.is_file():
                try:
                    rb = base_runner.rag_check_batch(args.rag_url, [pb.read_text(encoding="utf-8", errors="ignore")], args.as_of_date)
                    for rec in rb.get("lifecycle_records") or []:
                        if rec.get("match_kind") == "exact" and not rec.get("superseded_by") and str(rec.get("registry_norm_status") or rec.get("norm_status") or "").lower() == "active":
                            all_body_codes.add(re.sub(r"\s+", "", str(rec.get("standard_code") or "")).upper())
                except Exception:
                    pass
        ch2_norm_now = re.sub(r"\s+", "", (ch_dir / CH_FILES[2][0]).read_text(encoding="utf-8", errors="ignore")).upper()
        missing_after = sorted(c for c in all_body_codes if c and c not in ch2_norm_now)
        if missing_after:
            print(f"[CH2_INCREMENTAL_CLOSURE] new active codes={missing_after}", flush=True)
            summary["chapters"]["2"] = _run_chapter2_basis(
                args.title, args.as_of_date, catalog, shared_facts_brief, vc_brief,
                run_dir, args.rag_url, base_url, api_key, model,
                scan_chapters=active_ch_nos,
            )
            print("[CH2_ASSEMBLED]", json.dumps(summary["chapters"]["2"], ensure_ascii=False), flush=True)
        else:
            print("[CH2_CONTRACT_CLOSED] 0 new active codes introduced by Ch5-8/Ch10", flush=True)
    else:
        summary["chapters"]["2"] = _run_chapter2_basis(
            args.title, args.as_of_date, catalog, shared_facts_brief, vc_brief,
            run_dir, args.rag_url, base_url, api_key, model,
            scan_chapters=active_ch_nos,
        )
        print("[CH2_ASSEMBLED]", json.dumps(summary["chapters"]["2"], ensure_ascii=False), flush=True)

    summary["structure_gates"] = plan_dag.validate_written_chapters(ch_dir, project_profile, contract, outline_plan)
    summary["duplicate_std_tables"] = prose_polish.check_duplicate_standards_tables(ch_dir)

    # Unify GB/T 1.1 table numbering across all active chapters (formal & review) before DOCX export
    table_renum_stats: Dict[str, Any] = {}
    geom_errors_all: Dict[str, Any] = {}
    for cno in active_ch_nos:
        if cno == 9:
            # Ch9 owns deterministic 表9.1-1 / 表9.2-1 / (表9.2-2) / 表9.3-1 / 表9.3-2 numbering; never rename 表9.3-2
            continue
        cfn, _ = CH_FILES[cno]
        for base_d, is_formal in ((ch_dir, True), (run_dir / "chapters_review", False)):
            cp = base_d / cfn
            if not cp.is_file():
                continue
            ded_txt, ded_meta = prose_polish.dedup_chapter_tables(cp.read_text(encoding="utf-8"))
            ren_txt, ren_meta = prose_polish.renumber_chapter_tables(ded_txt, cno)
            cp.write_text(ren_txt, encoding="utf-8")
            if is_formal:
                table_renum_stats[str(cno)] = {
                    "tables": ren_meta["tables_total"],
                    "dedup_removed": ded_meta["removed_count"],
                    "renamed": ren_meta["renamed_count"],
                    "refs": ren_meta["ref_rewrites"],
                    "anonymous": len(ren_meta["anonymous_tables"]),
                }
                g_errs = prose_polish.audit_structure_geometry(ren_txt)
                if g_errs:
                    geom_errors_all[cfn] = g_errs
    summary["table_renumber"] = table_renum_stats
    summary["geometry_errors"] = geom_errors_all
    sf_path = run_dir / "shared_facts.json"
    eq_ledger: List[Dict[str, Any]] = []
    if sf_path.is_file():
        try:
            eq_ledger = json.loads(sf_path.read_text(encoding="utf-8")).get("equipment_ledger") or []
        except Exception:
            eq_ledger = []
    mat_eq_mix = prose_polish.audit_material_vs_equipment(
        (ch_dir / "03-construction-plan.md").read_text(encoding="utf-8") if (ch_dir / "03-construction-plan.md").is_file() else "",
        eq_ledger,
    )
    summary["material_eq_mix"] = mat_eq_mix
    print("[TABLE_RENUM]", json.dumps(table_renum_stats, ensure_ascii=False), flush=True)
    if geom_errors_all:
        print("[GEOM_ERRORS]", json.dumps(geom_errors_all, ensure_ascii=False), flush=True)
    if mat_eq_mix:
        print("[MATERIAL_EQ_MIX]", json.dumps(mat_eq_mix, ensure_ascii=False), flush=True)
    print("[STRUCTURE_GATES]", json.dumps(summary["structure_gates"], ensure_ascii=False), flush=True)
    if summary["duplicate_std_tables"]:
        print("[DUP_STD_TABLES]", json.dumps(summary["duplicate_std_tables"], ensure_ascii=False), flush=True)

    # Read-only 3-stage CONSTORY-CHECKER cross-chapter contradiction audit
    ca_rep = cross_audit.run_cross_audit(ch_dir, sf_path, run_dir, base_url, api_key, model)
    summary["cross_chapter_audit"] = {
        "ok": ca_rep.get("ok"),
        "claims_scanned": ca_rep.get("claims_scanned"),
        "contradictions_count": ca_rep.get("contradictions_count"),
        "severe_count": ca_rep.get("severe_count"),
        "report_md": str(run_dir / "cross_chapter_audit.md"),
    }
    print("[CROSS_AUDIT]", json.dumps(summary["cross_chapter_audit"], ensure_ascii=False), flush=True)

    if not args.no_auto_figures and fig_rep_early is None:
        fig_py = _find_pil_python()
        if fig_py == sys.executable:
            fig_rep = auto_figures.run_auto_figures(
                run_dir,
                ingest_dir=ingest_dir,
                schedule_json=sched_json_path if sched_json_path and sched_json_path.is_file() else None,
            )
        else:
            cmd_fig = [fig_py, str(SCRIPT_DIR / "auto_figures.py"), "--run-dir", str(run_dir), "--ingest-dir", str(ingest_dir)]
            if sched_json_path and sched_json_path.is_file():
                cmd_fig += ["--schedule-json", str(sched_json_path)]
            res_fig = subprocess.run(cmd_fig, capture_output=True, text=True, timeout=180)
            if res_fig.returncode == 0 and res_fig.stdout.strip():
                fig_rep = json.loads(res_fig.stdout)
            else:
                fig_rep = {"ok": False, "error": (res_fig.stderr or res_fig.stdout)[-500:]}
        summary["auto_figures"] = fig_rep
        print("[AUTO_FIGURES]", json.dumps(fig_rep, ensure_ascii=False), flush=True)

    if args.run_redline or full_10:
        rl_out = run_dir / "redline_audit.json"
        rl_cmd = [
            sys.executable, str(SCRIPT_DIR / "run_redline_audit.py"),
            "--chapters-dir", str(ch_dir),
            "--out", str(rl_out),
            "--rag-url", args.rag_url,
            "--as-of-date", args.as_of_date,
            "--industry", args.industry,
            "--strict",
        ]
        rl_res = subprocess.run(rl_cmd, capture_output=True, text=True, check=False)
        summary["redline_audit"] = {
            "returncode": rl_res.returncode,
            "report_json": str(rl_out) if rl_out.is_file() else "",
            "tail": (rl_res.stdout or rl_res.stderr)[-400:],
        }
        print("[REDLINE_AUDIT]", json.dumps(summary["redline_audit"], ensure_ascii=False), flush=True)

    if args.export_docx:
        docx_label = "第1至10章" if full_10 else "第1至4章"
        summary["docx"] = _export_combined_docx(run_dir, args.title, args.as_of_date, args.org, docx_label)
        print("[DOCX]", json.dumps(summary["docx"], ensure_ascii=False), flush=True)

    summary["wall_elapsed_s"] = round(time.time() - t0, 2)
    out_sum = "v13_ch1_10_summary.json" if full_10 else "v13_ch1_4_summary.json"
    (run_dir / out_sum).write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
