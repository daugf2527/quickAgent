#!/usr/bin/env python3
"""Multi-expert intact-skill parallel review panel orchestrator for eng_14ju.

Design principles:
- NEVER edits, patches, or merges third-party upstream skill files under vendor_skills/.
- Each seat runs in its own isolated QuickAgent session with its intact native skill body.
- `cn_specialized` auto-matches up to `max_matched` intact files via upstream YAML `keywords`.
- Authoritative standard validity is checked AFTER all seats finish via rag-go
  `POST /api/v1/standards/check-batch` (catching stale upstream refs without editing them).
- Synthesis (`panel_chair`) only deduplicates and attributes findings; it never invents defects.
"""
from __future__ import annotations

import argparse
import concurrent.futures
import json
import re
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
VENDOR_DIR = HERE / "vendor_skills"
MANIFEST_PATH = VENDOR_DIR / "MANIFEST.json"
SUPPLEMENT_PATH = HERE / "14ju_panel_supplement" / "SKILL.md"
FRONTMATTER_KEYWORDS_RE = re.compile(r"keywords:\s*\[([^\]]+)\]")


def _http_json(
    url: str,
    body: dict[str, Any] | None = None,
    *,
    method: str = "GET",
    timeout: int = 30,
    no_proxy: bool = True,
) -> dict[str, Any] | list[Any]:
    data = json.dumps(body, ensure_ascii=False).encode("utf-8") if body is not None else None
    headers = {"Content-Type": "application/json"} if body is not None else {}
    req = urllib.request.Request(url, data=data, headers=headers, method=method)
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({})) if no_proxy else urllib.request.build_opener()
    with opener.open(req, timeout=timeout) as resp:
        return json.loads(resp.read().decode("utf-8"))


def _delete_session(qa_api: str, tid: str) -> str:
    for attempt in range(4):
        try:
            req = urllib.request.Request(f"{qa_api}/agent/sessions/{tid}", method="DELETE")
            opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
            with opener.open(req, timeout=20) as resp:
                return f"del_{resp.status}"
        except urllib.error.HTTPError as exc:
            if exc.code == 409 and attempt < 3:
                time.sleep(3)
                continue
            return f"http_{exc.code}"
        except Exception as exc:
            return f"err_{type(exc).__name__}"
    return "skipped"


def _parse_frontmatter_keywords(md_text: str) -> list[str]:
    if not md_text.startswith("---"):
        return []
    parts = md_text.split("---", 2)
    if len(parts) < 3:
        return []
    m = FRONTMATTER_KEYWORDS_RE.search(parts[1])
    if not m:
        return []
    raw = m.group(1)
    return [tok.strip().strip('"').strip("'") for tok in raw.split(",") if tok.strip().strip('"').strip("'")]


def _extract_doc_overview_local(docx_path: Path) -> str:
    inspect_py = HERE / "docx_inspect.py"
    if not inspect_py.is_file():
        return ""
    import subprocess
    proc = subprocess.run(
        [
            sys.executable,
            str(inspect_py),
            "--mode",
            "overview",
            "--include-text",
            "false",
            "--include-tables",
            "false",
            str(docx_path),
        ],
        capture_output=True,
        text=True,
        timeout=60,
        check=False,
    )
    if proc.returncode != 0:
        print(f"[WARN] docx_inspect overview failed rc={proc.returncode}: {proc.stderr[:240]}", file=sys.stderr)
        return ""
    try:
        data = json.loads(proc.stdout)
    except json.JSONDecodeError:
        return ""
    chunks: list[str] = [docx_path.name]
    for item in data.get("outline") or []:
        if isinstance(item, dict):
            chunks.append(str(item.get("title") or item.get("text") or ""))
    for item in data.get("table_index") or []:
        if isinstance(item, dict):
            chunks.append(str(item.get("title") or ""))
            chunks.append(str(item.get("header") or ""))
    for k in ("key_sections",):
        if data.get(k):
            chunks.append(json.dumps(data[k], ensure_ascii=False))
    return "\n".join(chunks)


def _extract_doc_full_text(docx_path: Path) -> str:
    import zipfile

    try:
        with zipfile.ZipFile(docx_path) as zf:
            xml = zf.read("word/document.xml").decode("utf-8", "ignore")
    except Exception:
        return ""
    return "".join(re.findall(r"<w:t(?:\s[^>]*)?>(.*?)</w:t>", xml, re.S))


