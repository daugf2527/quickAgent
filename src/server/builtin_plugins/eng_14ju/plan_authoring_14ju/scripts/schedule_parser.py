#!/usr/bin/env python3
"""Generic schema-driven construction schedule parser (zero project/company/filename hardcoding).

Parses standard schedule formats in priority order:
  1. Primavera P6 `.xer` (byte-level encoding detection: utf-8-sig -> utf-8 -> gb18030 -> latin1
     BEFORE splitting tabs so GBK trail bytes never break delimiters).
     Extracts PROJECT, PROJWBS, RSRC, TASK, TASKPRED, TASKRSRC.
  2. Schedule PDFs matched by layout header signatures (e.g. `作业代码/作业名称/开始/完成` or
     `Activity ID/Activity Name/Start/Finish`) via `pdftotext -layout`.
  3. Excel `.xlsx`/`.xlsm` schedules matched by semantic header row (`开始`, `完成/结束`, `工期`).

Outputs structured `schedule_nodes.json` so Chapter 3 locks onto REAL nodes, dates, durations,
predecessors, and quantities — never fabricated Gantt charts. Python 3.7+ compatible.
"""

from __future__ import annotations

import argparse
import datetime
import json
import math
import re
import shutil
import subprocess
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence, Tuple

DATE_ISO_RE = re.compile(r"(20\d{2})[-./](\d{1,2})[-./](\d{1,2})")
PDF_HDR_RE = re.compile(
    r"(?:作业代码|任务代码|Activity\s*ID).*?(?:作业名称|任务名称|工作名称|Activity\s*Name).*?(?:开始|Start).*?(?:完成|结束|Finish)",
    re.IGNORECASE,
)
PDF_ROW_RE = re.compile(
    r"^\s*([A-Za-z][A-Za-z0-9_#.\-/]{1,24})\s+(.+?)\s+(\d+(?:\.\d+)?)\s+(?:[^\d\n]{0,30}\s+)?(20\d{2}-\d{2}-\d{2})\*?\s+(20\d{2}-\d{2}-\d{2})\*?\s*$"
)
PDF_ROW_SIMPLE_RE = re.compile(
    r"^\s*(?:\d+\s+)?([A-Za-z][A-Za-z0-9_#.\-/]{1,24})\s+(.+?)\s+(\d+(?:\.\d+)?)\s+(20\d{2}[-/]\d{1,2}[-/]\d{1,2})\*?\s+(20\d{2}[-/]\d{1,2}[-/]\d{1,2})\*?"
)
QTY_INLINE_RE = re.compile(
    r"[（(]\s*(\d+(?:\.\d+)?\s*(?:m[³3²2]|km|m|t|kg|台|套|座|根|条|个|块|榀|项|MW|kW))\s*[）)]"
)
NOISE_QUALIFIER_RE = re.compile(
    r"(?:专项施工方案|施工技术方案|施工方案|专项方案|方案|总承包|EPC|项目|工程|标段|工区|一工区|二工区|抽水蓄能电站|水电站|电站|有限公司|中国水电|\d+标)"
)
STOP_TOKENS = {"施工", "系统", "工程", "专项", "处理", "项目", "安装", "建设", "结构", "作业", "综合", "临时"}


def _decode_bytes(raw: bytes) -> Tuple[str, str]:
    """Decode raw bytes safely before any delimiter split (GB18030 covers GBK/GB2312)."""
    for enc in ("utf-8-sig", "utf-8", "gb18030"):
        try:
            txt = raw.decode(enc)
            if "ERMHDR" in txt[:64] or "%T\t" in txt[:4096]:
                return txt, enc
        except UnicodeDecodeError:
            continue
    # Fallback for mixed-byte legacy P6 exports: decode strictly with gb18030 replacement
    if raw.startswith(b"ERMHDR") or b"%T\tTASK" in raw[:16384]:
        return raw.decode("gb18030", errors="replace"), "gb18030-replace"
    return raw.decode("latin1", errors="replace"), "latin1"


