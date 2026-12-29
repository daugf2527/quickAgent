#!/usr/bin/env python3
"""
verify_standards_and_clauses.py — 100% 归口 rag-go 单一真源的规范台账、
第2章↔第4～9章双向零孤儿闭合、书名精确核对与强制性条文原件核验器。

设计原则（零 Python 标准号正则、零考题硬编码、零僵尸参数）：
1. 标准号识别、废止/替代、/T前缀错配、错旧书名、部令失效、重复法规、45项淘汰工艺、
   强条局部废止（SIGNED_CLAUSE_REPEAL）与即将换版提示 100% 委托 rag-go `POST /api/v1/standards/check-batch`；
2. 第2章（02-basis.md）↔ 第9/10章及第4～8章（含批注）孤儿标准核对全部基于 rag-go 返回的 `extracted_codes`；
3. 书名核对复用 `eng_14ju/mod.rs` 同款零魔数规范化比对（去标点空白与可选 YYYY年版 后缀后与 `standard_name` 精确比较）；
4. 强制性条文逐条通过 `POST /api/v1/retriever` 核验：独立条号命中、非条文说明/目次、实质双字重合度 >= 0.25。
"""
from __future__ import annotations

import argparse
import datetime
import json
import os
import pathlib
import re
import urllib.request
from typing import Any, Dict, List, Optional, Pattern, Set, Tuple

DEFAULT_CONTROLLED_LIBS = ["现行规范库", "红线安全库"]
COMMENT_RE = re.compile(r"〖\s*批注\s*[｜|:：]\s*[^〗]*〗|【\s*批注\s*[｜|:：]\s*[^】]*】")
CLAUSE_NO_RE = re.compile(r"^\d+(?:\.\d+){1,4}$")
NON_BODY_SECTION_KEYWORDS = ("条文说明", "条文解释", "起草说明", "目次", "目录", "前言", "废止的")
NON_MANDATORY_TABLE_MARKERS = ("非强条", "内控参照", "推荐性", "参照条文")
TABLE_CAPTION_LINE_RE = re.compile(r"^\s*(?:#{2,4}\s+|[-*]\s+|\*\*)?表\s*\d")
ANNOUNCEMENT_OR_COVER_RE = re.compile(
    r"(?:住房和城乡建设部公告|国家标准化管理委员会公告|关于发布国家标准|废止的现行工程建设标准|UDC\s*\d)"
)
COMMENTARY_BODY_RE = re.compile(
    r"(?:这两条是对|本条是对|本条规定了|本条系|本条明确了|条文说明|条文解释|系对原标准|原规范第\s*\d+(?:\.\d+)*\s*条)"
)
COMMENTARY_ROLE_MARKERS = ("commentary", "explanation", "toc", "preface", "catalog")


def is_commentary_chunk(snippet: str, section_path: str = "", text_role: str = "") -> bool:
    """Detect commentary/TOC/cover/announcement/repeal-list chunks (SSOT helper)."""
    sec_p = str(section_path or "")
    if any(nb in sec_p for nb in NON_BODY_SECTION_KEYWORDS):
        return True
    role = str(text_role or "").strip().lower()
    if role and any(mk in role for mk in COMMENTARY_ROLE_MARKERS):
        return True
    txt = str(snippet or "").strip()
    if not txt:
        return False
    head = txt[:220]
    return bool(COMMENTARY_BODY_RE.search(head) or ANNOUNCEMENT_OR_COVER_RE.search(head))


def normalize_base_clause_no(raw: str) -> str:
    """Strip sub-item parentheticals like `7.2.4（2）` -> `7.2.4`."""
    return re.split(r"[（(]", str(raw or "").strip(), maxsplit=1)[0].strip()

INDUSTRY_TO_SECTOR = {
    "pumped_storage_power": "水电",
    "hydropower": "水电",
    "water_conservancy": "水利",
    "transport": "公路",
    "highway": "公路",
    "municipal": "市政",
    "construction": "房建",
}


def norm_code(raw: str) -> str:
    s = re.sub(r"\s+", "", str(raw or "").upper())
    return s.replace("－", "-").replace("—", "-").replace("–", "-")


def is_recommended_code(code: str) -> bool:
    return "/T" in norm_code(code)


def is_full_mandatory_gb55(code: str) -> bool:
    return bool(re.match(r"^GB55\d{3}-\d{4}$", norm_code(code)))


def norm_std_title(s: str) -> str:
    drop = set("《》“”\"'()（）·—–-_:：,，;；、")
    return "".join(ch.lower() for ch in str(s or "") if (not ch.isspace()) and (ch not in drop))