def _auto_match_specialized(
    spec_dir: Path,
    heading_text: str,
    full_text: str,
    max_matched: int = 3,
) -> list[tuple[str, int, list[str]]]:
    scored: list[tuple[tuple[int, int, int, int], str, list[str]]] = []
    hay_full = full_text or heading_text
    for p in sorted(spec_dir.glob("*.md")):
        if p.name.startswith("_"):
            continue
        text = p.read_text(encoding="utf-8")
        kws = _parse_frontmatter_keywords(text)
        fm = text.split("---", 2)[1] if text.startswith("---") and len(text.split("---", 2)) >= 3 else ""
        sm = re.search(r'scheme_type:\s*"([^"]+)"', fm)
        core = re.sub(r"(工程|作业|安装)$", "", sm.group(1) if sm else p.stem)
        head_hits = [kw for kw in kws if kw and kw in heading_text]
        core_head = heading_text.count(core) if core else 0
        body_hits = [kw for kw in kws if kw and kw in hay_full]
        body_freq = sum(min(hay_full.count(kw), 20) for kw in body_hits)
        if head_hits or body_hits:
            rank_key = (len(head_hits), core_head, len(body_hits), body_freq)
            hits = list(dict.fromkeys(head_hits + body_hits))
            scored.append((rank_key, p.name, hits))
    scored.sort(key=lambda x: (x[0], x[1]), reverse=True)
    return [(name, key[0] * 100 + key[1] * 25 + key[3], hits) for key, name, hits in scored[:max_matched]]


def _wrap_seat_prompt(
    *,
    docx_rel: str,
    as_of_date: str,
    seat_title: str,
    seat_upstream: str,
    skill_blocks: list[tuple[str, str]],
) -> str:
    header = (
        f"你现在担任多专家会审组中的「{seat_title}」（来源：{seat_upstream}）。\n"
        f"请以报审基准日 `{as_of_date}` 只读盲审专项施工方案 `{docx_rel}`"
        "（**只读审查，严禁调用 `修订Word文档`，严禁运行外部脚本**，严禁猜测或编造原文/工具未核实的内容）：\n"
        f"1) 首调 `十四局工程.读取Word文档`（传 `input_docx: \"{docx_rel}\"`, `mode: \"overview\"`, `as_of_date: \"{as_of_date}\"`, `check_standards: true`），再按 `key_sections` / `table_index` / `search` 精准调 `mode: \"detail\"` 精读关键章节与表格；\n"
        "2) 按需调用 `检索知识库`（先调一次 `action: \"libraries\"`）或 `查询知识图谱` 复核强条替代关系；\n"
        "3) 严格遵循下方 `<UPSTREAM_SKILL_INTACT>` 原装技能方法执行独立审查（忽略本环境不存在的外部脚本或 `ima_mcp` 路径，直接用本平台工具替代，**保持该技能自身视角、判断逻辑和输出结构，不要自行改成别的技能风格**）。\n\n"
        "<UPSTREAM_SKILL_INTACT>\n"
    )
    body = "\n\n---\n\n".join(f"<!-- intact source: {src} -->\n{txt}" for src, txt in skill_blocks)
    return header + body + "\n</UPSTREAM_SKILL_INTACT>\n"