def _norm_date(raw: str) -> str:
    m = DATE_ISO_RE.search(raw or "")
    if not m:
        return ""
    try:
        d = datetime.date(int(m.group(1)), int(m.group(2)), int(m.group(3)))
        return d.isoformat()
    except ValueError:
        return ""


def _parse_float(raw: Any) -> Optional[float]:
    s = str(raw or "").strip().replace(",", "")
    if not s:
        return None
    try:
        return float(s)
    except ValueError:
        return None


def _derive_match_tokens(title: str, explicit_keywords: Optional[Sequence[str]] = None) -> List[str]:
    """Extract clean subject tokens + character bigrams (strips project prefix before station/project noun)."""
    if explicit_keywords:
        return [t.strip() for t in explicit_keywords if t and len(t.strip()) >= 2]
    t_str = (title or "").strip()
    t_str = re.sub(r"[（(][^）)]*[）)]", " ", t_str)
    # Strip generic project/site prefix up to the facility noun (e.g. `XX抽水蓄能电站` / `XX工程`)
    m_pref = re.search(r"(?:抽水蓄能电站|水电站|火电厂|变电站|电站|项目|工程|标段|工区)(.+)$", t_str)
    subject = m_pref.group(1) if (m_pref and len(m_pref.group(1).strip()) >= 3) else t_str
    subject = NOISE_QUALIFIER_RE.sub(" ", subject)
    raw_chunks = re.findall(r"[\u4e00-\u9fff]{2,}", subject)
    tokens: List[str] = []
    # Split on conjunctions first, then emit meaningful 2-6 char n-grams (purely morphological, zero domain words)
    clauses: List[str] = []
    for ch in raw_chunks:
        for part in re.split(r"[及与和的之于]+", ch):
            part = part.strip()
            if len(part) >= 2 and part not in STOP_TOKENS:
                clauses.append(part)
    for cl in clauses:
        if 2 <= len(cl) <= 8:
            tokens.append(cl)
        for win in (4, 3, 2):
            if len(cl) >= win:
                for i in range(len(cl) - win + 1):
                    sub = cl[i : i + win]
                    if sub not in STOP_TOKENS:
                        tokens.append(sub)
    out: List[str] = []
    seen = set()
    for t in tokens:
        if t not in seen:
            seen.add(t)
            out.append(t)
    return out[:36]