def split_title_edition_year(norm_t: str) -> Tuple[str, str]:
    if norm_t.endswith("年版") and len(norm_t) >= 6 and norm_t[-6:-2].isdigit():
        return norm_t[:-6], norm_t[-6:-2]
    return norm_t, ""


def chunk_texts_for_batch(text: str, max_chunk_chars: int = 12000) -> List[str]:
    if not text:
        return []
    out: List[str] = []
    cur: List[str] = []
    cur_len = 0
    for ln in text.splitlines(True):
        if cur_len + len(ln) > max_chunk_chars and cur:
            out.append("".join(cur))
            cur = [ln]
            cur_len = len(ln)
        else:
            cur.append(ln)
            cur_len += len(ln)
    if cur:
        out.append("".join(cur))
    return out


def http_post_json(url: str, payload: dict, timeout: int = 25) -> dict:
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    headers = {"Content-Type": "application/json"}
    token = os.environ.get("RAG_V2_TOKEN", "").strip()
    if token:
        headers["Authorization"] = f"Bearer {token}"
    req = urllib.request.Request(
        url,
        data=json.dumps(payload, ensure_ascii=False).encode("utf-8"),
        headers=headers,
        method="POST",
    )
    with opener.open(req, timeout=timeout) as resp:
        return json.loads(resp.read().decode("utf-8"))


def http_get_json(url: str, timeout: int = 10) -> dict:
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    headers = {}
    token = os.environ.get("RAG_V2_TOKEN", "").strip()
    if token:
        headers["Authorization"] = f"Bearer {token}"
    req = urllib.request.Request(url, headers=headers, method="GET")
    with opener.open(req, timeout=timeout) as resp:
        return json.loads(resp.read().decode("utf-8"))


def get_controlled_libraries(rag_url: str) -> List[str]:
    try:
        data = http_get_json(f"{rag_url.rstrip('/')}/api/v1/libraries", timeout=10)
        libs = data.get("controlled_libraries")
        if isinstance(libs, list) and libs:
            return [str(x) for x in libs]
    except Exception:
        pass
    return list(DEFAULT_CONTROLLED_LIBS)


def strip_comments(text: str) -> str:
    return COMMENT_RE.sub("", text or "")


def call_check_batch(
    rag_url: str,
    texts: List[str],
    eval_day: str,
    sector: str = "",
    timeout: int = 30,
) -> Dict[str, Any]:
    clean_chunks: List[str] = []
    for t in texts:
        clean_chunks.extend(chunk_texts_for_batch(t))
    if not clean_chunks:
        return {"ok": True, "extracted_codes": [], "lifecycle_records": []}
    # Keep total payload well below rag-go 4MB body limit
    agg: Dict[str, Any] = {}
    cur_batch: List[str] = []
    cur_bytes = 0
    batches: List[List[str]] = []
    for ch in clean_chunks:
        cb = len(ch.encode("utf-8"))
        if cur_bytes + cb > 900_000 and cur_batch:
            batches.append(cur_batch)
            cur_batch = [ch]
            cur_bytes = cb
        else:
            cur_batch.append(ch)
            cur_bytes += cb
    if cur_batch:
        batches.append(cur_batch)

    list_keys = (
        "extracted_codes",
        "lifecycle_records",
        "abolished_alerts",
        "related_abolished_alerts",
        "prefix_mismatch_alerts",
        "malformed_code_alerts",
        "old_title_alerts",
        "regulation_alerts",
        "duplicate_regulation_alerts",
        "eliminated_process_alerts",
        "scope_mismatch_alerts",
        "redline_override_notices",
        "upcoming_notices",
        "unmatched_codes",
    )
    for b in batches:
        payload: dict = {"texts": b, "as_of_date": eval_day}
        if sector:
            payload["project_context"] = {"sector": sector}
        resp = http_post_json(f"{rag_url.rstrip('/')}/api/v1/standards/check-batch", payload, timeout=timeout)
        if not agg:
            agg = dict(resp)
        else:
            for k in list_keys:
                prev = list(agg.get(k) or [])
                prev.extend(resp.get(k) or [])
                agg[k] = prev
    # Deduplicate string list keys
    for sk in ("extracted_codes", "unmatched_codes"):
        if sk in agg:
            agg[sk] = sorted({norm_code(x) for x in (agg.get(sk) or []) if str(x).strip()})
    return agg


def extract_codes_via_rag(rag_url: str, text: str, eval_day: str, sector: str = "") -> Set[str]:
    if not text or not text.strip():
        return set()
    resp = call_check_batch(rag_url, [text], eval_day, sector=sector, timeout=25)
    return {norm_code(c) for c in (resp.get("extracted_codes") or []) if str(c).strip()}