def _run_qa_session(
    qa_api: str,
    workspace: str,
    model: str,
    prompt: str,
    timeout_s: int,
    seat_id: str,
) -> dict[str, Any]:
    t0 = time.time()
    tid = None
    try:
        sess = _http_json(f"{qa_api}/agent/sessions", {"workspace": workspace}, method="POST", timeout=20)
        assert isinstance(sess, dict)
        tid = str(sess.get("task_id") or sess.get("id") or "")
        _http_json(
            f"{qa_api}/agent/tasks/{tid}/messages",
            {"prompt": prompt, "model": model, "permission_mode": "full_access"},
            method="POST",
            timeout=45,
        )
        status = "running"
        while time.time() - t0 < timeout_s:
            time.sleep(5)
            task = _http_json(f"{qa_api}/agent/tasks/{tid}", timeout=20)
            if isinstance(task, dict):
                status = str(task.get("status") or (task.get("task") or {}).get("status") or "")
            if status in ("completed", "failed", "cancelled", "interrupted", "error"):
                break
        elapsed = round(time.time() - t0, 2)
        ev_raw = _http_json(f"{qa_api}/agent/tasks/{tid}/events", timeout=60)
        events = ev_raw if isinstance(ev_raw, list) else (ev_raw.get("events") or ev_raw.get("items") or [])
        tools: list[str] = []
        tool_errors: list[dict[str, str]] = []
        assistants: list[str] = []
        calls: dict[str, str] = {}
        for ev in events:
            if not isinstance(ev, dict):
                continue
            kind = str(ev.get("type") or ev.get("kind") or "")
            d = ev.get("data") or ev.get("payload") or {}
            if kind == "tool/call":
                nm = str(d.get("name") or d.get("tool") or "unknown")
                tools.append(nm)
                cid = d.get("callId") or d.get("call_id") or d.get("id")
                if cid:
                    calls[str(cid)] = nm
            elif kind == "tool/result":
                msg = d.get("message") or d
                if isinstance(msg, dict) and (msg.get("isError") or d.get("is_error") or d.get("error")):
                    cid = str(msg.get("toolCallId") or d.get("callId") or d.get("call_id") or "")
                    tool_errors.append({"tool": calls.get(cid, "unknown"), "snippet": json.dumps(msg, ensure_ascii=False)[:240]})
            elif kind == "assistant/message":
                msg = d.get("message") or d
                content = msg.get("content") if isinstance(msg, dict) else d.get("text")
                if isinstance(content, list):
                    content = "".join(str(x.get("text") or "") for x in content if isinstance(x, dict))
                if content:
                    assistants.append(str(content))
        res: dict[str, Any] = {
            "seat_id": seat_id,
            "task_id": tid,
            "status": status,
            "elapsed_s": elapsed,
            "tool_count": len(tools),
            "tools_called": tools,
            "tool_error_count": len(tool_errors),
            "tool_errors": tool_errors[:5],
            "answer": assistants[-1] if assistants else "",
        }
    except Exception as exc:
        res = {
            "seat_id": seat_id,
            "task_id": tid,
            "status": "exception",
            "error": repr(exc),
            "elapsed_s": round(time.time() - t0, 2),
            "tool_count": 0,
            "tool_error_count": 0,
            "answer": "",
        }
    finally:
        if tid:
            res["cleanup"] = _delete_session(qa_api, tid)
    return res


def _verify_standards_via_rag(rag_url: str, seat_results: list[dict[str, Any]], as_of_date: str) -> dict[str, Any]:
    # Let rag-go's single-source-of-truth grammar parse all standard citations in seat outputs
    texts: list[str] = []
    for r in seat_results:
        ans = r.get("answer") or ""
        if not ans:
            continue
        # Chunk gently to stay well within request limits while preserving full lines
        for i in range(0, len(ans), 3500):
            texts.append(ans[i : i + 3500])
    if not texts:
        return {"error": "no seat text to verify"}
    payload = {"texts": texts, "as_of_date": as_of_date}
    try:
        resp = _http_json(f"{rag_url.rstrip('/')}/api/v1/standards/check-batch", payload, method="POST", timeout=30)
        return resp if isinstance(resp, dict) else {"raw": resp}
    except Exception as exc:
        return {"error": f"rag-go check-batch failed: {exc!r}"}


def _build_synthesis_prompt(
    *,
    docx_rel: str,
    as_of_date: str,
    seat_results: list[dict[str, Any]],
    matched_specs: list[tuple[str, int, list[str]]],
    rag_audit: dict[str, Any],
) -> str:
    compact_rag = {
        k: rag_audit.get(k)
        for k in (
            "abolished_alerts",
            "prefix_mismatch_alerts",
            "upcoming_notices",
            "regulation_alerts",
            "duplicate_regulation_alerts",
            "unmatched_codes",
        )
        if k in rag_audit
    }
    sections: list[str] = []
    for r in seat_results:
        ans = (r.get("answer") or "").strip()
        if not ans:
            sections.append(f"### 专席 `{r['seat_id']}`（{r.get('title','')}）— 状态：{r.get('status')}（无输出）")
            continue
        sections.append(
            f"### 专席 `{r['seat_id']}`（{r.get('title','')} | 来源：{r.get('upstream','')} | 耗时：{r.get('elapsed_s')}s | 工具：{r.get('tool_count')}）\n\n{ans}"
        )
    seats_blob = "\n\n========================================\n\n".join(sections)
    match_note = ", ".join(f"{n}(score={s}, hits={h})" for n, s, h in matched_specs) if matched_specs else "无"
    return (
        "你是水电十四局多专家会审主席（**只做汇总、去重、标注来源与冲突校验，严禁调用任何工具，严禁新增各专席未提到的缺陷，严禁编造条款号**）。\n"
        f"本次会审对象：`{docx_rel}`，报审基准日：`{as_of_date}`，专项席自动匹配文件：`{match_note}`。\n\n"
        "请严格基于下方各**原装独立专席**的审查输出 + **`rag-go` 实时台账复核结果**，生成一份结构清晰、无重复废话的《多专家原装会审综合意见书》：\n"
        "1. **会审总结论**（通过 / 修改后通过 / 修改后复审 / 不通过）及 **按“晚发现代价/安全致命度”排序的「不过会必改清单」**（每条标明来源专席标签，如 `[breeze-general]` `[weida]` `[constructelligence]` `[scheme-specialized]` `[venilanet]` `[14ju-supplement]`）；\n"
        "2. **多席共识重大缺陷**（≥2 席独立命中，最稳实锤）；\n"
        "3. **单席独抓高危/隐蔽缺陷**（仅 1 席挖出但证据扎实的问题，尤其是签字/试验前置/拉筋或尺寸对账/禁用淘汰工艺/自然通风违强标/氧气呼吸器/毒气浓度/效力倒置/200kW负荷/错车位等）；\n"
        "4. **编制依据与法规全量复核表**（合并各席检出的废止、前缀错配、过渡期跨浇筑窗口、行政令/重引错号，统一以下方 `rag-go` 实时台账为准）；\n"
        "5. **上游技能过期引用拦截 / 专席分歧 / 待核实清单**（若某个专席引用的旧标准被 `rag-go` 判定废止/替代，如旧版 `JGJ 46-2005`，须单列标注「已被台账拦截，以现行版为准」；对未获原文佐证的数值条款显式标「待核实」）。\n\n"
        "## `rag-go` 实时台账复核 JSON（唯一权威口径）\n```json\n"
        + json.dumps(compact_rag, ensure_ascii=False, indent=2)[:12000]
        + "\n```\n\n## 各原装专席完整独立意见\n\n"
        + seats_blob
    )