def parse_xer_file(path: Path) -> Dict[str, Any]:
    """Parse a Primavera P6 `.xer` file into normalized task/dependency/resource records."""
    raw = path.read_bytes()
    txt, enc = _decode_bytes(raw)
    if not txt.startswith("ERMHDR") and "%T\tTASK" not in txt:
        return {"ok": False, "reason": "not_xer"}

    tables: Dict[str, List[Dict[str, str]]] = {}
    cur_table: Optional[str] = None
    cur_fields: List[str] = []
    for line in txt.splitlines():
        if line.startswith("%T\t"):
            cur_table = line.split("\t", 1)[1].strip()
            tables.setdefault(cur_table, [])
            cur_fields = []
        elif line.startswith("%F\t"):
            cur_fields = line.split("\t")[1:]
        elif line.startswith("%R\t") and cur_table and cur_fields:
            vals = line.split("\t")[1:]
            tables[cur_table].append(dict(zip(cur_fields, vals)))  # noqa: B905

    proj_rows = tables.get("PROJECT") or []
    data_date = _norm_date(proj_rows[0].get("last_recalc_date", "")) if proj_rows else ""
    proj_short = proj_rows[0].get("proj_short_name", "") if proj_rows else ""

    wbs_name_by_id = {
        r.get("wbs_id", ""): str(r.get("wbs_name") or "").strip()
        for r in (tables.get("PROJWBS") or [])
        if r.get("wbs_id")
    }
    wbs_parent_by_id = {
        r.get("wbs_id", ""): str(r.get("parent_wbs_id") or "").strip()
        for r in (tables.get("PROJWBS") or [])
        if r.get("wbs_id")
    }
    rsrc_by_id = {
        r.get("rsrc_id", ""): {
            "name": str(r.get("rsrc_name") or r.get("rsrc_short_name") or "").strip(),
            "type": str(r.get("rsrc_type") or "").strip(),
        }
        for r in (tables.get("RSRC") or [])
        if r.get("rsrc_id")
    }

    def _wbs_path(wid: str) -> str:
        parts: List[str] = []
        seen = set()
        cur = wid
        while cur and cur not in seen and cur in wbs_name_by_id:
            seen.add(cur)
            parts.append(wbs_name_by_id[cur])
            cur = wbs_parent_by_id.get(cur, "")
        return " / ".join(reversed(parts[-4:]))

    tasks_by_id: Dict[str, Dict[str, Any]] = {}
    warnings: List[str] = []
    max_date = ""

    for r in tables.get("TASK") or []:
        tid = str(r.get("task_id") or "").strip()
        code = str(r.get("task_code") or "").strip()
        name = str(r.get("task_name") or "").strip()
        if not tid or not code:
            continue
        start = _norm_date(r.get("act_start_date") or "") or _norm_date(r.get("target_start_date") or "") or _norm_date(r.get("early_start_date") or "")
        finish = _norm_date(r.get("act_end_date") or "") or _norm_date(r.get("target_end_date") or "") or _norm_date(r.get("early_end_date") or "")
        if start and start > max_date:
            max_date = start
        if finish and finish > max_date:
            max_date = finish
        drtn_hr = _parse_float(r.get("target_drtn_hr_cnt"))
        rem_hr = _parse_float(r.get("remain_drtn_hr_cnt"))
        drtn_days: Optional[float] = None
        if drtn_hr is not None and drtn_hr >= 0:
            drtn_days = round(drtn_hr / 8.0, 1)
        elif start and finish:
            try:
                ds = datetime.date.fromisoformat(start)
                df = datetime.date.fromisoformat(finish)
                drtn_days = float((df - ds).days + 1)
            except ValueError:
                pass
        inline_qty = [m.group(1) for m in QTY_INLINE_RE.finditer(name)]
        tasks_by_id[tid] = {
            "source": path.name,
            "source_path": str(path),
            "format": "xer",
            "code": code,
            "name": name,
            "wbs": _wbs_path(str(r.get("wbs_id") or "")),
            "start": start,
            "finish": finish,
            "duration_days": drtn_days,
            "target_drtn_hr": drtn_hr,
            "remain_drtn_hr": rem_hr,
            "complete_pct": _parse_float(r.get("phys_complete_pct")),
            "status": str(r.get("status_code") or "").strip(),
            "inline_quantities": inline_qty,
            "quantities": [],
            "predecessors": [],
            "successors": [],
        }

    # Resolve TASKPRED logical links
    for r in tables.get("TASKPRED") or []:
        pred_id = str(r.get("pred_task_id") or "").strip()
        succ_id = str(r.get("task_id") or "").strip()
        if pred_id in tasks_by_id and succ_id in tasks_by_id:
            rel = str(r.get("pred_type") or "PR_FS").replace("PR_", "")
            tasks_by_id[succ_id]["predecessors"].append(f"{tasks_by_id[pred_id]['code']}({rel})")
            tasks_by_id[pred_id]["successors"].append(f"{tasks_by_id[succ_id]['code']}({rel})")

    # Resolve TASKRSRC quantities defensively (skip orphan task_ids cleanly)
    orphan_rsrc = 0
    for r in tables.get("TASKRSRC") or []:
        tid = str(r.get("task_id") or "").strip()
        if tid not in tasks_by_id:
            orphan_rsrc += 1
            continue
        rinfo = rsrc_by_id.get(str(r.get("rsrc_id") or ""), {})
        qty = _parse_float(r.get("target_qty"))
        if qty is not None:
            tasks_by_id[tid]["quantities"].append({
                "resource": rinfo.get("name") or str(r.get("rsrc_id") or ""),
                "qty": qty,
            })
    if orphan_rsrc:
        warnings.append(f"{path.name}: {orphan_rsrc} 条 TASKRSRC 指向未导出 TASK，已跳过")

    return {
        "ok": True,
        "file": path.name,
        "path": str(path),
        "format": "xer",
        "encoding": enc,
        "project_short_name": proj_short,
        "data_date": data_date,
        "latest_task_date": max_date,
        "tasks_total": len(tasks_by_id),
        "tables_present": sorted(tables.keys()),
        "warnings": warnings,
        "tasks": list(tasks_by_id.values()),
    }