def parse_markdown_tables_with_caption(md_text: str) -> List[Tuple[str, List[List[str]]]]:
    lines = strip_comments(md_text).splitlines()
    tables: List[Tuple[str, List[List[str]]]] = []
    i = 0
    while i < len(lines):
        if (
            lines[i].strip().startswith("|")
            and i + 1 < len(lines)
            and re.match(r"^\|\s*:?-{2,}", lines[i + 1].strip())
        ):
            caption = ""
            j = i - 1
            while j >= 0:
                prev = lines[j].strip()
                if prev:
                    caption = prev
                    break
                j -= 1
            rows: List[List[str]] = []
            while i < len(lines) and lines[i].strip().startswith("|"):
                s = lines[i].strip()
                if not re.match(r"^\|\s*:?-{2,}", s):
                    rows.append([c.strip() for c in s.strip("|").split("|")])
                i += 1
            if len(rows) >= 2:
                tables.append((caption, rows))
            continue
        i += 1
    return tables


def parse_markdown_tables(md_text: str) -> List[List[List[str]]]:
    return [rows for _, rows in parse_markdown_tables_with_caption(md_text)]


def _is_non_mandatory_table(caption: str, hdr: List[str]) -> bool:
    # Only trust caption markers on actual table-caption lines (never match prose 导语 mentioning "非强条/推荐性")
    cap_clean = (caption or "").strip()
    if TABLE_CAPTION_LINE_RE.match(cap_clean) and any(mk in cap_clean for mk in NON_MANDATORY_TABLE_MARKERS):
        return True
    hdr_blob = " ".join(hdr or [])
    return "强制性条文" not in hdr_blob and any(mk in hdr_blob for mk in NON_MANDATORY_TABLE_MARKERS)


def _match_code_in_cell(cell_text: str, known_codes: Set[str]) -> str:
    """Resolve standard code in a table cell strictly against rag-go's extracted_codes set (no local code regex)."""
    cell_norm = norm_code(cell_text)
    if not cell_norm:
        return ""
    for kc in sorted(known_codes, key=len, reverse=True):
        if kc and kc in cell_norm:
            return kc
    return ""


def parse_mandatory_rows_from_md(mand_md: str, known_codes: Set[str]) -> List[Dict[str, str]]:
    out: List[Dict[str, str]] = []
    for caption, rows in parse_markdown_tables_with_caption(mand_md):
        hdr = rows[0]
        if _is_non_mandatory_table(caption, hdr):
            continue
        if not any("条文号" in h for h in hdr):
            continue
        if any("检查结论" in h or "执行情况" in h for h in hdr):
            continue
        i_std = next((idx for idx, h in enumerate(hdr) if any(k in h for k in ("规范", "标准"))), None)
        i_cls = next((idx for idx, h in enumerate(hdr) if "条文号" in h), None)
        i_txt = next((idx for idx, h in enumerate(hdr) if any(k in h for k in ("内容", "要求", "强条"))), None)
        i_sec = next((idx for idx, h in enumerate(hdr) if any(k in h for k in ("落实", "状态", "章节"))), None)
        if i_std is None or i_cls is None:
            continue
        for r in rows[1:]:
            if max(i_std, i_cls) >= len(r):
                continue
            std_cell = r[i_std]
            nc = _match_code_in_cell(std_cell, known_codes)
            out.append({
                "standardName": std_cell,
                "standardCode": nc,
                "normCode": nc,
                "clauseNo": r[i_cls].strip(),
                "clauseText": r[i_txt].strip() if (i_txt is not None and i_txt < len(r)) else "",
                "chapterTarget": r[i_sec].strip() if (i_sec is not None and i_sec < len(r)) else "",
            })
    return out


def parse_mandatory_check_rows_from_md(mand_md: str, known_codes: Set[str]) -> List[Dict[str, str]]:
    out: List[Dict[str, str]] = []
    for caption, rows in parse_markdown_tables_with_caption(mand_md):
        hdr = rows[0]
        if _is_non_mandatory_table(caption, hdr):
            continue
        if not any("检查结论" in h or "执行情况" in h for h in hdr):
            continue
        i_std = next((idx for idx, h in enumerate(hdr) if any(k in h for k in ("规范", "标准"))), None)
        i_cls = next((idx for idx, h in enumerate(hdr) if "条文" in h and idx != i_std), None)
        if i_std is None:
            continue
        for r in rows[1:]:
            if i_std >= len(r):
                continue
            std_cell = r[i_std]
            nc = _match_code_in_cell(std_cell, known_codes)
            cls_cell = r[i_cls].strip() if (i_cls is not None and i_cls < len(r)) else ""
            m_cno = re.search(r"(\d+(?:\.\d+){1,4})", cls_cell)
            out.append({
                "normCode": nc,
                "clauseNo": m_cno.group(1) if m_cno else "",
                "raw": std_cell[:60],
            })
    return out