def build_panel_jobs(
    *,
    docx_rel: str,
    as_of_date: str,
    doc_overview_text: str,
    doc_full_text: str = "",
    include_numeric: bool = True,
    include_supplement: bool = True,
) -> tuple[list[dict[str, Any]], list[tuple[str, int, list[str]]]]:
    manifest = json.loads(MANIFEST_PATH.read_text(encoding="utf-8"))
    jobs: list[dict[str, Any]] = []
    matched_specs: list[tuple[str, int, list[str]]] = []

    for seat in manifest["seats"]:
        if not seat.get("default_on") and not (include_numeric and seat["id"] == "intl_numeric"):
            continue
        skill_blocks: list[tuple[str, str]] = []
        for rel in seat.get("files") or []:
            p = VENDOR_DIR / rel
            skill_blocks.append((rel, p.read_text(encoding="utf-8")))
        if seat.get("auto_match_dir"):
            spec_dir = VENDOR_DIR / seat["auto_match_dir"]
            matched_specs = _auto_match_specialized(
                spec_dir,
                doc_overview_text,
                doc_full_text,
                int(seat.get("max_matched", 3)),
            )
            for nm, _score, _hits in matched_specs:
                rel = f"{seat['auto_match_dir']}/{nm}"
                skill_blocks.append((rel, (VENDOR_DIR / rel).read_text(encoding="utf-8")))
        jobs.append(
            {
                "id": seat["id"],
                "title": seat["title"],
                "upstream": f"{seat['upstream']} ({seat['version']})",
                "prompt": _wrap_seat_prompt(
                    docx_rel=docx_rel,
                    as_of_date=as_of_date,
                    seat_title=seat["title"],
                    seat_upstream=seat["upstream"],
                    skill_blocks=skill_blocks,
                ),
            }
        )

    if include_supplement and SUPPLEMENT_PATH.is_file():
        jobs.append(
            {
                "id": "ent_14ju_supplement",
                "title": "十四局地下洞室企业补充席",
                "upstream": "internal:eng_14ju/14ju_panel_supplement",
                "prompt": _wrap_seat_prompt(
                    docx_rel=docx_rel,
                    as_of_date=as_of_date,
                    seat_title="十四局地下洞室企业补充席",
                    seat_upstream="internal:eng_14ju/14ju_panel_supplement",
                    skill_blocks=[("14ju_panel_supplement/SKILL.md", SUPPLEMENT_PATH.read_text(encoding="utf-8"))],
                ),
            }
        )
    return jobs, matched_specs