def parse_schedule_pdf(path: Path) -> Dict[str, Any]:
    """Parse Gantt / P6 Classic Schedule Layout PDFs detected purely by header signature."""
    pdftotext = shutil.which("pdftotext")
    if not pdftotext:
        return {"ok": False, "reason": "no_pdftotext"}
    try:
        txt = subprocess.check_output(
            [pdftotext, "-layout", str(path), "-"],
            stderr=subprocess.DEVNULL,
            timeout=45,
        ).decode("utf-8", errors="ignore")
    except Exception as exc:
        return {"ok": False, "reason": f"pdftotext_err:{exc}"}
    if not PDF_HDR_RE.search(txt[:6000]):
        return {"ok": False, "reason": "no_schedule_header"}

    tasks: List[Dict[str, Any]] = []
    seen = set()
    max_date = ""
    for line in txt.splitlines():
        m = PDF_ROW_SIMPLE_RE.match(line)
        if not m:
            m = PDF_ROW_RE.match(line)
        if not m:
            continue
        code = m.group(1).strip()
        name = re.sub(r"\s{2,}.*$", "", m.group(2).strip()).strip()
        drtn = _parse_float(m.group(3))
        start = _norm_date(m.group(4))
        finish = _norm_date(m.group(5))
        if not code or not name or not start or not finish:
            continue
        key = (code, start, finish)
        if key in seen:
            continue
        seen.add(key)
        if finish > max_date:
            max_date = finish
        tasks.append({
            "source": path.name,
            "source_path": str(path),
            "format": "pdf_table",
            "code": code,
            "name": name,
            "wbs": "",
            "start": start,
            "finish": finish,
            "duration_days": drtn,
            "inline_quantities": [q.group(1) for q in QTY_INLINE_RE.finditer(name)],
            "quantities": [],
            "predecessors": [],
            "successors": [],
        })
    if not tasks:
        return {"ok": False, "reason": "no_rows_parsed"}
    return {
        "ok": True,
        "file": path.name,
        "path": str(path),
        "format": "pdf_table",
        "encoding": "pdftotext-utf8",
        "data_date": max_date,
        "latest_task_date": max_date,
        "tasks_total": len(tasks),
        "warnings": [],
        "tasks": tasks,
    }