def _check_exact_title_matches(
    ch2_text: str,
    mand_text: str,
    lifecycle_records: List[Dict[str, Any]],
    known_codes: Set[str],
) -> List[Tuple[str, str, str]]:
    """Zero-magic-number exact normalized title verification matching eng_14ju/mod.rs SSOT logic."""
    official_names: Dict[str, Tuple[str, str]] = {}
    for rec in lifecycle_records or []:
        if not isinstance(rec, dict):
            continue
        nc = norm_code(rec.get("standard_code") or "")
        nm = str(rec.get("standard_name") or "").strip()
        if nc and nm and nc not in official_names:
            official_names[nc] = (str(rec.get("standard_code") or nc), nm)
    if not official_names:
        return []

    hits: List[Tuple[str, str, str]] = []
    seen: Set[Tuple[str, str]] = set()
    for fname, txt in (("02-basis.md", ch2_text), ("09-mandatory.md", mand_text)):
        if not txt:
            continue
        clean = strip_comments(txt)
        for rows in parse_markdown_tables(clean):
            hdr = rows[0]
            i_nm = next((i for i, h in enumerate(hdr) if "名称" in h and "编号" not in h), None)
            i_cd = next((i for i, h in enumerate(hdr) if "编号" in h or "标准号" in h), None)
            i_combined = next((i for i, h in enumerate(hdr) if "名称" in h and "编号" in h), None)
            for r in rows[1:]:
                if i_nm is not None and i_cd is not None and max(i_nm, i_cd) < len(r):
                    nc = _match_code_in_cell(r[i_cd], known_codes)
                    raw_written = r[i_nm].strip().strip("《》")
                elif i_combined is not None and i_combined < len(r):
                    cell = r[i_combined].strip()
                    nc = _match_code_in_cell(cell, known_codes)
                    m_bt = re.search(r"《([^》]+)》", cell)
                    raw_written = m_bt.group(1).strip() if m_bt else ""
                else:
                    continue
                if not nc or nc not in official_names or (fname, nc) in seen or not raw_written:
                    continue
                canon_code, off_name = official_names[nc]
                base_act, yr_act = split_title_edition_year(norm_std_title(raw_written))
                base_exp, yr_exp = split_title_edition_year(norm_std_title(off_name))
                if not base_act or not base_exp:
                    continue
                yr_conflict = bool(yr_act and yr_exp and yr_act != yr_exp)
                if base_act != base_exp or yr_conflict:
                    seen.add((fname, nc))
                    hits.append((
                        fname,
                        f"{canon_code}: 《{raw_written}》",
                        f"标准书名与官方台账不一致：表内写《{raw_written}》，官方权威书名为《{off_name}》（{canon_code}）！",
                    ))
    return hits


def extract_cjk_bigrams(text: str) -> Set[str]:
    clean = re.sub(r"[^\u4e00-\u9fff]+", "", text or "")
    if len(clean) < 2:
        return set()
    return {clean[i : i + 2] for i in range(len(clean) - 1)}


def clause_number_regex(clause_no: str) -> Pattern[str]:
    esc = re.escape(clause_no.strip())
    return re.compile(rf"(?<!\d){esc}(?!\d|\.\d)")