def main() -> int:
    ap = argparse.ArgumentParser(description="Run intact-skill parallel multi-expert plan review panel.")
    ap.add_argument("--qa-api", default="http://127.0.0.1:19002")
    ap.add_argument("--rag-url", default="http://127.0.0.1:8082")
    ap.add_argument("--workspace", required=True)
    ap.add_argument("--input-docx", required=True, help="Relative path inside workspace")
    ap.add_argument("--local-docx", default="", help="Optional local path to extract overview keywords before dispatch")
    ap.add_argument("--as-of-date", required=True, help="YYYY-MM-DD")
    ap.add_argument("--model", default="deepseek-v4.1-flash")
    ap.add_argument("--max-workers", type=int, default=3)
    ap.add_argument("--seat-timeout", type=int, default=480)
    ap.add_argument("--include-numeric", action="store_true")
    ap.add_argument("--no-supplement", action="store_true")
    ap.add_argument("--out-dir", required=True)
    ap.add_argument("--dry-run", action="store_true")
    args = ap.parse_args()

    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    t_wall = time.time()

    overview_text = ""
    full_text = ""
    doc_cand = Path(args.local_docx) if args.local_docx else (Path(args.workspace) / args.input_docx)
    if doc_cand.is_file():
        overview_text = _extract_doc_overview_local(doc_cand)
        full_text = _extract_doc_full_text(doc_cand)

    jobs, matched_specs = build_panel_jobs(
        docx_rel=args.input_docx,
        as_of_date=args.as_of_date,
        doc_overview_text=overview_text,
        doc_full_text=full_text,
        include_numeric=args.include_numeric,
        include_supplement=not args.no_supplement,
    )

    if args.dry_run:
        summary = {
            "dry_run": True,
            "matched_specialized": matched_specs,
            "seats": [{"id": j["id"], "title": j["title"], "upstream": j["upstream"], "prompt_chars": len(j["prompt"])} for j in jobs],
        }
        print(json.dumps(summary, ensure_ascii=False, indent=2))
        return 0

    print(f"[PANEL] dispatching {len(jobs)} intact seats (max_workers={args.max_workers}), matched_specs={matched_specs}", flush=True)
    results_by_id: dict[str, dict[str, Any]] = {}
    with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, args.max_workers)) as ex:
        fut_map = {
            ex.submit(_run_qa_session, args.qa_api, args.workspace, args.model, j["prompt"], args.seat_timeout, j["id"]): j
            for j in jobs
        }
        for fut in concurrent.futures.as_completed(fut_map):
            j = fut_map[fut]
            r = fut.result()
            r["title"] = j["title"]
            r["upstream"] = j["upstream"]
            results_by_id[j["id"]] = r
            print(
                f"[SEAT] {r['seat_id']:22s} status={r['status']} elapsed={r.get('elapsed_s')}s tools={r.get('tool_count')} errs={r.get('tool_error_count')} ans={len(r.get('answer',''))} cleanup={r.get('cleanup')}",
                flush=True,
            )

    seat_results = [results_by_id[j["id"]] for j in jobs]
    seats_wall_s = round(time.time() - t_wall, 2)

    print("[PANEL] running deterministic rag-go check-batch gate...", flush=True)
    rag_audit = _verify_standards_via_rag(args.rag_url, seat_results, args.as_of_date)

    print("[PANEL] running tool-free synthesis chair...", flush=True)
    synth_prompt = _build_synthesis_prompt(
        docx_rel=args.input_docx,
        as_of_date=args.as_of_date,
        seat_results=seat_results,
        matched_specs=matched_specs,
        rag_audit=rag_audit,
    )
    chair = _run_qa_session(args.qa_api, args.workspace, args.model, synth_prompt, 240, "panel_chair")
    total_wall_s = round(time.time() - t_wall, 2)
    print(f"[CHAIR] status={chair['status']} elapsed={chair.get('elapsed_s')}s ans={len(chair.get('answer',''))} total_wall={total_wall_s}s", flush=True)

    payload = {
        "input_docx": args.input_docx,
        "as_of_date": args.as_of_date,
        "model": args.model,
        "matched_specialized": matched_specs,
        "seats_wall_s": seats_wall_s,
        "total_wall_s": total_wall_s,
        "seats": seat_results,
        "rag_audit_summary": {
            k: len(rag_audit.get(k) or []) if isinstance(rag_audit.get(k), list) else rag_audit.get(k)
            for k in (
                "abolished_alerts",
                "related_abolished_alerts",
                "prefix_mismatch_alerts",
                "upcoming_notices",
                "regulation_alerts",
                "duplicate_regulation_alerts",
                "unmatched_codes",
                "error",
            )
            if k in rag_audit
        },
        "rag_audit": rag_audit,
        "chair": chair,
    }
    (out_dir / "panel_raw.json").write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")

    report_md = chair.get("answer") or ""
    if not report_md:
        report_md = "# 汇总席未返回正文，保留各原装专席原始意见\n\n" + "\n\n---\n\n".join(
            f"## {r['seat_id']} ({r.get('title','')})\n\n{r.get('answer','')}" for r in seat_results
        )
    (out_dir / "panel_report.md").write_text(report_md, encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