def parse_schedule_xlsx(path: Path) -> Dict[str, Any]:
    """Parse generic Excel schedules matched strictly by semantic column headers."""
    try:
        import openpyxl  # noqa: PLC0415
    except ImportError:
        return {"ok": False, "reason": "no_openpyxl"}
    try:
        wb = openpyxl.load_workbook(path, read_only=True, data_only=True)
    except Exception as exc:
        return {"ok": False, "reason": f"xlsx_err:{exc}"}

    tasks: List[Dict[str, Any]] = []
    max_date = ""
    try:
        for sn in wb.sheetnames:
            ws = wb[sn]
            hdr_map: Optional[Dict[str, int]] = None
            for r_idx, row in enumerate(ws.iter_rows(values_only=True), 1):
                cells = [("" if c is None else str(c).strip()) for c in row]
                if hdr_map is None:
                    if r_idx > 15:
                        break
                    norm = [re.sub(r"\s+", "", c) for c in cells]
                    i_start = next((i for i, c in enumerate(norm) if "开始" in c or c.lower() == "start"), -1)
                    i_end = next((i for i, c in enumerate(norm) if "完成" in c or "结束" in c or c.lower() == "finish"), -1)
                    i_name = next((i for i, c in enumerate(norm) if any(k in c for k in ("作业名称", "任务名称", "工序", "部位", "节点名称", "名称"))), -1)
                    i_code = next((i for i, c in enumerate(norm) if any(k in c for k in ("作业代码", "编码", "序号"))), -1)
                    i_dur = next((i for i, c in enumerate(norm) if "工期" in c or "天数" in c), -1)
                    i_qty = next((i for i, c in enumerate(norm) if "工程量" in c or "规模" in c), -1)
                    if i_start >= 0 and i_end >= 0 and i_name >= 0:
                        hdr_map = {"start": i_start, "end": i_end, "name": i_name, "code": i_code, "dur": i_dur, "qty": i_qty}
                    continue
                if max(hdr_map["start"], hdr_map["end"], hdr_map["name"]) >= len(cells):
                    continue
                name = cells[hdr_map["name"]]
                start = _norm_date(cells[hdr_map["start"]])
                finish = _norm_date(cells[hdr_map["end"]])
                if not name or not start or not finish:
                    continue
                if finish > max_date:
                    max_date = finish
                code = cells[hdr_map["code"]] if hdr_map["code"] >= 0 and hdr_map["code"] < len(cells) else ""
                dur = _parse_float(cells[hdr_map["dur"]]) if hdr_map["dur"] >= 0 and hdr_map["dur"] < len(cells) else None
                qty = cells[hdr_map["qty"]] if hdr_map["qty"] >= 0 and hdr_map["qty"] < len(cells) else ""
                tasks.append({
                    "source": f"{path.name}::{sn}",
                    "source_path": str(path),
                    "format": "xlsx",
                    "code": code,
                    "name": name,
                    "wbs": sn,
                    "start": start,
                    "finish": finish,
                    "duration_days": dur,
                    "inline_quantities": [qty] if qty else [],
                    "quantities": [],
                    "predecessors": [],
                    "successors": [],
                })
    finally:
        wb.close()

    if not tasks:
        return {"ok": False, "reason": "no_schedule_sheet"}
    return {
        "ok": True,
        "file": path.name,
        "path": str(path),
        "format": "xlsx",
        "encoding": "openpyxl",
        "data_date": max_date,
        "latest_task_date": max_date,
        "tasks_total": len(tasks),
        "warnings": [],
        "tasks": tasks,
    }


def _cover_idf_score(
    text: str, tokens: Sequence[str], idf_map: Dict[str, float]
) -> Tuple[float, List[str]]:
    """Non-overlapping highest-IDF span coverage to prevent generic n-gram double-counting."""
    if not text:
        return 0.0, []
    # Rank tokens by IDF first (entity rarity beats generic process suffix), then longer span.
    ranked = sorted(
        (t for t in tokens if idf_map.get(t, 0.0) > 0.15),
        key=lambda t: (idf_map.get(t, 0.0), len(t)),
        reverse=True,
    )
    used = [False] * len(text)
    total = 0.0
    hits: List[str] = []
    for t in ranked:
        pos = text.find(t)
        while pos != -1:
            end = pos + len(t)
            if not any(used[pos:end]):
                for i in range(pos, end):
                    used[i] = True
                total += idf_map[t] * (1.5 if len(t) >= 3 else 1.0)
                hits.append(t)
                break
            pos = text.find(t, pos + 1)
    return total, hits


