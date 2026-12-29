#!/usr/bin/env python3
"""Generic automatic Chapter-4 V13 spec generator (zero project/standard hardcoding).

Transforms any project's `ingest/` directory (produced by `ingest_upstream.py` +
`search_ingested.py`) into a validated `ch4_v13_spec.json` consumable by
`run_ch4_v13_proto.py`:
  1. Discovers all `.xlsx` workbooks in `materials_catalog.json` (or `--materials-dir`)
     and runs `render_source_tables.py` deterministically via a Python interpreter
     that has `openpyxl` installed.
  2. Discovers all desensitized style exemplars under `references/exemplars/` on disk.
  3. Sends a compact, indexed catalog (file IDs `F1..Fn`, table IDs `tbl_01..tbl_k`,
     version conflicts, unprovided referenced docs, dynamic CAD subparts, exemplar IDs)
     to the configured LLM in ONE bounded JSON planning call.
  4. Deterministically resolves every `file_id`, `table_id`, and `exemplar_id` back
     to real paths/IDs (dropping any hallucinated ID), writes `must_cover.json`,
     `forbidden_terms.json`, and `ch4_v13_spec.json`.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import contextlib
import json
import re
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

SCRIPT_DIR = Path(__file__).resolve().parent
PLAN_ROOT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import plan_dag  # noqa: E402
import run_ch4_v11_ab as base_runner  # noqa: E402

JSON_FENCE_RE = re.compile(r"```(?:json)?\s*(\{.*\})\s*```", re.DOTALL)
GENERIC_TITLE_SUFFIX_RE = re.compile(
    r"(?:开挖支护|施工技术|专项施工|施工|专项)?(?:方案|设计|说明|报告).*$"
)
TITLE_SPLIT_RE = re.compile(r"[（()）\[\]【】、，,；;：:\s/]+")


def pick_python_with(module_name: str) -> str:
    """Find an available Python interpreter that can import `module_name`."""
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
    if not isinstance(data, dict):
        raise ValueError("Planner output is not a JSON object")
    return data


def _derive_target_keywords(title: str, explicit: str) -> List[str]:
    if explicit.strip():
        return [x.strip() for x in explicit.split(",") if x.strip()]
    cleaned = GENERIC_TITLE_SUFFIX_RE.sub("", title.strip()).strip()
    # Keep distinct meaningful segments (2-12 chars) from the tail (structure name)
    parts = [p for p in TITLE_SPLIT_RE.split(cleaned) if len(p) >= 2]
    kws: List[str] = []
    if parts:
        # Remove leading province/station qualifiers by keeping tail terms & any 2-6 char core noun
        tail = parts[-1]
        if len(tail) > 6:
            # e.g. 某抽水蓄能电站引水竖井 -> 引水竖井
            m = re.search(r"(?:电站|工程|项目|标段|工区|厂房|标)(.{2,10})$", tail)
            if m and m.group(1):
                kws.append(m.group(1).strip())
        else:
            kws.append(tail)
    return list(dict.fromkeys(kws))


def _discover_exemplars(exemplars_root: Path) -> List[Dict[str, str]]:
    if not exemplars_root.is_dir():
        return []
    out: List[Dict[str, str]] = []
    for p in sorted(exemplars_root.rglob("*.md")):
        rel = p.relative_to(exemplars_root).as_posix()
        first_lines = []
        for ln in p.read_text(encoding="utf-8", errors="ignore").splitlines():
            s = ln.strip()
            if s:
                first_lines.append(s)
            if len(first_lines) >= 2:
                break
        out.append({
            "id": rel,
            "path": str(p),
            "preview": " / ".join(first_lines)[:120],
        })
    return out


def _collect_xlsx_files(catalog: Dict[str, Any], materials_dir: Optional[Path]) -> List[Path]:
    found: List[Path] = []
    seen = set()
    for entry in catalog.get("files") or []:
        if str(entry.get("ext") or "").lower() not in (".xlsx", ".xlsm"):
            continue
        raw_p = str(entry.get("path") or "").strip()
        if raw_p:
            p = Path(raw_p)
            if p.is_file() and str(p.resolve()) not in seen:
                seen.add(str(p.resolve()))
                found.append(p)
        elif materials_dir and entry.get("rel"):
            p = materials_dir / str(entry["rel"])
            if p.is_file() and str(p.resolve()) not in seen:
                seen.add(str(p.resolve()))
                found.append(p)
    if not found and materials_dir and materials_dir.is_dir():
        for p in sorted(materials_dir.rglob("*.xlsx")):
            rp = str(p.resolve())
            if rp not in seen and not p.name.startswith("~$"):
                seen.add(rp)
                found.append(p)
    return found


def _run_render_source_tables(
    xlsx_files: List[Path],
    run_dir: Path,
    target_keywords: List[str],
    foreign_keywords: List[str],
) -> Tuple[str, str, Dict[str, Any]]:
    out_md = run_dir / "tables_rendered.md"
    out_json = run_dir / "table_facts.json"
    if not xlsx_files:
        out_md.write_text("", encoding="utf-8")
        empty = {
            "sources": [],
            "target_keywords": target_keywords,
            "foreign_keywords": foreign_keywords,
            "block_count": 0,
            "excluded_blocks": [],
            "blocks": [],
        }
        out_json.write_text(json.dumps(empty, ensure_ascii=False, indent=2), encoding="utf-8")
        return str(out_md), str(out_json), empty

    py_exe = pick_python_with("openpyxl")
    cmd = [py_exe, str(SCRIPT_DIR / "render_source_tables.py")]
    for xp in xlsx_files:
        cmd += ["--xlsx", str(xp)]
    cmd += ["--out-md", str(out_md), "--out-json", str(out_json)]
    if target_keywords:
        cmd += ["--target-keywords", ",".join(target_keywords)]
    if foreign_keywords:
        cmd += ["--foreign-keywords", ",".join(foreign_keywords)]
    res = subprocess.run(cmd, capture_output=True, text=True, check=False)
    if res.returncode != 0:
        raise RuntimeError(
            f"render_source_tables.py failed (rc={res.returncode}): {res.stderr[-800:] or res.stdout[-800:]}"
        )
    facts = json.loads(out_json.read_text(encoding="utf-8"))
    return str(out_md), str(out_json), facts


def _build_file_index(
    catalog: Dict[str, Any], ingest_dir: Path
) -> Tuple[Dict[str, Dict[str, Any]], List[Dict[str, Any]]]:
    extracted_dir = ingest_dir / "extracted"
    by_id: Dict[str, Dict[str, Any]] = {}
    prompt_rows: List[Dict[str, Any]] = []
    idx = 0
    for entry in catalog.get("files") or []:
        parts = [
            extracted_dir / Path(p).name
            for p in (entry.get("extracted_parts") or [])
            if (extracted_dir / Path(p).name).is_file()
        ]
        if not parts:
            continue
        idx += 1
        fid = f"F{idx}"
        superseded_by = entry.get("superseded_by") or ""
        by_id[fid] = {
            "rel": entry.get("rel") or parts[0].name,
            "parts": parts,
            "chars": int(entry.get("chars") or 0),
            "authority_tier": int(entry.get("authority_tier") or 3),
            "superseded_by": superseded_by,
        }
        row: Dict[str, Any] = {
            "id": fid,
            "rel": str(entry.get("rel") or "")[:140],
            "tier": int(entry.get("authority_tier") or 3),
            "cat": str(entry.get("category") or "")[:40],
            "ext": entry.get("ext") or "",
            "chars": int(entry.get("chars") or 0),
            "parts_n": len(parts),
        }
        if superseded_by:
            row["superseded_by"] = str(superseded_by)[:100]
        if entry.get("partial_superseded_by"):
            row["partial_superseded_by"] = str(entry["partial_superseded_by"])[:100]
        titles = [str(t)[:60] for t in (entry.get("drawing_titles") or [])[:6]]
        if titles:
            row["drawings"] = titles
        tbls = [str(t)[:50] for t in (entry.get("tables") or [])[:6]]
        if tbls:
            row["tables"] = tbls
        secs = [
            str(s.get("title") or "")[:40]
            for s in (entry.get("sections") or [])[:8]
            if isinstance(s, dict) and s.get("title")
        ]
        if secs:
            row["sections"] = secs
        prompt_rows.append(row)
    return by_id, prompt_rows


def _build_table_summary(table_facts: Dict[str, Any], max_blocks: int = 80) -> List[Dict[str, Any]]:
    rows: List[Dict[str, Any]] = []
    for b in (table_facts.get("blocks") or [])[:max_blocks]:
        sample_rows: List[str] = []
        md_lines = [ln.strip() for ln in str(b.get("markdown") or "").splitlines() if ln.strip().startswith("|")]
        # Skip header + separator lines
        for ln in md_lines[2:4]:
            sample_rows.append(ln[:100].replace('"', "'"))
        rows.append({
            "id": b.get("block_id"),
            "file": str(b.get("source_file") or "")[:60],
            "sheet": str(b.get("sheet") or "")[:40],
            "title": str(b.get("title") or "")[:60],
            "headers": [str(h)[:24] for h in (b.get("headers") or [])[:12]],
            "rows": b.get("row_count"),
            "sample_rows": sample_rows,
            "scope_warning": str(b.get("scope_warning") or "")[:100] or None,
            "anomalies_n": len(b.get("anomalies") or []),
        })
    return rows


def _sanitize_slug(raw: str, fallback: str) -> str:
    s = re.sub(r"[^A-Za-z0-9_-]+", "_", (raw or "").strip()).strip("_")
    return s[:48] or fallback


def _short_doc_label(rel: str) -> str:
    stem = Path(str(rel or "")).stem.strip()
    stem = re.sub(r"\.(?:pdf|dwg|dxf|docx|xlsx)$", "", stem, flags=re.IGNORECASE)
    stem = re.sub(r"-\d{4}-\d{2}-\d{2}.*$", "", stem)
    return stem[:36] or "原件"


def _scrub_internal_file_ids(text: str, file_map: Dict[str, Dict[str, Any]]) -> str:
    """Resolve accidental planner references like `(F17)` or `按F14` back to real document names."""
    if not text or "F" not in text:
        return text
    # Drop parenthetical tags like （F17） / (F3)
    out = re.sub(
        r"[（(]\s*(F\d{1,3})\s*[）)]",
        lambda m: "" if m.group(1) in file_map else m.group(0),
        text,
    )
    # If Fxx precedes a real document name tail (e.g. `F18模拟砂浆...`), simply drop the prefix tag
    # Otherwise replace bare `F14` with `《真实文件名》`
    def _repl_bare(m: re.Match) -> str:
        fid = m.group(1)
        if fid not in file_map:
            return m.group(0)
        after = out[m.end() : m.end() + 8]
        # Keep genuine engineering terms like `F3断层` / `F150`
        if after and re.match(r"^(?:断层|断裂|抗冻|级|标号|区|MPa|m\b|mm\b)", after):
            return m.group(0)
        # If directly followed by Chinese document name chars, drop bare prefix to avoid `《X》X` stutter
        if after and re.match(r"^[\u4e00-\u9fff]{2}", after):
            if any(k in after for k in ("复核", "执行", "核对", "控制", "定位", "施工", "办理", "组织", "为准", "确定")):
                return f"《{_short_doc_label(file_map[fid]['rel'])}》"
            return ""
        return f"《{_short_doc_label(file_map[fid]['rel'])}》"

    out = re.sub(r"(?<![A-Za-z0-9])(F\d{1,3})(?![A-Za-z0-9])", _repl_bare, out)
    return re.sub(r"[ \t]{2,}", " ", out).strip()


def _build_shared_facts(
    title: str,
    as_of_date: str,
    resolved_sections: List[Dict[str, Any]],
    file_map: Dict[str, Dict[str, Any]],
    table_facts: Dict[str, Any],
    base_url: str,
    api_key: str,
    model: str,
) -> Dict[str, Any]:
    """Extract one chapter-wide authoritative facts & conflicts lock from top-tier sources."""
    # Collect unique source paths ranked by authority_tier (CAD/final drawings & design specs first)
    path_tier: Dict[str, Tuple[int, int, str, List[str]]] = {}
    for finfo in file_map.values():
        if finfo.get("superseded_by"):
            continue
        rel = str(finfo.get("rel") or "")
        tier = int(finfo.get("authority_tier") or 3)
        is_cad_bonus = 0 if rel.lower().endswith((".dwg", ".dxf")) or "设计" in rel or "平面布置" in rel else 1
        for pp in finfo.get("parts") or []:
            path_tier[str(pp)] = (tier, is_cad_bonus, rel, [])

    used_order: List[str] = []
    for sec in resolved_sections:
        for src in sec.get("sources") or []:
            p = str(src.get("path") or "")
            if p not in path_tier:
                continue
            tier, bonus, rel, kws = path_tier[p]
            for kw in src.get("keywords") or []:
                if kw not in kws and len(kws) < 10:
                    kws.append(kw)
            path_tier[p] = (tier, bonus, rel, kws)
            if p not in used_order:
                used_order.append(p)

    def _sf_rank(p: str) -> Tuple[int, int, int, int]:
        tier, bonus, rel, _kws = path_tier[p]
        is_key_ledger = 0 if any(k in rel for k in ("设备清单", "工程量", "界区", "技术要求", "技术方案")) else 1
        return (tier, is_key_ledger, bonus, used_order.index(p))

    ranked = sorted(used_order, key=_sf_rank)[:10]

    excerpts: List[str] = []
    for p in ranked:
        tier, _bonus, rel, kws = path_tier[p]
        kws_aug = list(dict.fromkeys(list(kws) + ["设备", "清单", "界区", "业主", "负责", "标高", "池深", "工程量"]))[:14]
        seg = base_runner.slice_source_excerpt(Path(p), kws_aug, max_chars=2800, full_if_under=3000)
        excerpts.append(f"### 原件：{Path(rel).name}（tier={tier}）\n{seg}")

    bound_tids = {tid for s in resolved_sections for tid in (s.get("table_ids") or [])}
    tbl_lines: List[str] = []
    for b in table_facts.get("blocks") or []:
        if b.get("block_id") in bound_tids:
            tbl_lines.append(
                f"- {b.get('block_id')} {b.get('title')}（{b.get('source_file')}）："
                f"rows={b.get('row_count')}, anomalies={len(b.get('anomalies') or [])}"
            )

    sys_p = (
        "你是工程总工级证据仲裁员（ArbGraph + PatchBoard Claim-Locked 协议）。\n"
        "请从给定最高权威原件摘录中，构建跨章节唯一强类型参数锁与责任台账，特别区分**站别、设备类别（永久工艺设备 vs 施工机械）、土建/机电界区责任主体、冲突易发参数**以及**不同原件之间的矛盾**。\n"
        "只输出一个合法 JSON 对象：\n"
        "{\n"
        '  "facts": [{"item": "参数名", "value": "唯一锁定值（带单位）", "source": "真实文件名"}],\n'
        '  "parameters": [{"param_id": "p_env_class", "category": "concrete|rebar|scaffold|safety_voltage|water_test|elevation|scale|lifting|other", "name": "参数名", "value": "唯一锁定值或待设计确认", "unit": "单位或空串", "scope": "适用部位/站别", "source": "真实文件名", "status": "locked|unresolved"}],\n'
        '  "equipment_ledger": [{"site": "所属站别/部位（未写则写通用）", "name": "原件准确设备名（严禁合并不同功能设备）", "spec": "关键型号/参数", "unit": "单位", "qty": "原件精确数量或待核", "category": "permanent|construction", "source": "真实文件名"}],\n'
        '  "scope_matrix": [{"work_package": "工程/界面包名（如土建结构、防雷接地、设备供货安装、管路调试）", "responsible": "业主|本标|联合|待定", "boundary": "界区起止说明", "source": "真实文件名"}],\n'
        '  "conflicts": [{"item": "冲突参数名或界区冲突", "values": ["值A（文件名A）", "值B（文件名B）"], "chosen": "唯一暂定口径；无法判定时必须写 待设计确认", "status": "resolved|unresolved", "reason": "判定依据（如终版CAD优先于方案文本）"}]\n'
        "}\n"
        "铁律：\n"
        "1. 只摘原件中明确出现的数值与责任划分，严禁编造或凑总数（如混合搅拌器与絮凝搅拌器必须分条列出，不得合成“搅拌器总数”）。\n"
        "2. `parameters` 必须重点覆盖跨章最易打架的硬参数：环境类别、混凝土强度及抗渗等级、钢筋保护层厚度、马凳筋/止水螺栓间距、脚手架体系与安全等级、池内/潮湿处照明安全电压与动力电压、防水防腐与满水试验先后次序、设计标高/池深、关键起重吨位、处理规模。有冲突无法判定时 `value` 写 `待设计确认`、`status` 写 `unresolved`。\n"
        "3. 缺失数量或冲突无法判定时，`qty` 写 `待核`，`conflicts.chosen` 写 `待设计确认`、`status` 写 `unresolved`，不得在正文中臆测取值。\n"
        "4. `facts` 控在 10～20 条，`parameters` 控在 8～20 条，`equipment_ledger` 控在 ≤24 条关键设备，`scope_matrix` 控在 4～8 条界面划分，`conflicts` 控在 ≤10 条；每字段保持简洁短语，无冲突时 `conflicts` 置空数组。"
    )
    user_p = (
        f"方案正式全称：{title}｜报审基准日：{as_of_date}\n\n"
        "## 绑定源表概要\n" + ("\n".join(tbl_lines) if tbl_lines else "（无绑定 Excel 源表）") + "\n\n"
        "## 高权威原件摘录\n" + "\n\n".join(excerpts)[:20000]
    )
    last_exc: Optional[Exception] = None
    for attempt in range(2):
        try:
            raw, usage = base_runner.call_llm(
                base_url, api_key, model, sys_p, user_p, max_tokens=24576, temperature=0.1, timeout=240, json_mode=True
            )
            obj = _extract_json(raw)
            facts = [x for x in (obj.get("facts") or []) if isinstance(x, dict) and x.get("item") and x.get("value")]
            params = [x for x in (obj.get("parameters") or []) if isinstance(x, dict) and x.get("name")]
            eq_ledger = [x for x in (obj.get("equipment_ledger") or []) if isinstance(x, dict) and x.get("name")]
            scope_mx = [x for x in (obj.get("scope_matrix") or []) if isinstance(x, dict) and x.get("work_package")]
            conflicts = [x for x in (obj.get("conflicts") or []) if isinstance(x, dict) and x.get("item")]
            print(
                f"[SHARED_FACTS] attempt={attempt + 1} facts={len(facts)} params={len(params)} eq={len(eq_ledger)} "
                f"scope={len(scope_mx)} conflicts={len(conflicts)} elapsed={usage.get('elapsed_s')}s",
                flush=True,
            )
            return {
                "facts": facts,
                "parameters": params,
                "equipment_ledger": eq_ledger,
                "scope_matrix": scope_mx,
                "conflicts": conflicts,
            }
        except Exception as exc:
            last_exc = exc
            print(f"[SHARED_FACTS_RETRY] attempt={attempt + 1} err={exc}", flush=True)
    print(f"[SHARED_FACTS_WARN] extraction skipped: {last_exc}", flush=True)
    return {"facts": [], "parameters": [], "equipment_ledger": [], "scope_matrix": [], "conflicts": [], "error": str(last_exc)}


def _flat_catalog_titles(v: Any, limit: int = 8) -> List[str]:
    out: List[str] = []
    if isinstance(v, list):
        for item in v[:limit]:
            s = str(item.get("title") if isinstance(item, dict) else item).strip()
            if s and len(s) >= 2 and s not in out:
                out.append(s[:42])
    elif isinstance(v, dict):
        for k, val in list(v.items())[:limit]:
            s = f"{k}:{val}".strip() if val else str(k).strip()
            if s and len(s) >= 2 and s not in out:
                out.append(s[:42])
    return out


def _build_design_digest(
    catalog: Dict[str, Any], table_facts: Dict[str, Any], max_files: int = 38
) -> List[Dict[str, Any]]:
    """Compact high-signal summary of real drawing titles, doc sections, and Excel table headers."""
    files = list(catalog.get("files") or [])
    files.sort(key=lambda f: (int(f.get("authority_tier") or 9), str(f.get("rel") or "")))
    digest: List[Dict[str, Any]] = []
    for f in files[:max_files]:
        dts = _flat_catalog_titles(f.get("drawing_titles"), 6)
        pts = _flat_catalog_titles(f.get("page_titles"), 5)
        secs = _flat_catalog_titles(f.get("sections"), 8)
        row: Dict[str, Any] = {
            "rel": str(f.get("rel") or "")[:80],
            "cat": str(f.get("category") or ""),
        }
        if dts:
            row["drawings"] = dts
        elif pts:
            row["pages"] = pts
        if secs:
            row["sections"] = secs
        digest.append(row)
    tbl_titles = []
    for b in (table_facts.get("blocks") or [])[:25]:
        t = str(b.get("title") or "").strip()
        if t and t not in tbl_titles:
            tbl_titles.append(t[:48])
    if tbl_titles:
        digest.append({"_excel_tables": tbl_titles})
    return digest


def _filter_exemplars_by_polarity(
    exemplars: List[Dict[str, Any]], is_underground: bool
) -> List[Dict[str, Any]]:
    """Exclude exemplars whose environment polarity mismatches the target project (e.g. cavern exemplars on surface plants)."""
    kept: List[Dict[str, Any]] = []
    for ex in exemplars:
        p = str(ex.get("path") or ex.get("id") or "").lower()
        ex_is_ug = any(tok in p for tok in ("underground", "tunnel", "cavern", "shaft"))
        if ex_is_ug == bool(is_underground):
            kept.append(ex)
    return kept


def _classify_project_profile(
    title: str,
    as_of_date: str,
    design_digest: List[Dict[str, Any]],
    contract: Dict[str, Any],
    base_url: str,
    api_key: str,
    model: str,
    votes_k: int = 3,
) -> Tuple[Dict[str, Any], List[Dict[str, Any]]]:
    """SC-3 tri-state (`TRUE`/`FALSE`/`UNCERTAIN`) evidence-grounded feature classifier.

    Eliminates single-shot forced-binary jitter (arXiv:2612.39664 / arXiv:2608.10725).
    """
    feat_defs: Dict[str, str] = contract.get("project_features") or {}
    schema_lines = "\n".join(
        f'  "{k}": {{"verdict": "TRUE|FALSE|UNCERTAIN", "evidence": "具体依据文件/图名/表题，无证据填\\"\\""}},'
        for k in feat_defs
    )
    rule_lines = "\n".join(f"- `{k}`：{desc}" for k, desc in feat_defs.items())
    sys_p = (
        "你是工程总工方案特征判定器（三态证据核验模式）。只根据方案正式全称与已入库设计文件摘要，逐项输出 TRUE / FALSE / UNCERTAIN。\n"
        "只输出一个合法 JSON 对象：\n"
        "{\n"
        f"{schema_lines}\n"
        '  "rationale": "一句客观判断依据"\n'
        "}\n"
        "严格判定纪律：\n"
        "- `TRUE` 必须在 `evidence` 里写明具体来自哪份**本方案专属**图纸/计算书/清单（若仅出现在公用背景通用技术要求或通用试验报告中，不算本方案专属依据！）。无直接证据一律填 `UNCERTAIN`。\n"
        "- 方案本体若存在伴随性工作（例如为池体或边坡施作服务的基坑开挖、脚手架计算书或临时变形监测），必须如实判 `TRUE` 并引用对应计算书/图纸；切勿因为不是独立主体分部而漏标。\n"
        f"{rule_lines}"
    )
    user_p = (
        f"方案正式全称：{title}｜报审基准日：{as_of_date}\n"
        f"设计文件摘要：{json.dumps(design_digest, ensure_ascii=False)[:9000]}"
    )

    temps = [0.0, 0.25, 0.25][: max(1, votes_k)]

    def _one_vote(idx: int) -> Tuple[int, Dict[str, Any], float]:
        raw, usage = base_runner.call_llm(
            base_url, api_key, model, sys_p, user_p,
            max_tokens=8192, temperature=temps[idx], timeout=120, json_mode=True,
        )
        return idx, _extract_json(raw), float(usage.get("elapsed_s") or 0.0)

    raw_votes: List[Dict[str, Any]] = []
    elapsed_list: List[float] = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=len(temps)) as ex:
        futs = [ex.submit(_one_vote, i) for i in range(len(temps))]
        for f in concurrent.futures.as_completed(futs):
            try:
                _i, obj, el = f.result()
                raw_votes.append(obj)
                elapsed_list.append(el)
            except Exception as exc:
                print(f"[PROFILE_VOTE_WARN] {exc}", flush=True)
    if not raw_votes:
        raise RuntimeError("All SC-3 profile classification votes failed")

    profile, uncertainties = plan_dag.aggregate_feature_votes(raw_votes, contract)
    print(
        f"[PROFILE_SC{len(raw_votes)}] {json.dumps(profile, ensure_ascii=False)} "
        f"uncertainties={len(uncertainties)} max_elapsed={round(max(elapsed_list or [0.0]), 2)}s",
        flush=True,
    )
    if uncertainties:
        print(f"[PROFILE_UNCERTAIN] {json.dumps(uncertainties, ensure_ascii=False)}", flush=True)
    return profile, uncertainties


def _run_pairwise_edge_critic(
    nodes: List[Dict[str, Any]],
    title: str,
    profile: Dict[str, Any],
    contract: Dict[str, Any],
    base_url: str,
    api_key: str,
    model: str,
) -> Tuple[List[Dict[str, Any]], Dict[str, Any]]:
    """Independent pairwise missing-edge recovery critic (LLM-CR, arXiv:2611.37328).

    Evaluates unlinked cross-stage pairs `(u, v)` individually and commits only acyclic edges;
    any edge that causes H2 interleaving is explicitly logged for the repair controller.
    """
    candidates = plan_dag.enumerate_candidate_missing_edges(nodes, contract, max_pairs=28)
    audit: Dict[str, Any] = {
        "checked_pairs": len(candidates),
        "added_edges": [],
        "rejected_edges": [],
        "interleaved_edges": [],
    }
    if not candidates:
        return nodes, audit

    sys_p = (
        "你是独立的施工物理约束审查员（LLM-CR 成对漏边批判器）。\n"
        "请逐对审查下方尚未建立依赖边的候选工序对 `(u, v)`：在真实工程现场，**执行 `v` 之前是否物理上必须先完成 `u`**"
        "（例如：`u` 为 `v` 提供承重支撑/操作架面、结构强度或严密性检验必须先于内部后续安装、基础/开挖验收必须先于上部施工或吊装）？\n"
        "严格宁缺毋滥：仅当物理先后**不可颠倒**时填 `MUST_PRECEDE`；可并行、无关或不确定一律填 `NO_EDGE`。\n"
        "只输出一个合法 JSON 对象：\n"
        '{"decisions": [{"u": "id1", "v": "id2", "verdict": "MUST_PRECEDE|NO_EDGE", "reason": "≤18字物理原因"}]}'
    )
    user_p = (
        f"方案全称：{title}\n"
        f"客观特征：{json.dumps({k: v for k, v in profile.items() if k != 'rationale'}, ensure_ascii=False)}\n"
        f"待审查候选工序对（共 {len(candidates)} 对）：\n"
        f"{json.dumps(candidates, ensure_ascii=False, indent=1)}"
    )
    try:
        raw, usage = base_runner.call_llm(
            base_url, api_key, model, sys_p, user_p,
            max_tokens=16384, temperature=0.0, timeout=180, json_mode=True,
        )
        obj = _extract_json(raw)
        print(
            f"[EDGE_CRITIC] checked={len(candidates)} elapsed={usage.get('elapsed_s')}s "
            f"tokens={usage.get('prompt_tokens')}/{usage.get('completion_tokens')}",
            flush=True,
        )
    except Exception as exc:
        print(f"[EDGE_CRITIC_WARN] skipped: {exc}", flush=True)
        audit["error"] = str(exc)
        return nodes, audit

    valid_pairs = {(c["u"], c["v"]) for c in candidates}
    updated = [dict(n, depends_on=list(n.get("depends_on") or [])) for n in nodes]
    by_id = {str(n.get("id") or ""): n for n in updated}

    for dec in obj.get("decisions") or []:
        if not isinstance(dec, dict):
            continue
        if str(dec.get("verdict") or "").strip().upper() != "MUST_PRECEDE":
            continue
        u = str(dec.get("u") or "").strip()
        v = str(dec.get("v") or "").strip()
        reason = str(dec.get("reason") or "").strip()[:40]
        if (u, v) not in valid_pairs or u not in by_id or v not in by_id:
            continue
        if u in by_id[v]["depends_on"]:
            continue
        # Tentatively add edge and verify DAG acyclicity + quotient-graph H2 contiguity
        by_id[v]["depends_on"].append(u)
        test_gate = plan_dag.validate_ch4_plan(updated, profile, contract)
        hard_codes = {i["code"] for i in test_gate.get("hard_issues") or []}
        if "DAG_CYCLE" in hard_codes:
            by_id[v]["depends_on"].remove(u)
            audit["rejected_edges"].append({"u": u, "v": v, "reason": reason, "reject_reason": "DAG_CYCLE"})
            continue
        if "H2_GROUP_INTERLEAVED" in hard_codes:
            audit["interleaved_edges"].append({"u": u, "v": v, "reason": reason})
        audit["added_edges"].append({"u": u, "v": v, "reason": reason})
    return updated, audit


def _strip_heading_num(raw: str) -> str:
    s = re.sub(r"^#{1,6}\s*", "", (raw or "").strip())
    # Only strip section prefixes followed by whitespace or `.`/`、`, never quantities like `300m³/h` or `10kV`
    s = re.sub(r"^\d+(?:\.\d+)*(?:[.、]\s*|\s+)", "", s).strip()
    return s


def _renumber_ch4_dag_nodes(ordered_nodes: List[Dict[str, Any]]) -> Tuple[List[Dict[str, Any]], bool]:
    """Deterministically group sibling H3s (only when all DAG edges remain respected) and renumber 4.x / 4.x.y."""
    def _edges_ok(seq: List[Dict[str, Any]]) -> bool:
        pos = {str(n.get("id") or ""): i for i, n in enumerate(seq)}
        for n in seq:
            nid = str(n.get("id") or "")
            for dep in n.get("depends_on") or []:
                if dep in pos and nid in pos and dep != nid and pos[dep] >= pos[nid]:
                    return False
        return True

    # NEVER drop a node! If a standalone H2 node shares the same normalized title as a `parent_heading`
    # used by child H3 nodes, fold it into that same parent group as the first child so zero work content is lost.
    child_parent_norms = {
        re.sub(r"\s+", "", _strip_heading_num(str(n.get("parent_heading") or "")))
        for n in ordered_nodes
        if _strip_heading_num(str(n.get("parent_heading") or ""))
    }
    cleaned_nodes: List[Dict[str, Any]] = []
    for n in ordered_nodes:
        nc = dict(n)
        p_clean = _strip_heading_num(str(nc.get("parent_heading") or ""))
        t_clean = _strip_heading_num(str(nc.get("heading") or ""))
        t_norm = re.sub(r"\s+", "", t_clean)
        if not p_clean and t_norm in child_parent_norms:
            nc["parent_heading"] = t_clean
        cleaned_nodes.append(nc)

    # Try stable grouping by parent_heading in first-appearance order
    grouped_order: List[Dict[str, Any]] = []
    bucket_keys: List[str] = []
    buckets: Dict[str, List[Dict[str, Any]]] = {}
    for idx, n in enumerate(cleaned_nodes):
        raw_p = _strip_heading_num(str(n.get("parent_heading") or ""))
        if raw_p:
            raw_p_norm = re.sub(r"\s+", "", raw_p)
            pkey = f"P::{raw_p_norm}"
        else:
            pkey = f"S::{idx}"
        if pkey not in buckets:
            bucket_keys.append(pkey)
            buckets[pkey] = []
        buckets[pkey].append(n)
    for k in bucket_keys:
        grouped_order.extend(buckets[k])

    used_grouped = _edges_ok(grouped_order)
    seq = grouped_order if used_grouped else cleaned_nodes

    h2_num_by_title: Dict[str, int] = {}
    h3_count_by_h2: Dict[int, int] = {}
    next_h2 = 1
    out: List[Dict[str, Any]] = []
    for n in seq:
        nc = dict(n)
        parent_clean = _strip_heading_num(str(nc.get("parent_heading") or ""))
        title_clean = _strip_heading_num(str(nc.get("heading") or "")) or "施工工序"
        if parent_clean:
            pnorm = re.sub(r"\s+", "", parent_clean)
            if pnorm not in h2_num_by_title:
                h2_num_by_title[pnorm] = next_h2
                h3_count_by_h2[next_h2] = 0
                next_h2 += 1
            h2_i = h2_num_by_title[pnorm]
            h3_count_by_h2[h2_i] += 1
            h3_i = h3_count_by_h2[h2_i]
            nc["parent_heading"] = f"## 4.{h2_i} {parent_clean}"
            nc["heading"] = f"### 4.{h2_i}.{h3_i} {title_clean}"
        else:
            h2_i = next_h2
            next_h2 += 1
            nc["parent_heading"] = ""
            nc["heading"] = f"## 4.{h2_i} {title_clean}"
        out.append(nc)
    return out, used_grouped


def _load_template_index_hint() -> str:
    idx_p = PLAN_ROOT / "references" / "ch4-templates" / "00-index.md"
    if not idx_p.is_file():
        return ""
    return idx_p.read_text(encoding="utf-8", errors="ignore")[:1800]


def main() -> int:
    ap = argparse.ArgumentParser(description="Automatically build Chapter-4 V13 spec.json via TOC retrieval + DAG topological sort.")
    ap.add_argument("--title", required=True, help="Formal engineering plan title")
    ap.add_argument("--as-of-date", required=True, help="Submission baseline date (YYYY-MM-DD)")
    ap.add_argument("--ingest-dir", required=True, help="Directory produced by ingest_upstream.py / search_ingested.py")
    ap.add_argument("--run-dir", required=True, help="Output directory for spec, tables, and V13 run artifacts")
    ap.add_argument("--materials-dir", default="", help="Optional original materials directory (fallback .xlsx scan)")
    ap.add_argument("--config-dir", default="/home/user10/v2-deploy/quickagent-web/isolated/config")
    ap.add_argument("--rag-url", default="http://127.0.0.1:8082")
    ap.add_argument("--libraries", default="", help="Optional comma-separated rag-go library override")
    ap.add_argument("--target-keywords", default="", help="Optional comma-separated target structure keywords")
    ap.add_argument("--foreign-keywords", default="", help="Optional comma-separated non-target keywords to flag in xlsx")
    ap.add_argument("--out-spec", default="", help="Output spec JSON path (default: <run-dir>/ch4_v13_spec.json)")
    ap.add_argument("--exclude-case-id", default="", help="Comma-separated case IDs to exclude from toc_case_bank.json (for leave-one-out blind tests)")
    ap.add_argument("--blind-no-exemplar", action="store_true", help="Disable all style exemplars under references/exemplars/ for strict zero-prior blind tests")
    ap.add_argument("--plan-only", action="store_true", help="Only run feature profiling, TOC retrieval, DAG solve & plan-gate (skip shared_facts LLM extraction)")
    ap.add_argument("--max-repair-rounds", type=int, default=2, help="Max targeted plan-time repair loops when contract/DAG gate fails")
    ap.add_argument("--schedule-json", default="", help="Optional path to schedule_nodes.json (defaults to <ingest-dir>/schedule_nodes.json if present)")
    args = ap.parse_args()

    contract = plan_dag.load_chapter_contract()
    case_bank = plan_dag.load_toc_case_bank()
    exclude_ids = [x.strip() for x in args.exclude_case_id.split(",") if x.strip()]

    ingest_dir = Path(args.ingest_dir)
    run_dir = Path(args.run_dir)
    run_dir.mkdir(parents=True, exist_ok=True)
    materials_dir = Path(args.materials_dir) if args.materials_dir else None

    catalog_path = ingest_dir / "materials_catalog.json"
    if not catalog_path.is_file():
        raise FileNotFoundError(f"missing materials_catalog.json in {ingest_dir}")
    catalog = json.loads(catalog_path.read_text(encoding="utf-8"))

    vc_obj: Dict[str, Any] = {}
    vc_path = ingest_dir / "version_conflicts.json"
    if vc_path.is_file():
        vc_obj = json.loads(vc_path.read_text(encoding="utf-8"))
    else:
        vc_obj = {
            "version_conflicts": catalog.get("version_conflicts") or [],
            "unprovided_referenced_docs": catalog.get("unprovided_referenced_docs") or [],
        }

    mc_obj: Dict[str, Any] = {}
    mc_path = ingest_dir / "must_cover_checklist.json"
    if mc_path.is_file():
        mc_obj = json.loads(mc_path.read_text(encoding="utf-8"))

    target_kws = _derive_target_keywords(args.title, args.target_keywords)
    foreign_kws = [x.strip() for x in args.foreign_keywords.split(",") if x.strip()]

    xlsx_files = _collect_xlsx_files(catalog, materials_dir)
    tables_md, table_facts_path, table_facts = _run_render_source_tables(
        xlsx_files, run_dir, target_kws, foreign_kws
    )

    file_map, file_prompt_rows = _build_file_index(catalog, ingest_dir)
    table_prompt_rows = _build_table_summary(table_facts)
    exemplars = _discover_exemplars(PLAN_ROOT / "references" / "exemplars")
    exemplar_map = {e["id"]: e["path"] for e in exemplars}
    valid_tids = {b["block_id"] for b in table_facts.get("blocks") or []}

    if len(file_prompt_rows) > 90:
        file_prompt_rows = sorted(file_prompt_rows, key=lambda r: (r["tier"], r["rel"]))[:90]

    base_url, api_key, model = base_runner.load_provider(Path(args.config_dir))
    design_digest = _build_design_digest(catalog, table_facts, max_files=38)
    project_profile, profile_uncertainties = _classify_project_profile(
        args.title, args.as_of_date, design_digest, contract, base_url, api_key, model, votes_k=3
    )
    # Look Again Before You Abstain (arXiv:2606.16667): secondary evidence scan over project-specific drawings/calcs
    secondary_blobs: List[str] = []
    for finfo in file_map.values():
        rel_l = str(finfo.get("rel") or "").lower()
        # Exclude superseded old revisions and unrelated site-wide trial summaries
        if finfo.get("superseded_by") or any(tag in rel_l for tag in ("前期工艺试验", "铜绞线接地", "实施性策划")):
            continue
        if finfo.get("authority_tier", 9) <= 2 or rel_l.endswith((".dwg", ".dxf")):
            for pp in (finfo.get("parts") or [])[:1]:
                with contextlib.suppress(Exception):
                    secondary_blobs.append(Path(pp).read_text(encoding="utf-8", errors="ignore")[:15000])
    project_profile, profile_uncertainties, promoted_feats = plan_dag.resolve_uncertain_features_with_evidence(
        project_profile, profile_uncertainties, secondary_blobs
    )
    if promoted_feats:
        print(f"[PROFILE_SECONDARY_PROMOTED] {json.dumps(promoted_feats, ensure_ascii=False)}", flush=True)
    (run_dir / "project_profile.json").write_text(
        json.dumps(project_profile, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    (run_dir / "profile_uncertainties.json").write_text(
        json.dumps(profile_uncertainties, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    if args.blind_no_exemplar:
        compatible_exemplars = []
        print(f"[EXEMPLARS_BLIND_SKIP] total={len(exemplars)} compatible=0 (--blind-no-exemplar)", flush=True)
    else:
        compatible_exemplars = _filter_exemplars_by_polarity(exemplars, bool(project_profile.get("is_underground")))
        print(f"[EXEMPLARS_FILTERED] total={len(exemplars)} compatible={len(compatible_exemplars)} is_underground={project_profile.get('is_underground')}", flush=True)

    matched_cases = plan_dag.retrieve_similar_tocs(
        project_profile, args.title, case_bank, contract, top_k=2, exclude_ids=exclude_ids
    )
    print(
        "[CASE_RETRIEVAL]",
        json.dumps(
            [{"id": c["id"], "sim": c["similarity"], "label": c["discipline_label"]} for c in matched_cases],
            ensure_ascii=False,
        ),
        flush=True,
    )

    ch4_contract = (contract.get("chapters") or {}).get("4") or {}
    ch4_owns = ch4_contract.get("owns_domains") or []
    ch4_forbids = ch4_contract.get("forbids_domains") or []
    domain_defs = {k: contract["domains"][k] for k in ch4_owns if k in contract.get("domains", {})}
    forbid_defs = {k: contract["domains"][k] for k in ch4_forbids if k in contract.get("domains", {})}
    stages = contract.get("lifecycle_stages") or []
    req_rules = ch4_contract.get("required_domain_when_feature") or []
    active_req_domains = [
        r["domain"] for r in req_rules if project_profile.get(r["feature"])
    ]

    # ---- Phase 2A: Decoupled DAG Skeleton Planner (lean prompt -> fast Kahn sort + contract gate) ----
    compact_cases = [
        {"id": c["id"], "discipline_label": c["discipline_label"], "ch4_tree": c["ch4_tree"]}
        for c in matched_cases
    ]
    sys_2a = (
        "你是中国水电十四局资深总工兼神经符号工序 DAG 编排器（阶段 2A：只排结构与工序依赖图，不绑源文件）。\n"
        "请根据方案全称、已入库设计文件摘要（真实图名、章节标题、Excel 表题）、客观工程特征画像与参考目录结构（严禁照抄本项目不存在的构件/工序！），"
        "为《第四章 施工工艺方法》输出**有向无环工序图（DAG）** JSON。程序会用 Kahn 拓扑排序和二级节商图无环检验确定唯一连续顺序。\n"
        "只输出一个紧凑合法 JSON 对象：\n"
        "{\n"
        '  "sections": [\n'
        "    {\n"
        '      "id": "n01_program",\n'
        '      "parent_heading": "所属二级节名（不带编号；本身即为二级节填 \\"\\"）",\n'
        '      "heading": "本节名称（不带编号）",\n'
        '      "domain_tag": "取自允许的 Ch4 domain_tag",\n'
        '      "lifecycle_stage": "取自给定 lifecycle_stages",\n'
        '      "requires_features": [],\n'
        '      "depends_on": [],\n'
        '      "prereq_reason": "依赖物理原因（≤18字，无依赖填—）",\n'
        '      "brief": "一句本节施工内容"\n'
        "    }\n"
        "  ]\n"
        "}\n"
        "硬契约：\n"
        f"1. 允许的 domain_tag：{json.dumps(domain_defs, ensure_ascii=False)}\n"
        f"2. 严禁放入第四章的领域：{json.dumps(forbid_defs, ensure_ascii=False)}\n"
        f"3. 当前工程必须覆盖的 domain_tag：{json.dumps(active_req_domains, ensure_ascii=False)}\n"
        f"4. lifecycle_stage 枚举：{json.dumps(stages, ensure_ascii=False)}\n"
        "5. **只输出叶子执行节点**（不要给 `parent_heading` 另建空壳二级节！）；同类细分工序归拢到同一个 `parent_heading` 下，保持第四章 `##` 二级节 3～7 个、总叶子节点 8～20 个。\n"
        "6. **二级节连续性硬约束（商图必须无环！）**：绝不可在两个 `parent_heading` 之间形成双向依赖循环（例如不可出现 `A1 → B1 → A2`）。若支撑架/脚手架或吊装穿插在某主体 `parent_heading` 内部，请直接把该步骤放在同一个 `parent_heading` 下作为 `###` 子节点；`safety_monitoring` 统一作为独立二级节收尾（只 `depends_on` `program` 或主体完成节点，严禁让主体工序反向依赖监测节点）。\n"
        "7. **物理依赖显式建模（DAG 无环，硬阻断！）**：支撑/脚手架先于其支撑的结构施工；**临时支撑架/脚手架拆除归属所服务主体结构的二级节末尾（紧跟浇筑/支护验收），不得拖延至 `commissioning_or_dismantle` 系统调试阶段**；**构筑物外侧基坑/墙背回填必须标记为 `backfill_structure`（紧接 `structural_test_or_cure` 满水试验及防水防腐验收之后、早于 `secondary_or_equipment` 设备调试与通水试运行！），严禁排在 `commissioning_or_dismantle` 之后**；最终清场/复垦/期满恢复才标记为 `site_restore`；涉及防水防腐与满水试验时必须固定唯一先后次序（默认先结构验收→满水试验→内壁防水防腐或按设计单一次序，不得前后倒置）；基础及预埋件先于上部安装/吊装；成套设备存在泵/搅拌机/电控柜/管道等不同设备类型时，按设备专业合理拆分或细化安装工序，不得笼统合并。\n"
        "8. **设计覆盖完整性**：凡设计文件摘要/Excel 表题/图名中明确属于本方案本体范围内的构筑物、构件加工、附属分项（如配套板房/控制间/药剂间，须设具体施工节点，不得仅在第一章提及而在第四章遗漏）、起重吊装工况、特殊部位、异常/不良地质处置、邻近既有结构保护、接地或期满拆除，均须设对应节点，不要漏项；若 `needs_safety_monitoring=true`，监测二级节必须细化出测点布置、监测频率/报警阈值与巡视反馈。\n"
        "9. **未确认对应关系禁硬拆小节**：若不同原件或图签中出现设备/站别命名不一致且尚未确认归属对应关系时，按**物理工艺专业**统一建节点（不得硬拆成两个互斥独立站别/设备区小节），把待确认归属留给写作阶段的 `issues`。"
    )
    user_2a = (
        f"方案全称：{args.title}｜基准日：{args.as_of_date}\n"
        f"客观特征：{json.dumps(project_profile, ensure_ascii=False)}\n"
        f"参考目录结构（仅借鉴层级，按实际删改）：{json.dumps(compact_cases, ensure_ascii=False)}\n"
        f"设计文件摘要（图名/章节/Excel 表题）：{json.dumps(design_digest, ensure_ascii=False)[:9000]}\n"
        f"动态 CAD/纵坡提示：{json.dumps(mc_obj, ensure_ascii=False)[:1500]}\n"
    )

    dag_plan: Dict[str, Any] = {}
    gate_res: Dict[str, Any] = {"ok": False, "hard_issues": [{"code": "NOT_RUN"}]}
    repair_attempts = 0
    cur_user_2a = user_2a
    last_err: Optional[Exception] = None

    for attempt in range(max(1, args.max_repair_rounds + 1)):
        try:
            raw_2a, usage_2a = base_runner.call_llm(
                base_url,
                api_key,
                model,
                sys_2a,
                cur_user_2a,
                max_tokens=32768,
                temperature=0.0,
                timeout=240,
                json_mode=True,
            )
            cand = _extract_json(raw_2a)
            if not isinstance(cand.get("sections"), list) or not cand["sections"]:
                raise ValueError("DAG planner returned empty sections list")
            for i, s in enumerate(cand["sections"], 1):
                s["id"] = _sanitize_slug(str(s.get("id") or f"n{i:02d}"), f"n{i:02d}")
            gate_res = plan_dag.validate_ch4_plan(cand["sections"], project_profile, contract)
            dag_plan = cand
            print(
                f"[PLAN_2A_GATE] attempt={attempt+1} ok={gate_res['ok']} hard={gate_res['hard_count']} "
                f"warn={gate_res['warning_count']} nodes={len(cand['sections'])} "
                f"elapsed={usage_2a.get('elapsed_s')}s tokens={usage_2a.get('prompt_tokens')}/{usage_2a.get('completion_tokens')}",
                flush=True,
            )
            if gate_res["ok"]:
                break
            if attempt < args.max_repair_rounds:
                repair_attempts += 1
                cur_user_2a = (
                    user_2a
                    + "\n\n上一轮门禁未通过（请仅修复以下问题后重新输出完整 JSON）：\n"
                    + json.dumps(gate_res["hard_issues"], ensure_ascii=False, indent=2)
                    + "\n\n上一轮 sections：\n"
                    + json.dumps(cand["sections"], ensure_ascii=False)
                )
        except Exception as exc:
            last_err = exc
            print(f"[PLAN_2A_RETRY] attempt={attempt+1} err={exc}", flush=True)

    if not dag_plan:
        raise RuntimeError(f"Failed Phase 2A DAG skeleton: {last_err}")

    # ---- Phase 2A.5: Independent LLM-CR Pairwise Missing-Edge Recovery Critic ----
    critic_nodes = gate_res.get("ordered_nodes") or dag_plan["sections"]
    recovered_nodes, edge_audit = _run_pairwise_edge_critic(
        critic_nodes, args.title, project_profile, contract, base_url, api_key, model
    )
    if edge_audit.get("added_edges"):
        gate_after = plan_dag.validate_ch4_plan(recovered_nodes, project_profile, contract)
        print(
            f"[EDGE_CRITIC_COMMIT] added={len(edge_audit['added_edges'])} "
            f"rejected={len(edge_audit['rejected_edges'])} ok={gate_after['ok']} "
            f"hard={gate_after['hard_count']} interleaved={len(edge_audit['interleaved_edges'])}",
            flush=True,
        )
        # If newly recovered mandatory physical edges caused H2_GROUP_INTERLEAVED, trigger 1 targeted repair
        if not gate_after["ok"] and args.max_repair_rounds > 0:
            repair_attempts += 1
            rep_prompt = (
                user_2a
                + "\n\n独立成对审查已补回以下**不可违背的物理前置依赖边**（请保留这些依赖边！），"
                + "但当前二级节 `parent_heading` 划分导致目录穿插/门禁未通过：\n"
                + json.dumps(gate_after["hard_issues"], ensure_ascii=False, indent=2)
                + "\n\n请仅调整相关节点的 `parent_heading`（例如把被穿插的支撑/脚手架或吊装节点归入同一个宿主 `parent_heading`），确保商图无环、全部节点与依赖边保留！当前节点：\n"
                + json.dumps(recovered_nodes, ensure_ascii=False)
            )
            try:
                raw_rep, usage_rep = base_runner.call_llm(
                    base_url, api_key, model, sys_2a, rep_prompt,
                    max_tokens=32768, temperature=0.0, timeout=240, json_mode=True,
                )
                rep_cand = _extract_json(raw_rep)
                if isinstance(rep_cand.get("sections"), list) and rep_cand["sections"]:
                    for i, s in enumerate(rep_cand["sections"], 1):
                        s["id"] = _sanitize_slug(str(s.get("id") or f"n{i:02d}"), f"n{i:02d}")
                    rep_gate = plan_dag.validate_ch4_plan(rep_cand["sections"], project_profile, contract)
                    print(
                        f"[EDGE_REPAIR] ok={rep_gate['ok']} hard={rep_gate['hard_count']} "
                        f"warn={rep_gate['warning_count']} elapsed={usage_rep.get('elapsed_s')}s",
                        flush=True,
                    )
                    if rep_gate["ok"]:
                        recovered_nodes = rep_cand["sections"]
                        gate_after = rep_gate
                        dag_plan = rep_cand
            except Exception as exc:
                print(f"[EDGE_REPAIR_WARN] {exc}", flush=True)
        gate_res = gate_after
        ordered_nodes = gate_res.get("ordered_nodes") or recovered_nodes
    else:
        ordered_nodes = critic_nodes

    renumbered_nodes, used_grouped = _renumber_ch4_dag_nodes(ordered_nodes)
    print(f"[DAG_SORT] nodes={len(renumbered_nodes)} grouped_preserves_edges={used_grouped}", flush=True)

    # ---- Phase 2B: Evidence/Table/RAG Binder (runs over ALREADY LOCKED DAG skeleton) ----
    plan: Dict[str, Any] = {"sections": renumbered_nodes, "forbidden_terms": [], "must_cover_checks": []}
    if not args.plan_only:
        sys_2b = (
            "你是中国水电十四局资深总工兼证据绑定器（阶段 2B）。\n"
            "第四章 DAG 目录骨架已锁死（**严禁增删节点、严禁改标题或顺序！**）。请只为每个节点绑定最相关的源文件 `file_id`、Excel 源表 `table_ids`、`exemplar_id`、`rag_queries`、`instruction`、`must_cover`，并给出 `forbidden_terms` 与 `must_cover_checks`。\n"
            "只输出合法 JSON：\n"
            "{\n"
            '  "bindings": [\n'
            "    {\n"
            '      "id": "与骨架一致的节点 id",\n'
            '      "instruction": "本节编写重点（只基于本项目资料）",\n'
            '      "exemplar_id": null,\n'
            '      "table_ids": [],\n'
            '      "sources": [{"file_id": "F1", "keywords": ["关键词"], "max_chars": 4200}],\n'
            '      "rag_queries": ["2～3 条现行规范短检索词"],\n'
            '      "must_cover": ["3～5 条必写要点"]\n'
            "    }\n"
            "  ],\n"
            '  "forbidden_terms": ["3～8项互斥工种/设备词"],\n'
            '  "must_cover_checks": [{"label": "关键子项", "keywords": ["词1", "词2"]}]\n'
            "}\n"
            "硬规则：`file_id` 只准写在 `sources[].file_id` 内；绑定 `table_ids` 前核对 `sample_rows`，严禁绑定应急清单/全枢纽大汇总表或其他部位源表，每表最多绑 1 个节点；不匹配范本一律 `null`。"
        )
        locked_skel = [
            {"id": n["id"], "heading": n["heading"], "parent_heading": n.get("parent_heading", ""), "brief": n.get("brief", "")}
            for n in renumbered_nodes
        ]
        user_2b = (
            f"方案全称：{args.title}｜基准日：{args.as_of_date}｜目标关键词：{json.dumps(target_kws, ensure_ascii=False)}\n"
            f"已锁死骨架：{json.dumps(locked_skel, ensure_ascii=False)}\n\n"
            f"已入库文件索引（{len(file_prompt_rows)} 个）：{json.dumps(file_prompt_rows, ensure_ascii=False)}\n\n"
            f"Excel 源表（{len(table_prompt_rows)} 张）：{json.dumps(table_prompt_rows, ensure_ascii=False)}\n\n"
            f"新旧版本冲突：{json.dumps(vc_obj, ensure_ascii=False)[:2500]}\n\n"
            f"可用脱敏范本：{json.dumps(compatible_exemplars, ensure_ascii=False)}\n"
        )
        bind_map: Dict[str, Dict[str, Any]] = {}
        for attempt_b in range(2):
            try:
                raw_2b, usage_2b = base_runner.call_llm(
                    base_url, api_key, model, sys_2b, user_2b,
                    max_tokens=32768, temperature=0.0, timeout=240, json_mode=True
                )
                b_obj = _extract_json(raw_2b)
                for b in b_obj.get("bindings") or []:
                    if isinstance(b, dict) and b.get("id"):
                        bind_map[str(b["id"]).strip()] = b
                plan["forbidden_terms"] = b_obj.get("forbidden_terms") or []
                plan["must_cover_checks"] = b_obj.get("must_cover_checks") or []
                print(
                    f"[PLAN_2B_BIND] attempt={attempt_b+1} bound={len(bind_map)}/{len(renumbered_nodes)} "
                    f"elapsed={usage_2b.get('elapsed_s')}s tokens={usage_2b.get('prompt_tokens')}/{usage_2b.get('completion_tokens')}",
                    flush=True,
                )
                break
            except Exception as exc:
                print(f"[PLAN_2B_RETRY] attempt={attempt_b+1} err={exc}", flush=True)
        for n in renumbered_nodes:
            b = bind_map.get(str(n["id"])) or {}
            n["instruction"] = b.get("instruction") or n.get("brief") or ""
            n["exemplar_id"] = b.get("exemplar_id")
            n["table_ids"] = b.get("table_ids") or []
            n["sources"] = b.get("sources") or []
            n["rag_queries"] = b.get("rag_queries") or []
            n["must_cover"] = b.get("must_cover") or []
    else:
        for n in renumbered_nodes:
            n["instruction"] = n.get("brief") or ""
            n["exemplar_id"] = None
            n["table_ids"] = []
            n["sources"] = []
            n["rag_queries"] = []
            n["must_cover"] = []

    (run_dir / "ch4_planner_raw.json").write_text(
        json.dumps(plan, ensure_ascii=False, indent=2), encoding="utf-8"
    )

    # Deterministically resolve IDs, drop invalid/hallucinated references, deduplicate table bindings
    resolved_sections: List[Dict[str, Any]] = []
    seen_sids = set()
    used_tids = set()
    dropped_refs: List[str] = []

    for i, sec in enumerate(renumbered_nodes, 1):
        heading = str(sec.get("heading") or f"## 4.{i} 施工工艺").strip()
        if not heading.startswith("#"):
            heading = f"## {heading}"
        sid = _sanitize_slug(str(sec.get("id") or f"{i:02d}_sec"), f"{i:02d}_sec")
        while sid in seen_sids:
            sid = f"{sid}_{i}"
        seen_sids.add(sid)

        tids: List[str] = []
        for tid in sec.get("table_ids") or []:
            t = str(tid).strip()
            if t not in valid_tids:
                dropped_refs.append(f"{sid}:unknown_table:{t}")
                continue
            blk = next((b for b in table_facts.get("blocks") or [] if b.get("block_id") == t), None)
            if blk and blk.get("scope_warning") and "且未命中目标" in str(blk.get("scope_warning")):
                dropped_refs.append(f"{sid}:foreign_table:{t}")
                continue
            if t in used_tids:
                continue
            used_tids.add(t)
            tids.append(t)

        sources_out: List[Dict[str, Any]] = []
        seen_paths = set()
        for src in sec.get("sources") or []:
            fid = str(src.get("file_id") or "").strip()
            finfo = file_map.get(fid)
            if not finfo:
                dropped_refs.append(f"{sid}:unknown_file:{fid}")
                continue
            kws = [str(k).strip() for k in (src.get("keywords") or []) if str(k).strip()][:12]
            max_chars = max(1200, min(9000, int(src.get("max_chars") or 3800)))
            parts = finfo["parts"]
            # For multi-part extracted files, include up to 2 parts (or 1 when >4000 budget)
            for p_idx, pp in enumerate(parts[:2]):
                ps = str(pp)
                if ps in seen_paths:
                    continue
                seen_paths.add(ps)
                per_part_max = max_chars if len(parts) == 1 else max(1800, max_chars // (p_idx + 1))
                entry: Dict[str, Any] = {
                    "path": ps,
                    "keywords": kws,
                    "max_chars": per_part_max,
                }
                if finfo["chars"] and finfo["chars"] <= 10000 and len(parts) == 1:
                    entry["full_if_under"] = 10000
                sources_out.append(entry)

        compat_ex_ids = {e["id"] for e in compatible_exemplars}
        ex_id = sec.get("exemplar_id")
        ex_path = ""
        if ex_id:
            eid = str(ex_id).strip()
            if eid in compat_ex_ids:
                ex_path = exemplar_map.get(eid, "")
            else:
                dropped_refs.append(f"{sid}:incompatible_or_unknown_exemplar:{eid}")

        resolved_sections.append({
            "id": sid,
            "parent_heading": str(sec.get("parent_heading") or "").strip(),
            "heading": _scrub_internal_file_ids(heading, file_map),
            "domain_tag": str(sec.get("domain_tag") or "").strip(),
            "lifecycle_stage": str(sec.get("lifecycle_stage") or "").strip(),
            "requires_features": [str(x).strip() for x in (sec.get("requires_features") or []) if str(x).strip()],
            "depends_on": [str(x).strip() for x in (sec.get("depends_on") or []) if str(x).strip()],
            "prereq_reason": str(sec.get("prereq_reason") or "").strip(),
            "instruction": _scrub_internal_file_ids(str(sec.get("instruction") or "").strip(), file_map),
            "exemplar": ex_path,
            "table_ids": tids,
            "sources": sources_out,
            "rag_queries": [str(q).strip() for q in (sec.get("rag_queries") or []) if str(q).strip()][:4],
            "must_cover": [
                _scrub_internal_file_ids(str(m).strip(), file_map)
                for m in (sec.get("must_cover") or [])
                if str(m).strip()
            ][:8],
        })

    # Safety-filter forbidden_terms so none collides with the plan's own title/instructions/must_cover
    safe_corpus = " ".join(
        [args.title]
        + [s["heading"] + " " + s["instruction"] + " " + " ".join(s["must_cover"]) for s in resolved_sections]
    )
    forbidden_terms: List[str] = []
    for raw_t in plan.get("forbidden_terms") or []:
        t = str(raw_t).strip()
        if len(t) >= 2 and t not in safe_corpus and t not in forbidden_terms:
            forbidden_terms.append(t)

    must_cover_checks: List[Dict[str, Any]] = []
    for item in plan.get("must_cover_checks") or []:
        if not isinstance(item, dict):
            continue
        label = _scrub_internal_file_ids(str(item.get("label") or "").strip(), file_map)
        kws = [str(k).strip() for k in (item.get("keywords") or []) if str(k).strip()]
        if label and kws:
            must_cover_checks.append({"label": label, "keywords": kws})

    if args.plan_only:
        shared_facts: Dict[str, Any] = {"facts": [], "parameters": [], "conflicts": [], "skipped": "plan_only"}
    else:
        shared_facts = _build_shared_facts(
            args.title, args.as_of_date, resolved_sections, file_map, table_facts, base_url, api_key, model
        )
    sched_json_p = Path(args.schedule_json) if args.schedule_json else (ingest_dir / "schedule_nodes.json")
    if sched_json_p.is_file():
        try:
            shared_facts["schedule_lock"] = json.loads(sched_json_p.read_text(encoding="utf-8"))
            print(
                f"[SCHEDULE_LOCK] loaded matched={shared_facts['schedule_lock'].get('matched_count', 0)} from {sched_json_p}",
                flush=True,
            )
        except Exception as exc:
            print(f"[SCHEDULE_LOCK_WARN] failed loading {sched_json_p}: {exc}", flush=True)
    else:
        shared_facts["schedule_lock"] = {"sources_count": 0, "matched_count": 0, "matched_tasks": []}
    shared_facts_path = run_dir / "shared_facts.json"
    shared_facts_path.write_text(json.dumps(shared_facts, ensure_ascii=False, indent=2), encoding="utf-8")

    # Emit contract-driven Ch1/Ch3 preview + Chief-Engineer outline checkpoint (`outline_plan.json/.md`)
    ch1_preview, ch1_trace = plan_dag.build_ch1_sections_from_contract(args.title, project_profile, contract)
    ch3_preview = plan_dag.build_ch3_sections_from_contract(project_profile, contract)
    outline_plan: Dict[str, Any] = {
        "schema_version": "outline-plan-dag-1",
        "project_name": args.title,
        "as_of_date": args.as_of_date,
        "project_profile": project_profile,
        "matched_cases": [
            {k: v for k, v in c.items() if k not in ("ch4_tree", "ch1_sections")}
            for c in matched_cases
        ],
        "exclude_case_ids": exclude_ids,
        "ch1_trace": ch1_trace,
        "profile_uncertainties": profile_uncertainties,
        "edge_recovery": edge_audit,
        "repair_attempts": repair_attempts,
        "gate": {
            "ok": gate_res.get("ok", False),
            "hard_count": gate_res.get("hard_count", 0),
            "warning_count": gate_res.get("warning_count", 0),
            "hard_issues": gate_res.get("hard_issues") or [],
            "warnings": gate_res.get("warnings") or [],
            "h2_groups": gate_res.get("h2_groups") or [],
            "grouped_preserves_edges": used_grouped,
        },
        "chapters": {
            "1": {"sections": ch1_preview},
            "3": {"sections": ch3_preview},
            "4": {"sections": resolved_sections},
        },
    }
    outline_json_p = run_dir / "outline_plan.json"
    outline_md_p = run_dir / "outline_plan.md"
    outline_json_p.write_text(json.dumps(outline_plan, ensure_ascii=False, indent=2), encoding="utf-8")
    outline_md_p.write_text(plan_dag.render_outline_markdown(outline_plan), encoding="utf-8")

    forbidden_path = run_dir / "forbidden_terms.json"
    must_cover_path = run_dir / "must_cover.json"
    forbidden_path.write_text(json.dumps(forbidden_terms, ensure_ascii=False, indent=2), encoding="utf-8")
    must_cover_path.write_text(json.dumps(must_cover_checks, ensure_ascii=False, indent=2), encoding="utf-8")

    spec: Dict[str, Any] = {
        "schema_version": "v13-dag-2",
        "project_name": args.title,
        "as_of_date": args.as_of_date,
        "run_dir": str(run_dir),
        "ingest_dir": str(ingest_dir),
        "tables_md": tables_md,
        "table_facts": table_facts_path,
        "forbidden_terms_file": str(forbidden_path),
        "must_cover_file": str(must_cover_path),
        "forbidden_terms": forbidden_terms,
        "project_profile": project_profile,
        "outline_plan_path": str(outline_json_p),
        "matched_cases": [c["id"] for c in matched_cases],
        "blind_no_exemplar": bool(args.blind_no_exemplar),
        "shared_facts_path": str(shared_facts_path),
        "version_conflicts_path": str(vc_path) if vc_path.is_file() else "",
        "selected_libraries": [x.strip() for x in args.libraries.split(",") if x.strip()],
        "target_keywords": target_kws,
        "sections": resolved_sections,
        "dropped_refs": dropped_refs,
    }

    out_spec = Path(args.out_spec) if args.out_spec else (run_dir / "ch4_v13_spec.json")
    out_spec.parent.mkdir(parents=True, exist_ok=True)
    out_spec.write_text(json.dumps(spec, ensure_ascii=False, indent=2), encoding="utf-8")

    print(
        json.dumps(
            {
                "ok": bool(gate_res.get("ok")),
                "plan_only": bool(args.plan_only),
                "out_spec": str(out_spec),
                "outline_plan_json": str(outline_json_p),
                "outline_plan_md": str(outline_md_p),
                "matched_cases": [c["id"] for c in matched_cases],
                "repair_attempts": repair_attempts,
                "h2_groups": gate_res.get("h2_groups") or [],
                "sections_count": len(resolved_sections),
                "xlsx_count": len(xlsx_files),
                "tables_total": len(valid_tids),
                "tables_bound": len(used_tids),
                "hard_issues": gate_res.get("hard_issues") or [],
                "warnings_count": gate_res.get("warning_count", 0),
                "dropped_refs": dropped_refs,
            },
            ensure_ascii=False,
        )
    )
    return 0 if gate_res.get("ok") else 2


if __name__ == "__main__":
    raise SystemExit(main())
