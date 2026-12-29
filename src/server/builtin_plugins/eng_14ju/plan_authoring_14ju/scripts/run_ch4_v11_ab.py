#!/usr/bin/env python3
"""Bounded-context V11 Chapter-4 authoring + deterministic assembly + blind review runner.

Replaces monolithic 80-step subagent prompts with:
  1. Live rag-go verbatim snippet retrieval + check-batch ledger.
  2. One short-context model call per section (fed with: cross-project human
     style exemplar + bounded source excerpts + {{TABLE:<id>}} anchors + live
     rag-go snippets + section must-cover checklist).
  3. Deterministic stitch & 9-gate hard check (ch4_assemble_and_gate.py).
  4. Fresh zero-history independent blind review of the assembled chapter.

Reads provider credentials strictly inside the process; never prints secrets.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import json
import re
import subprocess
import sys
import time
import urllib.request
from pathlib import Path
from typing import Any, Dict, List, Tuple

import yaml

DEFAULT_GENERIC_LIBS = ["现行规范库", "红线安全库", "企业工法库"]
STD_CODE_RE = re.compile(
    r"(?:GB/T|GB|DL/T|DL|NB/T|NB|SL/T|SL|JGJ/T|JGJ|JTG/T|JTG|TB/T|TB|GA/T|GA|CJJ/T|CJJ|SH/T|SH)"
    r"\s*\d+(?:\.\d+)*-\d{4}"
)


def load_provider(config_dir: Path) -> Tuple[str, str, str]:
    providers = yaml.safe_load((config_dir / "providers.yml").read_text(encoding="utf-8"))
    creds = yaml.safe_load((config_dir / "credentials.yaml").read_text(encoding="utf-8"))
    refs = (creds or {}).get("refs") or {}
    default_cfg = next(x["config"] for x in providers if x.get("id") == "agent-default-model")
    prov_name = default_cfg["provider"]
    model = default_cfg["model"]
    llm_cfg = next(x["config"]["providers"][prov_name] for x in providers if x.get("id") == "llm-pi-ai")
    base_url = llm_cfg["baseURL"].rstrip("/")
    api_key_env = llm_cfg["apiKeyEnv"]
    api_key = refs[api_key_env]
    return base_url, api_key, model


def call_llm(
    base_url: str,
    api_key: str,
    model: str,
    system_prompt: str,
    user_prompt: str,
    max_tokens: int = 16384,
    temperature: float = 0.2,
    timeout: int = 240,
    json_mode: bool = False,
) -> Tuple[str, Dict[str, Any]]:
    payload: Dict[str, Any] = {
        "model": model,
        "messages": [
            {"role": "system", "content": system_prompt},
            {"role": "user", "content": user_prompt},
        ],
        "temperature": temperature,
        "max_tokens": max_tokens,
    }
    if json_mode:
        payload["response_format"] = {"type": "json_object"}
    req = urllib.request.Request(
        f"{base_url}/chat/completions",
        data=json.dumps(payload).encode("utf-8"),
        headers={
            "Content-Type": "application/json",
            "Authorization": f"Bearer {api_key}",
        },
    )
    t0 = time.time()
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        data = json.loads(resp.read().decode("utf-8"))
    elapsed = round(time.time() - t0, 2)
    choice = data["choices"][0]
    msg = choice["message"]
    content = msg.get("content") or ""
    finish_reason = choice.get("finish_reason")
    usage = data.get("usage") or {}
    usage["elapsed_s"] = elapsed
    usage["finish_reason"] = finish_reason
    if not content.strip():
        raise RuntimeError(f"Empty model content (finish_reason={finish_reason}, usage={usage})")
    return content, usage


def fetch_controlled_libraries(rag_url: str, override: List[str] | None = None) -> List[str]:
    if override:
        cleaned = [x.strip() for x in override if x.strip()]
        if cleaned:
            return cleaned
    req = urllib.request.Request(f"{rag_url.rstrip('/')}/api/v1/libraries")
    try:
        with urllib.request.urlopen(req, timeout=10) as resp:
            data = json.loads(resp.read().decode("utf-8"))
        libs = [str(x).strip() for x in (data.get("controlled_libraries") or []) if str(x).strip()]
        if libs:
            return libs
    except Exception as exc:
        print(f"[WARN] failed to fetch controlled_libraries from {rag_url}: {exc}; falling back to generic libs", flush=True)
    return list(DEFAULT_GENERIC_LIBS)


def rag_retrieve(rag_url: str, query: str, as_of_date: str, libraries: List[str], top_k: int = 4) -> Dict[str, Any]:
    body = {
        "message": query,
        "selected_libraries": libraries,
        "text_top_k": top_k,
        "as_of_date": as_of_date,
    }
    req = urllib.request.Request(
        f"{rag_url}/api/v1/retriever",
        data=json.dumps(body).encode("utf-8"),
        headers={"Content-Type": "application/json"},
    )
    with urllib.request.urlopen(req, timeout=20) as resp:
        return json.loads(resp.read().decode("utf-8"))


def rag_check_batch(rag_url: str, codes: List[str], as_of_date: str) -> Dict[str, Any]:
    body = {"codes": sorted(set(codes)), "as_of_date": as_of_date}
    req = urllib.request.Request(
        f"{rag_url}/api/v1/standards/check-batch",
        data=json.dumps(body).encode("utf-8"),
        headers={"Content-Type": "application/json"},
    )
    with urllib.request.urlopen(req, timeout=20) as resp:
        return json.loads(resp.read().decode("utf-8"))


def format_rag_ledger(ledger: Dict[str, Any]) -> str:
    if not ledger:
        return "（无预检标准号）"
    lines: List[str] = []
    for al in ledger.get("abolished_alerts") or []:
        lines.append(f"- 🛑 **废止/替代红牌**：{al.get('alert')}")
    for un in ledger.get("upcoming_notices") or []:
        msg = un.get("message") or un.get("notice") or str(un)
        lines.append(f"- ⚠️ **即将实施/换版**：{msg[:260]}")
    for ro in ledger.get("redline_override_notices") or []:
        if ro.get("risk_class") in ("SIGNED_CLAUSE_REPEAL", "REVISION_PLANNED_ADVISORY"):
            msg = ro.get("notice") or ro.get("message") or ""
            lines.append(f"- ⚠️ **强条/复审提示**：{msg[:260]}")
    for rec in ledger.get("lifecycle_records") or []:
        if rec.get("match_kind") == "exact":
            plan = f" 修订计划={rec['revision_plan_code']}" if rec.get("revision_plan_code") else ""
            lines.append(
                f"- 台账核验：`{rec.get('standard_code')}`《{rec.get('standard_name', '')}》"
                f" 状态={rec.get('norm_status')} / registry={rec.get('registry_norm_status')}"
                f"{' 替代为=' + rec['superseded_by'] if rec.get('superseded_by') else ''}{plan}"
            )
    return "\n".join(lines) if lines else "（所检标准均未触发废止/换版预警）"


def ensure_section_heading(content: str, heading: str) -> str:
    body = content.strip()
    if body.startswith("```markdown") and body.endswith("```"):
        body = body[len("```markdown") : -3].strip()
    elif body.startswith("```md") and body.endswith("```"):
        body = body[len("```md") : -3].strip()
    h = heading.strip()
    if not h:
        return body
    first_line = body.splitlines()[0].strip() if body else ""
    target_title = re.sub(r"^#+\s*", "", h).strip()
    if first_line.startswith("#"):
        return body
    if target_title and body.startswith(target_title):
        return body
    return f"{h}\n\n{body}"


def format_rag_snippets(queries: List[str], rag_url: str, as_of_date: str, libraries: List[str]) -> Tuple[str, List[str]]:
    if not queries:
        return "（本节未配置额外规范检索词）", []
    lines: List[str] = []
    seen_codes: List[str] = []
    for q in queries:
        seen_codes.extend(m.group(0) for m in STD_CODE_RE.finditer(q))
        try:
            d = rag_retrieve(rag_url, q, as_of_date, libraries, top_k=3)
        except Exception as e:
            lines.append(f"- 检索 `{q}` 失败：{e}（请标〔待核实〕，勿凭记忆补条号）")
            continue
        matches = d.get("text_matches") or []
        if not matches:
            lines.append(f"- 检索 `{q}`：未见原文（请标〔待核实〕，严禁编造条号或数值）")
            continue
        lines.append(f"### 检索：{q}")
        for m in matches[:3]:
            src = m.get("standard_code") or m.get("source") or m.get("file_name") or m.get("filename") or m.get("doc_title") or ""
            fname = m.get("filename") or ""
            pg = m.get("page_start")
            lib = m.get("library_name") or ""
            sector = m.get("sector_label") or ""
            force = m.get("binding_force_label") or ""
            prec = (m.get("precedence_note") or "").strip()
            txt = (m.get("snippet") or m.get("content") or m.get("text") or m.get("chunk_text") or "").strip().replace("\n", " ")
            title_label = fname.rsplit(".", 1)[0] if fname else src
            loc_bits = [x for x in (lib, title_label, f"p.{pg}" if pg else "", sector, force) if x]
            meta = " | ".join(loc_bits)
            note_suffix = f" [适用提示：{prec}]" if prec else ""
            lines.append(f"- [{meta}]{note_suffix} {txt[:650]}")
            seen_codes.extend(cm.group(0) for cm in STD_CODE_RE.finditer(src))
            seen_codes.extend(cm.group(0) for cm in STD_CODE_RE.finditer(fname))
            seen_codes.extend(cm.group(0) for cm in STD_CODE_RE.finditer(txt[:650]))
        for al in d.get("abolished_alerts") or []:
            lines.append(f"  - ⚠️ 台账废止/替代预警：{al.get('alert')}")
        for un in d.get("upcoming_notices") or []:
            lines.append(f"  - ⚠️ 即将实施/换版提示：{str(un)[:200]}")
    return "\n".join(lines), sorted(set(seen_codes))


def slice_source_excerpt(path: Path, keywords: List[str], max_chars: int, full_if_under: int = 0) -> str:
    if not path.is_file():
        return f"（未找到源件：{path.name}）"
    text = path.read_text(encoding="utf-8", errors="ignore")
    if full_if_under and len(text) <= full_if_under:
        return text[:max_chars]
    if not keywords:
        return text[:max_chars]
    hits: List[str] = []
    used = 0
    for kw in keywords:
        idx = text.find(kw)
        if idx == -1:
            continue
        seg = text[max(0, idx - 220) : min(len(text), idx + 680)].strip()
        if seg not in hits:
            hits.append(seg)
            used += len(seg)
            if used >= max_chars:
                break
    return "\n---\n".join(hits) if hits else text[:max_chars]


def format_table_brief(table_facts: Dict[str, Any], block_ids: List[str]) -> str:
    if not block_ids:
        return "（本节无绑定 Excel 源表锚点）"
    bmap = {b["block_id"]: b for b in table_facts.get("blocks", [])}
    out: List[str] = []
    for bid in block_ids:
        b = bmap.get(bid)
        if not b:
            continue
        out.append(f"#### 锚点 `{{{{TABLE:{bid}}}}}` — {b['title']}（来源：{b['source_file']} / {b['sheet']}）")
        out.append(f"列：{', '.join(b['headers'])}；数据行：{b['row_count']} 行")
        if b.get("scope_warning"):
            out.append(f"- 范围告警：{b['scope_warning']}")
        if b.get("anomalies"):
            out.append("- 源表核对异常（必须在表注或批注中如实揭示，严禁静默改数或编造）：")
            for a in b["anomalies"][:10]:
                out.append(f"  - {a}")
        srows = (b.get("facts") or {}).get("summary_rows") or []
        if srows:
            out.append(f"- 锁定汇总参数：{json.dumps(srows, ensure_ascii=False)}")
    return "\n".join(out)


def main() -> int:
    ap = argparse.ArgumentParser(description="Run bounded-context V11 Chapter-4 A/B generation & blind review.")
    ap.add_argument("--spec", required=True, help="JSON spec file describing sections, sources, exemplars, queries")
    ap.add_argument("--config-dir", default="/home/user10/v2-deploy/quickagent-web/isolated/config")
    ap.add_argument("--rag-url", default="http://127.0.0.1:8082")
    ap.add_argument("--libraries", default="", help="Comma-separated rag-go libraries (default: auto-fetch controlled_libraries)")
    ap.add_argument("--gate-script", required=True, help="Path to ch4_assemble_and_gate.py")
    ap.add_argument("--concurrency", type=int, default=4, help="Parallel section authoring workers")
    ap.add_argument("--resume", action="store_true", help="Reuse already generated non-empty section files")
    ap.add_argument("--skip-blind-review", action="store_true")
    args = ap.parse_args()

    spec = json.loads(Path(args.spec).read_text(encoding="utf-8"))
    run_dir = Path(spec["run_dir"])
    sec_dir = run_dir / "sections"
    sec_dir.mkdir(parents=True, exist_ok=True)
    table_facts = json.loads(Path(spec["table_facts"]).read_text(encoding="utf-8"))
    base_url, api_key, model = load_provider(Path(args.config_dir))
    as_of_date = spec["as_of_date"]
    lib_override = [x.strip() for x in args.libraries.split(",") if x.strip()] or spec.get("selected_libraries")
    active_libs = fetch_controlled_libraries(args.rag_url, lib_override)
    print(f"[LIBS] using {active_libs}", flush=True)

    sys_prompt = (
        "你是中国水电十四局资深总工，正在编制专项施工方案【第四章】的一个独立小节。\n"
        "纪律（仅 5 条，务必严格遵守）：\n"
        "1. 首行输出本节规定标题，直接输出纯 Markdown 正文（不包 ```markdown 围栏，不加行号，不重复其他小节）。\n"
        "2. 凡本节给出的 Excel 源表锚点 `{{TABLE:<id>}}`，必须在对应位置**原样独占一行插入**，严禁手抄或改动表格数值；"
        "源表标注了异常/留空/跨部位混放的，须紧跟表后用 `〖批注｜…〗` 如实揭示，严禁自填数值或虚构未列值。\n"
        "3. 凡规范条文、废止替代状态与数值，以「rag-go 权威效力台账（写前核验）」「live rag-go 实时检索原文」及「本节一手原件」为准；"
        "台账已给出废止/替代关系的必须直接改引新版（严禁再写“检索未返回”）；未见条文原文者如实写 `〔待核实：…〕`，严禁凭记忆编造条号或数值；早于报审基准日的计划日期须注明历史/已实施或待更新。\n"
        "4. 若一手计算书被标明存在参数异常或荷载偏低，严禁在同一段落写“满足要求/验算满足”，一律改注 `〔待复核〕`。\n"
        "5. 行文结构、颗粒度与工程语气参考「跨项目人工风格标杆」，但严禁抄入标杆中的任何示例项目名、桩号或数字。"
    )

    order: List[str] = [f"{sec['id']}.md" for sec in spec["sections"]]

    def _run_section(sec: Dict[str, Any]) -> Dict[str, Any]:
        sid = sec["id"]
        fname = f"{sid}.md"
        out_path = sec_dir / fname
        if args.resume and out_path.is_file() and out_path.stat().st_size > 200:
            existing = out_path.read_text(encoding="utf-8")
            return {
                "section": sid,
                "resumed": True,
                "output_chars": len(existing),
                "prompt_tokens": 0,
                "completion_tokens": 0,
                "total_tokens": 0,
                "finish_reason": "resumed",
                "elapsed_s": 0.0,
            }
        exemplar_txt = Path(sec["exemplar"]).read_text(encoding="utf-8") if sec.get("exemplar") else "（无）"
        excerpts_txt = "\n\n".join(
            f"#### 原件：{Path(ex['path']).name}\n"
            f"{slice_source_excerpt(Path(ex['path']), ex.get('keywords', []), ex.get('max_chars', 3500), int(ex.get('full_if_under', 0)))}"
            for ex in sec.get("sources", [])
        )
        excerpts_budget = max(9000, sum(int(ex.get("max_chars", 3500)) for ex in sec.get("sources", [])) + 1200)
        rag_txt, retrieved_codes = format_rag_snippets(sec.get("rag_queries", []), args.rag_url, as_of_date, active_libs)
        pre_codes = sorted(
            set(retrieved_codes)
            | {m.group(0) for m in STD_CODE_RE.finditer(excerpts_txt)}
            | {m.group(0) for m in STD_CODE_RE.finditer(" ".join(sec.get("must_cover", [])))}
        )
        try:
            pre_ledger = rag_check_batch(args.rag_url, pre_codes, as_of_date) if pre_codes else {}
        except Exception as e:
            pre_ledger_txt = f"（写前 check-batch 调用失败：{e}）"
        else:
            pre_ledger_txt = format_rag_ledger(pre_ledger)
        tbl_txt = format_table_brief(table_facts, sec.get("table_ids", []))
        mc_txt = "\n".join(f"- {item}" for item in sec.get("must_cover", []))
        forb_txt = "、".join(spec.get("forbidden_terms", [])) or "无"

        user_prompt = (
            f"项目：{spec['project_name']}｜报审基准日：{as_of_date}\n"
            f"本节任务：**{sec['heading']}**（{sec['instruction']}）\n"
            f"跨专业禁词（严禁出现）：{forb_txt}\n\n"
            f"## 1. 跨项目人工风格标杆（仅学结构与语气，禁抄示例数字/地名）\n{exemplar_txt[:3600]}\n\n"
            f"## 2. 本节锁定源表锚点与源表核对回执\n{tbl_txt}\n\n"
            f"## 3. 本节一手原件摘录\n{excerpts_txt[:excerpts_budget]}\n\n"
            f"## 4. rag-go 权威效力台账（写前核验，废止/替代以此为准）\n{pre_ledger_txt[:4200]}\n\n"
            f"## 5. live rag-go 实时检索原文\n{rag_txt[:5000]}\n\n"
            f"## 6. 本节必写硬清单\n{mc_txt}\n"
        )
        content, usage = call_llm(
            base_url,
            api_key,
            model,
            sys_prompt,
            user_prompt,
            max_tokens=int(sec.get("max_tokens", 32768)),
            timeout=int(sec.get("timeout", 300)),
        )
        content = ensure_section_heading(content, sec["heading"])
        (sec_dir / fname).write_text(content.strip() + "\n", encoding="utf-8")
        return {
            "section": sid,
            "prompt_chars": len(user_prompt),
            "output_chars": len(content),
            "prompt_tokens": usage.get("prompt_tokens"),
            "completion_tokens": usage.get("completion_tokens"),
            "total_tokens": usage.get("total_tokens"),
            "finish_reason": usage.get("finish_reason"),
            "elapsed_s": usage.get("elapsed_s"),
        }

    t_wall0 = time.time()
    workers = max(1, min(args.concurrency, len(spec["sections"])))
    by_id: Dict[str, Dict[str, Any]] = {}
    with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as ex:
        fut_map = {ex.submit(_run_section, sec): sec["id"] for sec in spec["sections"]}
        for fut in concurrent.futures.as_completed(fut_map):
            rec = fut.result()
            by_id[rec["section"]] = rec
            print(json.dumps(rec, ensure_ascii=False), flush=True)
    telemetry: List[Dict[str, Any]] = [by_id[sec["id"]] for sec in spec["sections"]]
    wall_elapsed_s = round(time.time() - t_wall0, 2)

    # First stitch to collect all cited standards for live rag-go check-batch
    pre_md = run_dir / "chapters" / "04-process.md"
    pre_report = run_dir / "gate_report.json"
    cmd_base = [
        sys.executable,
        args.gate_script,
        "--sections-dir", str(sec_dir),
        "--order", ",".join(order),
        "--tables-md", spec["tables_md"],
        "--table-facts", spec["table_facts"],
        "--out-md", str(pre_md),
        "--out-report", str(pre_report),
    ]
    if spec.get("must_cover_file"):
        cmd_base += ["--must-cover", spec["must_cover_file"]]
    if spec.get("forbidden_terms_file"):
        cmd_base += ["--forbidden-terms", spec["forbidden_terms_file"]]

    subprocess.run(cmd_base, check=False)
    cited_codes = sorted({m.group(0) for m in STD_CODE_RE.finditer(pre_md.read_text(encoding="utf-8"))})
    ledger_path = run_dir / "rag_ledger.json"
    ledger = rag_check_batch(args.rag_url, cited_codes, as_of_date) if cited_codes else {}
    ledger_path.write_text(json.dumps(ledger, ensure_ascii=False, indent=2), encoding="utf-8")

    # Re-run full 9-gate check with live rag-go ledger
    rc = subprocess.run(cmd_base + ["--rag-ledger", str(ledger_path)], check=False).returncode
    gate_rep = json.loads(pre_report.read_text(encoding="utf-8"))
    print(f"GATE_RC={rc} hard_fail={gate_rep['hard_fail_count']}", flush=True)

    blind_summary: Dict[str, Any] = {}
    if not args.skip_blind_review:
        blind_sys = (
            "你是独立第三方总工盲审官，只审【逻辑自洽、算数闭合、表格/正文一致、规范效力与归因、跨部位串味、计算书假满足】。\n"
            "请直接作答、避免冗长推演；严格以传入的「rag-go 权威台账 lifecycle_records 与废止预警」为标准名称/现行/替代唯一口径。\n"
            "严格输出：1) 总体结论（可放行/不可放行）及硬伤计数（严重/重要/一般）；"
            "2) 硬伤清单表（序号｜等级｜位置｜问题｜原文引句｜依据｜建议改法）。"
        )
        draft_txt = pre_md.read_text(encoding="utf-8")
        alerts_txt = json.dumps(ledger.get("abolished_alerts", []), ensure_ascii=False)
        lifecycle_slim = [
            {
                "code": r.get("standard_code"),
                "name": r.get("standard_name"),
                "status": r.get("norm_status"),
                "registry": r.get("registry_norm_status"),
                "effective": r.get("effective_date"),
                "abolished": r.get("abolish_date"),
                "superseded_by": r.get("superseded_by"),
                "review_status": r.get("review_status"),
                "revision_plan_code": r.get("revision_plan_code"),
            }
            for r in ledger.get("lifecycle_records", [])
        ]
        overrides_slim = [
            {
                "code": ro.get("standard_code"),
                "risk_class": ro.get("risk_class"),
                "notice": (ro.get("notice") or ro.get("message") or "")[:240],
            }
            for ro in ledger.get("redline_override_notices", [])
            if ro.get("risk_class") in ("SIGNED_CLAUSE_REPEAL", "REVISION_PLANNED_ADVISORY")
        ]
        lifecycle_txt = json.dumps(lifecycle_slim, ensure_ascii=False)
        overrides_txt = json.dumps(overrides_slim, ensure_ascii=False)
        blind_user = (
            f"项目：{spec['project_name']}｜报审基准日：{as_of_date}\n"
            f"rag-go 权威台账 lifecycle_records：{lifecycle_txt}\n"
            f"rag-go 强条废止/修订立项提示：{overrides_txt}\n"
            f"rag-go 实时废止/替代预警：{alerts_txt}\n\n"
            f"待盲审正文：\n{draft_txt[:60000]}"
        )
        blind_md, b_usage = call_llm(base_url, api_key, model, blind_sys, blind_user, max_tokens=32768, timeout=300)
        (run_dir / "independent_blind_review_v11.md").write_text(blind_md.strip() + "\n", encoding="utf-8")
        blind_summary = {
            "prompt_tokens": b_usage.get("prompt_tokens"),
            "completion_tokens": b_usage.get("completion_tokens"),
            "elapsed_s": b_usage.get("elapsed_s"),
            "chars": len(blind_md),
        }
        print("BLIND_REVIEW:", json.dumps(blind_summary, ensure_ascii=False), flush=True)

    summary = {
        "model": model,
        "concurrency": workers,
        "wall_elapsed_s": wall_elapsed_s,
        "sections": telemetry,
        "total_prompt_tokens": sum(t["prompt_tokens"] or 0 for t in telemetry),
        "total_completion_tokens": sum(t["completion_tokens"] or 0 for t in telemetry),
        "total_elapsed_s": round(sum(t["elapsed_s"] or 0 for t in telemetry), 2),
        "cited_codes_count": len(cited_codes),
        "gate_ok": gate_rep["ok"],
        "hard_fail_count": gate_rep["hard_fail_count"],
        "blind_review": blind_summary,
    }
    (run_dir / "v11_run_summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    print("V11_RUN_SUMMARY:", json.dumps(summary, ensure_ascii=False), flush=True)
    return 0 if gate_rep["ok"] else 2


if __name__ == "__main__":
    raise SystemExit(main())