def _score_task_match(
    task: Dict[str, Any], tokens: Sequence[str], idf_map: Dict[str, float]
) -> Tuple[float, List[str]]:
    """Non-overlapping IDF coverage normalizing inline conjunctions (e.g. `开挖及支护` == `开挖支护`)."""
    name_raw = str(task.get("name") or "")
    name = re.sub(r"[及与和、\s]+", "", name_raw)
    leaf_wbs = re.sub(r"[及与和、\s]+", "", str(task.get("wbs") or "").split("/")[-1].strip())
    name_score, name_hits = _cover_idf_score(name, tokens, idf_map)
    # In P6 WBS trees, identity often lives in leaf WBS (`进厂交通洞`, `尾闸室`) while activity name is generic.
    wbs_score, wbs_hits = _cover_idf_score(leaf_wbs, tokens, idf_map)
    # Avoid counting the exact same token twice across name and leaf WBS; credit WBS only for uncovered tokens.
    name_covered_chars = set("".join(name_hits))
    unique_wbs_score = 0.0
    unique_wbs_hits: List[str] = []
    for t in wbs_hits:
        if any(ch not in name_covered_chars for ch in t) and t not in name_hits:
            unique_wbs_score += idf_map[t] * (1.5 if len(t) >= 3 else 1.0)
            unique_wbs_hits.append(f"wbs:{t}")
    # Also retain leaf_wbs bonus when activity name had zero hits (generic activity under matching WBS).
    score = name_score + (unique_wbs_score if name_hits else wbs_score)
    hits = name_hits + (unique_wbs_hits if name_hits else [f"wbs:{t}" for t in wbs_hits])
    return round(score, 3), hits