def verify_single_clause_online(
    rag_url: str,
    libs: List[str],
    std_code: str,
    clause_no: str,
    clause_text: str,
    timeout: int = 20,
) -> Dict[str, Any]:
    """Verify a mandatory clause against live rag-go /api/v1/retriever (strict non-commentary + bigram >= 0.25)."""
    nc = norm_code(std_code)
    kw_hint = "".join(re.findall(r"[\u4e00-\u9fff]+", clause_text or ""))[:10]
    for query in (f"{std_code} {clause_no} {kw_hint}".strip(), f"{std_code} {clause_no}".strip()):
        try:
            res = http_post_json(
                f"{rag_url.rstrip('/')}/api/v1/retriever",
                {
                    "message": query,
                    "selected_libraries": libs,
                    "search_mode": "keyword",
                    "enable_rerank": False,
                    "text_top_k": 8,
                },
                timeout=timeout,
            )
        except Exception as exc:
            return {"status": "rag_error", "error": f"{type(exc).__name__}: {exc}", "matched_chunk": None}

        same_std_matches = [m for m in (res.get("text_matches") or []) if norm_code(m.get("standard_code", "")) == nc]
        if not same_std_matches:
            if query.endswith(clause_no):
                return {"status": "std_not_in_kb", "matched_chunk": None}
            continue

        c_pat = clause_number_regex(clause_no)
        exact_hits = []
        saw_commentary = False
        for m in same_std_matches:
            sec_p = str(m.get("section_path") or "")
            snip = str(m.get("snippet") or "")
            role = str(m.get("text_role") or "")
            if is_commentary_chunk(snip, sec_p, role):
                saw_commentary = True
                continue
            blob = f"{snip}\n{m.get('prev_snippet') or ''}\n{m.get('next_snippet') or ''}"
            if c_pat.search(blob):
                exact_hits.append(m)
        if not exact_hits:
            if saw_commentary and query.endswith(clause_no):
                return {"status": "commentary_only", "matched_chunk": None}
            continue

        claim_bg = extract_cjk_bigrams(clause_text)
        best_overlap = 0.0
        best_hit = exact_hits[0]
        best_excerpt = ""
        for m in exact_hits:
            blob = f"{m.get('snippet') or ''}\n{m.get('next_snippet') or ''}"
            mp = c_pat.search(blob)
            window = blob[mp.start() : mp.start() + 360] if mp else blob[:360]
            win_bg = extract_cjk_bigrams(window)
            ov = (len(claim_bg & win_bg) / max(1, len(claim_bg))) if claim_bg else 1.0
            if ov > best_overlap:
                best_overlap = ov
                best_hit = m
                best_excerpt = window.replace("\n", " ")[:220]

        if claim_bg and best_overlap < 0.25:
            return {
                "status": "clause_text_mismatch",
                "overlap": round(best_overlap, 3),
                "chunk_id": best_hit.get("chunk_id"),
                "page_ref": best_hit.get("page_ref") or best_hit.get("page_start"),
                "kb_excerpt": best_excerpt,
            }
        return {
            "status": "verified",
            "overlap": round(best_overlap, 3),
            "chunk_id": best_hit.get("chunk_id"),
            "binding_force": best_hit.get("binding_force"),
            "binding_force_label": best_hit.get("binding_force_label"),
            "page_ref": best_hit.get("page_ref") or best_hit.get("page_start"),
            "kb_excerpt": best_excerpt,
        }

    return {"status": "clause_not_found", "matched_chunk": None}