def extract_schedule_nodes(
    source_dirs: Sequence[Path],
    title: str = "",
    explicit_keywords: Optional[Sequence[str]] = None,
    max_matched: int = 30,
) -> Dict[str, Any]:
    """Scan directories generically for `.xer` / schedule PDF / schedule `.xlsx` and rank latest authoritative match."""
    files: List[Path] = []
    seen_p = set()
    for d in source_dirs:
        if not d.is_dir():
            continue
        for ext in ("*.xer", "*.XER", "*.pdf", "*.PDF", "*.xlsx", "*.XLSX"):
            for p in sorted(d.rglob(ext)):
                if p.name.startswith("~$"):
                    continue
                rp = str(p.resolve())
                if rp not in seen_p:
                    seen_p.add(rp)
                    files.append(p)

    parsed_sources: List[Dict[str, Any]] = []
    all_warnings: List[str] = []
    for p in files:
        suf = p.suffix.lower()
        if suf == ".xer":
            res = parse_xer_file(p)
        elif suf == ".pdf":
            res = parse_schedule_pdf(p)
        elif suf == ".xlsx":
            res = parse_schedule_xlsx(p)
        else:
            continue
        if res.get("ok"):
            res["mtime_iso"] = datetime.datetime.fromtimestamp(p.stat().st_mtime).isoformat(timespec="seconds")
            parsed_sources.append(res)
            all_warnings.extend(res.get("warnings") or [])

    # Sort newest/richest authoritative sources first (structured `.xer` beats PDF; newer data_date/mtime wins)
    fmt_prio = {"xer": 0, "xlsx": 1, "pdf_table": 2}
    tokens = _derive_match_tokens(title, explicit_keywords)

    # Compute corpus IDF across ALL tasks so site/project-wide terms automatically drop near zero
    all_tasks = [t for src in parsed_sources for t in (src.get("tasks") or [])]
    n_docs = max(1, len(all_tasks))
    idf_map: Dict[str, float] = {}
    for tok in tokens:
        df = sum(1 for t in all_tasks if tok in str(t.get("name") or "") or tok in str(t.get("wbs") or "").split("/")[-1])
        idf_map[tok] = round(math.log((n_docs + 1.0) / (df + 1.0)) + 0.1, 3)

    matched_candidates: List[Tuple[Tuple[float, int, str, int], Dict[str, Any]]] = []
    for src in parsed_sources:
        for t in src.get("tasks") or []:
            score, hits = _score_task_match(t, tokens, idf_map)
            # Require at least one genuine task-name hit (or strong >= 5.0 IDF leaf-WBS hit)
            has_name_hit = any(not h.startswith("wbs:") for h in hits)
            if score >= (2.8 if has_name_hit else 6.0) and hits:
                entry = dict(t)
                entry["match_score"] = score
                entry["matched_tokens"] = hits[:8]
                entry["source_data_date"] = src.get("data_date") or ""
                entry["source_mtime"] = src.get("mtime_iso") or ""
                matched_candidates.append(
                    (
                        (
                            -score,
                            fmt_prio.get(src["format"], 9),
                            "",
                            -int(src.get("tasks_total") or 0),
                        ),
                        entry,
                    )
                )

    # Sort deterministically: highest match_score, structured format first, newest source date/mtime, largest schedule
    matched_candidates.sort(
        key=lambda item: (
            item[1]["match_score"],
            -fmt_prio.get(item[1]["format"], 9),
            item[1].get("source_data_date") or "",
            item[1].get("source_mtime") or "",
        ),
        reverse=True,
    )

    # Deduplicate by `(code, name, start, finish, duration_days)` and keep only relevant top-band hits
    top_score = matched_candidates[0][1]["match_score"] if matched_candidates else 0.0
    rel_floor = max(2.8, round(top_score * 0.30, 3))
    dedup_matched: List[Dict[str, Any]] = []
    seen_task_keys = set()
    for _k, entry in matched_candidates:
        if entry["match_score"] < rel_floor:
            break
        tk = (entry.get("code"), entry.get("name"), entry.get("start"), entry.get("finish"), entry.get("duration_days"))
        if tk in seen_task_keys:
            continue
        seen_task_keys.add(tk)
        dedup_matched.append(entry)
        if len(dedup_matched) >= max_matched:
            break

    sources_summary = [
        {
            "file": s["file"],
            "path": s["path"],
            "format": s["format"],
            "encoding": s.get("encoding", ""),
            "data_date": s.get("data_date", ""),
            "latest_task_date": s.get("latest_task_date", ""),
            "mtime_iso": s.get("mtime_iso", ""),
            "tasks_total": s.get("tasks_total", 0),
        }
        for s in sorted(parsed_sources, key=lambda x: (fmt_prio.get(x["format"], 9), x.get("mtime_iso", "")))
    ]
    return {
        "schema_version": "schedule-nodes-1",
        "title": title,
        "match_tokens": tokens,
        "sources_count": len(sources_summary),
        "sources": sources_summary,
        "matched_count": len(dedup_matched),
        "matched_tasks": dedup_matched,
        "warnings": all_warnings,
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="Generic Primavera XER / Gantt PDF / Excel schedule extractor.")
    ap.add_argument("--source", action="append", required=True, help="Directory to scan recursively (repeatable)")
    ap.add_argument("--title", default="", help="Engineering plan title for semantic task matching")
    ap.add_argument("--keywords", default="", help="Optional comma-separated task matching keywords")
    ap.add_argument("--out", required=True, help="Output JSON path (e.g. schedule_nodes.json)")
    args = ap.parse_args()

    kws = [x.strip() for x in args.keywords.split(",") if x.strip()] if args.keywords else None
    result = extract_schedule_nodes([Path(s) for s in args.source], title=args.title, explicit_keywords=kws)
    out_p = Path(args.out)
    out_p.parent.mkdir(parents=True, exist_ok=True)
    out_p.write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
    print(
        f"SCHEDULE DONE: sources={result['sources_count']} matched={result['matched_count']} "
        f"warnings={len(result['warnings'])} out={out_p}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