def run_verification(
    chapters_dir: Optional[pathlib.Path] = None,
    basis_md_path: Optional[pathlib.Path] = None,
    rag_url: Optional[str] = None,
    as_of_date: Optional[str] = None,
    industry: str = "",
    skip_online_clauses: bool = False,
    strict_rag: bool = False,
) -> Dict[str, Any]:
    base_url = (rag_url or os.environ.get("RAG_V2_BASE_URL") or "http://127.0.0.1:8082").rstrip("/")
    eval_day = as_of_date or datetime.date.today().strftime("%Y-%m-%d")
    sector = INDUSTRY_TO_SECTOR.get((industry or "").strip().lower(), "")
    findings: List[Dict[str, str]] = []

    def add(rule_id: str, severity: str, target: str, match: str, msg: str) -> None:
        findings.append({
            "ruleId": rule_id,
            "severity": severity,
            "file": target,
            "match": match,
            "message": msg,
        })

    ch2_text = ""
    mand_text = ""
    mand_fname = "09-mandatory.md"
    all_clean_texts: List[str] = []
    ch4_8_texts: List[Tuple[str, str]] = []

    if chapters_dir and chapters_dir.is_dir():
        for p in sorted(chapters_dir.glob("*.md")):
            txt = p.read_text(encoding="utf-8", errors="ignore")
            all_clean_texts.append(strip_comments(txt))
            if p.name.startswith("02-"):
                ch2_text = txt
            if re.match(r"^(?:0[13-9]|10)-", p.name):
                ch4_8_texts.append((p.name, txt))
            if p.name.startswith("10-mandatory") or (p.name.startswith("09-mandatory") and not mand_text):
                mand_text = txt
                mand_fname = p.name
    if basis_md_path and basis_md_path.is_file():
        ch2_text = basis_md_path.read_text(encoding="utf-8", errors="ignore")
        if not all_clean_texts:
            all_clean_texts.append(strip_comments(ch2_text))

    # 1. Single source of truth: full-text check-batch via rag-go std_code_grammar.go
    rag_available = True
    batch_resp: Dict[str, Any] = {}
    all_extracted_codes: Set[str] = set()
    try:
        batch_resp = call_check_batch(base_url, all_clean_texts, eval_day, sector=sector, timeout=35)
        all_extracted_codes = {norm_code(x) for x in (batch_resp.get("extracted_codes") or [])}
        alert_map = (
            ("abolished_alerts", "RL-STD-ABOLISHED", "引用了已废止或被替代标准"),
            ("prefix_mismatch_alerts", "RL-STD-PREFIX-MISMATCH", "标准代号前缀（/T）错配"),
            ("malformed_code_alerts", "RL-STD-MALFORMED", "标准编号格式残缺或错误"),
            ("old_title_alerts", "RL-STD-OLD-TITLE", "引用了已退休旧标准书名"),
            ("regulation_alerts", "RL-REGULATION-ALERT", "法规/部令已废止或失效"),
            ("duplicate_regulation_alerts", "RL-REGULATION-DUPLICATE", "同一法规重复引用或版次冲突"),
            ("eliminated_process_alerts", "RL-ELIMINATED-PROCESS", "命中国家禁用/淘汰施工工艺"),
            ("scope_mismatch_alerts", "RL-STD-SCOPE-MISMATCH", "标准地域/行业适用范围不匹配"),
        )
        for key, rid, label in alert_map:
            for al in (batch_resp.get(key) or []):
                if key == "scope_mismatch_alerts" and isinstance(al, dict):
                    rc_kind = str(al.get("risk_class") or "").strip()
                    sev_raw = str(al.get("severity") or "").strip().lower()
                    if sev_raw == "info" or rc_kind == "TRANSITION_EARLY_ADOPTION_ALLOWED":
                        continue
                match_txt = str((al.get("standard_code") or al.get("title") or al.get("name") or al) if isinstance(al, dict) else al)[:80]
                add(rid, "HARD_FAIL", "all", match_txt, f"{label}（基准日 {eval_day}）：{json.dumps(al, ensure_ascii=False)[:220]}")
    except Exception as exc:
        rag_available = False
        add(
            "RL-RAG-UNREACHABLE",
            "HARD_FAIL" if strict_rag else "WARN",
            "rag-go",
            base_url,
            f"无法连接 rag-go ({base_url}) 进行实时台账核验：{type(exc).__name__}: {exc}",
        )

    mand_rows = parse_mandatory_rows_from_md(mand_text, all_extracted_codes) if mand_text else []
    if mand_text and not mand_rows:
        add("RL-CH9-EMPTY-TABLE", "HARD_FAIL", mand_fname, "表9.2-1(0行)", "存在强制性条文专章但未能解析到任何法定强条行（表9.2-1为空或格式被误改）！")

    if rag_available:
        for fn_h, match_h, msg_h in _check_exact_title_matches(
            ch2_text, mand_text, batch_resp.get("lifecycle_records") or [], all_extracted_codes
        ):
            add("RL-STD-TITLE-HALLUCINATION", "HARD_FAIL", fn_h, match_h, msg_h)

        # Check SIGNED_CLAUSE_REPEAL overrides emitted by rag-go (normalize parenthesized sub-clauses like 7.2.4（2）)
        repealed_map: Dict[str, Set[str]] = {}
        for ov in (batch_resp.get("redline_override_notices") or []):
            if isinstance(ov, dict) and ov.get("risk_class") == "SIGNED_CLAUSE_REPEAL":
                onc = norm_code(ov.get("standard_code") or "")
                rcs: Set[str] = set()
                for x in (ov.get("repealed_clauses") or []):
                    sx = str(x).strip()
                    if sx:
                        rcs.add(sx)
                        base_sx = normalize_base_clause_no(sx)
                        if base_sx:
                            rcs.add(base_sx)
                if onc and rcs:
                    repealed_map.setdefault(onc, set()).update(rcs)
        for r_ov in mand_rows:
            r_set = repealed_map.get(r_ov["normCode"])
            c_base = normalize_base_clause_no(r_ov["clauseNo"])
            if r_set and (r_ov["clauseNo"] in r_set or c_base in r_set):
                add(
                    "RL-CH9-REPEALED-CLAUSE",
                    "HARD_FAIL",
                    mand_fname,
                    f"{r_ov['standardCode']} {r_ov['clauseNo']}",
                    f"已废止原强条拦截：{r_ov['standardCode']} 第 {r_ov['clauseNo']} 条已被上位全文强制通用规范废止！",
                )

    # 2. Ch2 four-section house style, upcoming transition honesty & Ch2 <-> Ch4..9 orphan closure via rag-go extracted_codes
    upcoming_notices = batch_resp.get("upcoming_notices") or []
    if ch2_text:
        ch2_clean = strip_comments(ch2_text)
        if upcoming_notices:
            denies = bool(re.search(r"未(?:检索|查询|发现)[^。；\n]{0,40}(?:即将废止|尚未实施|换版|替代)", ch2_clean))
            for u in upcoming_notices:
                if not isinstance(u, dict):
                    continue
                up_code = str(u.get("upcoming_standard_code") or "").strip()
                if denies or (up_code and norm_code(up_code) not in norm_code(ch2_clean)):
                    add(
                        "RL-CH2-UPCOMING-DENIED",
                        "HARD_FAIL",
                        "02-basis.md",
                        up_code or str(u.get("standard_code") or "upcoming"),
                        f"第2章过渡期换版说明与台账不符：{str(u.get('notice') or '')[:220]}",
                    )
        missing_secs = [kw for kw in ("编制说明", "编制依据", "编制原则", "编制范围") if not re.search(rf"^##\s*2\.\d+\s*.*{kw}", ch2_clean, flags=re.M)]
        if missing_secs:
            add("RL-CH2-FOUR-SECTIONS", "HARD_FAIL", "02-basis.md", "、".join(missing_secs), f"第2章缺少标准四节结构：{missing_secs}")

        if rag_available:
            annotated_exempt_codes = {
                norm_code(a.get("standard_code") or "")
                for a in (batch_resp.get("annotated_transition_refs") or [])
                if isinstance(a, dict) and a.get("standard_code")
            }
            ch2_codes = extract_codes_via_rag(base_url, ch2_clean, eval_day, sector=sector)
            ch9_codes = {r["normCode"] for r in mand_rows if r["normCode"]}
            orphans = sorted(ch9_codes - ch2_codes)
            if orphans:
                add("RL-CH2-CH9-ORPHAN", "HARD_FAIL", mand_fname, ", ".join(orphans), f"第9/10章强条表出现第2章未列明的孤儿标准：{', '.join(orphans)}")
            unmapped_gb55 = sorted(c for c in ch2_codes if is_full_mandatory_gb55(c) and c not in ch9_codes)
            if ch9_codes and unmapped_gb55:
                add("RL-CH2-MANDATORY-UNMAPPED", "HARD_FAIL", mand_fname, ", ".join(unmapped_gb55), f"第2章已列全文强制通用规范但强条表未覆盖：{', '.join(unmapped_gb55)}")
            if ch4_8_texts:
                orphan_by_file: Dict[str, List[str]] = {}
                all_body_orphans: Set[str] = set()
                for fn_b, txt_b in ch4_8_texts:
                    b_codes = extract_codes_via_rag(base_url, txt_b, eval_day, sector=sector)
                    miss_b = sorted(b_codes - ch2_codes - annotated_exempt_codes)
                    if miss_b:
                        orphan_by_file[fn_b] = miss_b
                        all_body_orphans.update(miss_b)
                if all_body_orphans:
                    detail = "；".join(f"{fn}: {', '.join(cs)}" for fn, cs in orphan_by_file.items())
                    add("RL-CH4-8-ORPHAN-STD", "HARD_FAIL", "02-basis.md", ", ".join(sorted(all_body_orphans)), f"第1/3/4～8/10章（含批注）引用了第2章未列明的标准号：{detail}")

    # 3. 1:1 row closure between 表9.2-1 and 表9.3-2
    if mand_text and mand_rows:
        check_rows = parse_mandatory_check_rows_from_md(mand_text, all_extracted_codes)
        if not check_rows:
            add("RL-CH9-CHECK-ROW-MISMATCH", "HARD_FAIL", mand_fname, f"识别表{len(mand_rows)}行 vs 检查表0行", "缺少对应的强制性条文执行检查记录表（表9.3-2）！")
        elif len(check_rows) != len(mand_rows):
            add("RL-CH9-CHECK-ROW-MISMATCH", "HARD_FAIL", mand_fname, f"识别表{len(mand_rows)}行 vs 检查表{len(check_rows)}行", "强条识别表与执行检查表行数不一致，必须1:1对应闭合！")
        else:
            mismatches = []
            for idx_c, (r_id, r_ck) in enumerate(zip(mand_rows, check_rows), 1):  # noqa: B905
                if r_id["normCode"] != r_ck["normCode"] or (r_ck["clauseNo"] and r_id["clauseNo"] != r_ck["clauseNo"]):
                    mismatches.append(f"第{idx_c}行({r_id['normCode']} {r_id['clauseNo']} != {r_ck['normCode']} {r_ck['clauseNo']})")
            if mismatches:
                add("RL-CH9-CHECK-ROW-MISMATCH", "HARD_FAIL", mand_fname, ", ".join(mismatches[:4]), f"强条识别表与检查表条文错位：{'；'.join(mismatches[:6])}")

    # 4. Recommended standards falsely listed as mandatory + live clause verification
    libs = get_controlled_libraries(base_url) if (rag_available and not skip_online_clauses) else []
    clause_results: List[Dict[str, Any]] = []
    for idx, r in enumerate(mand_rows, 1):
        sc = r["standardCode"]
        cno = r["clauseNo"]
        if not sc:
            add("RL-CH9-NO-STD-CODE", "HARD_FAIL", mand_fname, r["standardName"], f"强条表第{idx}行未能从 rag-go 识别出完整带年份标准编号！")
            continue
        if not CLAUSE_NO_RE.match(cno):
            add("RL-CH9-BAD-CLAUSE-NO", "HARD_FAIL", mand_fname, f"{sc} {cno}", f"强条表第{idx}行条文号格式非法或打包多条：{cno}")
            continue
        if is_recommended_code(sc):
            add("RL-CH9-RECOMMENDED-AS-MANDATORY", "HARD_FAIL", mand_fname, f"{sc} {cno}", f"推荐性标准（含 /T）不得列入强制性条文一览表：{sc} 第{cno}条！")
            continue
        if rag_available and not skip_online_clauses:
            vr = verify_single_clause_online(base_url, libs, sc, cno, r["clauseText"])
            vr["standardCode"] = sc
            vr["clauseNo"] = cno
            clause_results.append(vr)
            if vr["status"] in ("clause_not_found", "commentary_only"):
                reason = "仅命中条文说明/目次/公告页，未取得正文条文" if vr["status"] == "commentary_only" else f"未找到 {sc} 正文第 {cno} 条"
                add("RL-CH9-FAKE-CLAUSE", "HARD_FAIL", mand_fname, f"{sc} {cno}", f"rag-go 原件核验失败：{reason}！")
            elif vr["status"] == "clause_text_mismatch":
                add("RL-CH9-FAKE-CLAUSE", "HARD_FAIL", mand_fname, f"{sc} {cno}", f"rag-go 原件内容不匹配：{sc} 第 {cno} 条重合度仅 {vr.get('overlap')}（<0.25）！原文：{vr.get('kb_excerpt')}")
            elif vr["status"] == "std_not_in_kb":
                add("RL-CH9-UNVERIFIED-STD", "WARN", mand_fname, f"{sc} {cno}", f"知识库受控分库尚未收录 {sc} 原件，待人工复核")
            elif vr["status"] == "rag_error":
                add("RL-CH9-RAG-ERROR", "HARD_FAIL", mand_fname, f"{sc} {cno}", f"rag-go 条文核验请求失败（禁止静默放行）：{vr.get('error')}")

    hard_fails = [f for f in findings if f["severity"] == "HARD_FAIL"]
    return {
        "ok": len(hard_fails) == 0,
        "eval_day": eval_day,
        "rag_url": base_url,
        "rag_available": rag_available,
        "total_active_codes": len(all_extracted_codes),
        "mandatory_rows_checked": len(mand_rows),
        "hard_fail_count": len(hard_fails),
        "warn_count": len(findings) - len(hard_fails),
        "upcoming_notices": upcoming_notices,
        "unmatched_codes": batch_resp.get("unmatched_codes") or [],
        "findings": findings,
        "clause_results": clause_results,
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="Verify standards and mandatory clauses via rag-go single source of truth")
    ap.add_argument("--chapters-dir", default="", help="Chapters directory containing 02-basis.md & 09/10-mandatory.md")
    ap.add_argument("--basis-md", default="", help="Optional standalone 02-basis.md path")
    ap.add_argument("--industry", default="", help="Industry key mapped to rag-go project_context.sector")
    ap.add_argument("--rag-url", default="", help="rag-go base URL (default: $RAG_V2_BASE_URL or http://127.0.0.1:8082)")
    ap.add_argument("--as-of-date", default="", help="Evaluation date YYYY-MM-DD")
    ap.add_argument("--skip-online-clauses", action="store_true", help="Skip /api/v1/retriever clause checks")
    ap.add_argument("--out", default="", help="Output JSON report path")
    ap.add_argument("--strict", action="store_true", help="Exit code 2 on any HARD_FAIL")
    args = ap.parse_args()

    res = run_verification(
        chapters_dir=pathlib.Path(args.chapters_dir) if args.chapters_dir else None,
        basis_md_path=pathlib.Path(args.basis_md) if args.basis_md else None,
        rag_url=args.rag_url or None,
        as_of_date=args.as_of_date or None,
        industry=args.industry,
        skip_online_clauses=args.skip_online_clauses,
        strict_rag=args.strict,
    )
    if args.out:
        out_p = pathlib.Path(args.out)
        out_p.parent.mkdir(parents=True, exist_ok=True)
        out_p.write_text(json.dumps(res, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({
        "ok": res["ok"],
        "eval_day": res["eval_day"],
        "rag_available": res["rag_available"],
        "total_active_codes": res["total_active_codes"],
        "mandatory_rows_checked": res["mandatory_rows_checked"],
        "hard_fail_count": res["hard_fail_count"],
        "warn_count": res["warn_count"],
        "upcoming_notices_count": len(res["upcoming_notices"]),
    }, ensure_ascii=False, indent=2))
    return 2 if (args.strict and res["hard_fail_count"] > 0) else 0


if __name__ == "__main__":
    raise SystemExit(main())
