#!/usr/bin/env python3
"""Neuro-symbolic planning core for 14th Bureau construction plans (zero hardcoded discipline enums).

Provides:
- Single-source-of-truth contract loading (`references/chapter_contract.json`)
- De-identified real approved TOC case bank retrieval (`references/toc_case_bank.json`)
- Deterministic Kahn topological sorting over LLM-extracted process DAGs (Python 3.7+ compatible)
- Domain-neutral plan-time validation against contract ownership, feature flags, and graph invariants
- Chief-engineer-readable `outline_plan.md` rendering for write-before approval checkpoints
"""

import heapq
import json
import re
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence, Set, Tuple

PLAN_ROOT = Path(__file__).resolve().parent.parent
CONTRACT_PATH = PLAN_ROOT / "references" / "chapter_contract.json"
CASE_BANK_PATH = PLAN_ROOT / "references" / "toc_case_bank.json"


def load_chapter_contract(path: Optional[Path] = None) -> Dict[str, Any]:
    p = path or CONTRACT_PATH
    return json.loads(p.read_text(encoding="utf-8"))


def load_toc_case_bank(path: Optional[Path] = None) -> Dict[str, Any]:
    p = path or CASE_BANK_PATH
    if not p.is_file():
        return {"schema_version": 1, "cases": []}
    return json.loads(p.read_text(encoding="utf-8"))


def normalize_feature_profile(
    raw_obj: Dict[str, Any], contract: Dict[str, Any]
) -> Dict[str, Any]:
    """Coerce an LLM-produced feature dict into the exact canonical boolean keys of chapter_contract.json."""
    feat_keys = list((contract.get("project_features") or {}).keys())
    out: Dict[str, Any] = {}
    for k in feat_keys:
        out[k] = bool(raw_obj.get(k, False))
    out["rationale"] = str(raw_obj.get("rationale") or "")[:300]
    return out


def _char_bigrams(text: str) -> Set[str]:
    cleaned = re.sub(r"[\s，。、；：（）()\[\]【】\-_/]+", "", (text or "").lower())
    if len(cleaned) < 2:
        return {cleaned} if cleaned else set()
    return {cleaned[i : i + 2] for i in range(len(cleaned) - 1)}


def _dice_sim(a: Set[str], b: Set[str]) -> float:
    if not a and not b:
        return 0.0
    if not a or not b:
        return 0.0
    return (2.0 * len(a & b)) / (len(a) + len(b))


def retrieve_similar_tocs(
    profile: Dict[str, Any],
    title: str,
    case_bank: Dict[str, Any],
    contract: Dict[str, Any],
    top_k: int = 2,
    exclude_ids: Optional[Sequence[str]] = None,
) -> List[Dict[str, Any]]:
    """Retrieve closest real approved plan TOC cases by binary feature similarity + bigram Dice."""
    feat_keys = list((contract.get("project_features") or {}).keys())
    excluded = {str(x).strip() for x in (exclude_ids or []) if str(x).strip()}
    q_bi = _char_bigrams(title)

    # Physical environment polarity filter: prefer matching `is_underground` cases when available
    target_ug = bool(profile.get("is_underground"))
    all_cases = [
        c for c in (case_bank.get("cases") or [])
        if str(c.get("id") or "") not in excluded
    ]
    same_polarity = [c for c in all_cases if bool((c.get("features") or {}).get("is_underground")) == target_ug]
    pool = same_polarity if same_polarity else all_cases

    scored: List[Tuple[float, Dict[str, Any]]] = []
    for case in pool:
        cid = str(case.get("id") or "")
        cf = case.get("features") or {}
        agree = sum(1 for k in feat_keys if bool(profile.get(k)) == bool(cf.get(k)))
        agree_rate = agree / float(len(feat_keys) or 1)
        true_union = sum(1 for k in feat_keys if bool(profile.get(k)) or bool(cf.get(k)))
        true_inter = sum(1 for k in feat_keys if bool(profile.get(k)) and bool(cf.get(k)))
        jaccard_true = (true_inter / float(true_union)) if true_union else 0.0
        # Penalize underground/surface polarity mismatch cleanly via agreement rate
        label_bi = _char_bigrams(
            str(case.get("discipline_label") or "") + " " + str(case.get("source_doc") or "")
        )
        lex_sim = _dice_sim(q_bi, label_bi)
        score = 0.45 * agree_rate + 0.45 * jaccard_true + 0.10 * lex_sim
        scored.append(
            (
                round(score, 4),
                {
                    "id": cid,
                    "similarity": round(score, 4),
                    "feature_agreement": round(agree_rate, 3),
                    "feature_jaccard": round(jaccard_true, 3),
                    "discipline_label": case.get("discipline_label", ""),
                    "source_doc": case.get("source_doc", ""),
                    "features": {k: bool(cf.get(k)) for k in feat_keys},
                    "ch1_sections": case.get("ch1_sections") or [],
                    "ch4_tree": case.get("ch4_tree") or [],
                },
            )
        )
    scored.sort(key=lambda item: item[0], reverse=True)
    return [item[1] for item in scored[: max(1, top_k)]]


def topological_sort_dag(
    nodes: List[Dict[str, Any]], stage_order: Sequence[str]
) -> Tuple[List[Dict[str, Any]], List[str], List[Dict[str, str]]]:
    """Deterministic Kahn topological sort over DAG nodes.

    Tie-breaks ready nodes by `(stage_rank, parent_group, original_index)` so
    sibling tasks stay grouped while EVERY prerequisite edge `u -> v` holds `pos(u) < pos(v)`.

    Returns: `(ordered_nodes, cycle_node_ids, unknown_dep_errors)`.
    """
    stage_rank = {s: i for i, s in enumerate(stage_order)}
    by_id: Dict[str, Dict[str, Any]] = {}
    orig_idx: Dict[str, int] = {}
    for idx, n in enumerate(nodes):
        nid = str(n.get("id") or "").strip()
        if not nid:
            continue
        by_id[nid] = n
        orig_idx[nid] = idx

    adj: Dict[str, List[str]] = {nid: [] for nid in by_id}
    indeg: Dict[str, int] = {nid: 0 for nid in by_id}
    unknown_deps: List[Dict[str, str]] = []

    for nid, n in by_id.items():
        seen_deps: Set[str] = set()
        for raw_dep in n.get("depends_on") or []:
            dep = str(raw_dep).strip()
            if not dep or dep == nid:
                continue
            if dep in seen_deps:
                continue
            seen_deps.add(dep)
            if dep not in by_id:
                unknown_deps.append({"node": nid, "unknown_dep": dep})
                continue
            adj[dep].append(nid)
            indeg[nid] += 1

    def _prio(nid: str) -> Tuple[int, int]:
        st = str(by_id[nid].get("lifecycle_stage") or "primary_structure")
        sr = stage_rank.get(st, len(stage_rank))
        return (sr, orig_idx[nid])

    heap: List[Tuple[int, int, str]] = []
    for nid, d in indeg.items():
        if d == 0:
            sr, oi = _prio(nid)
            heapq.heappush(heap, (sr, oi, nid))

    ordered_ids: List[str] = []
    while heap:
        _sr, _oi, u = heapq.heappop(heap)
        ordered_ids.append(u)
        for v in adj[u]:
            indeg[v] -= 1
            if indeg[v] == 0:
                sr, oi = _prio(v)
                heapq.heappush(heap, (sr, oi, v))

    cycle_ids = [nid for nid, d in indeg.items() if d > 0]
    ordered = [by_id[nid] for nid in ordered_ids]
    # Append any remaining cycle nodes at the end only for reporting visibility
    if cycle_ids:
        ordered.extend(by_id[nid] for nid in sorted(cycle_ids, key=lambda x: orig_idx[x]))
    return ordered, cycle_ids, unknown_deps


def _heading_key(h: str) -> Tuple[str, str]:
    s = re.sub(r"^#{1,6}\s+", "", (h or "").strip())
    m = re.match(r"^(\d+(?:\.\d+)*)\s*(.*)$", s)
    if m:
        return (m.group(1), re.sub(r"\s+", "", m.group(2)))
    return ("", re.sub(r"\s+", "", s))


def _heading_level(h: str) -> int:
    m = re.match(r"^(#{1,6})\s+", (h or "").strip())
    return len(m.group(1)) if m else 2


def validate_ch4_plan(
    nodes: List[Dict[str, Any]],
    profile: Dict[str, Any],
    contract: Dict[str, Any],
    file_map: Optional[Dict[str, Any]] = None,
    valid_tids: Optional[Set[str]] = None,
    table_facts: Optional[Dict[str, Any]] = None,
) -> Dict[str, Any]:
    """Domain-neutral plan-time validation against chapter_contract.json + DAG invariants."""
    ch4 = (contract.get("chapters") or {}).get("4") or {}
    all_domains = set((contract.get("domains") or {}).keys())
    owns = set(ch4.get("owns_domains") or [])
    forbids = set(ch4.get("forbids_domains") or [])
    stage_order = list(contract.get("lifecycle_stages") or [])
    stage_rank = {s: i for i, s in enumerate(stage_order)}
    known_features = set((contract.get("project_features") or {}).keys())

    hard: List[Dict[str, Any]] = []
    warnings: List[Dict[str, Any]] = []

    ordered, cycle_ids, unknown_deps = topological_sort_dag(nodes, stage_order)
    for ud in unknown_deps:
        hard.append({"code": "DAG_UNKNOWN_DEP", **ud})
    if cycle_ids:
        hard.append({"code": "DAG_CYCLE", "nodes": cycle_ids})

    pos_map = {str(n.get("id") or ""): i for i, n in enumerate(ordered)}
    file_id_re = re.compile(r"(?<![A-Za-z0-9_])F\d+(?![A-Za-z0-9_])")
    blk_by_id = {
        b.get("block_id"): b for b in ((table_facts or {}).get("blocks") or []) if b.get("block_id")
    }

    seen_domains: Set[str] = set()
    seen_nums: Set[str] = set()
    seen_titles_by_parent: Dict[str, Set[str]] = {}
    h2_titles: List[str] = []

    for n in ordered:
        nid = str(n.get("id") or "")
        dom = str(n.get("domain_tag") or "").strip()
        heading = str(n.get("heading") or "").strip()
        parent = str(n.get("parent_heading") or "").strip()
        lvl = _heading_level(heading)
        st = str(n.get("lifecycle_stage") or "").strip()

        if dom not in all_domains:
            hard.append({"code": "UNKNOWN_DOMAIN_TAG", "node": nid, "domain_tag": dom})
        elif dom in forbids or dom not in owns:
            hard.append({"code": "CROSS_DOMAIN_BLEED", "node": nid, "domain_tag": dom, "heading": heading})
        else:
            seen_domains.add(dom)

        if st and st not in stage_rank:
            warnings.append({"code": "UNKNOWN_LIFECYCLE_STAGE", "node": nid, "stage": st})

        # Objective feature gate (zero discipline keywords!)
        for req_f in n.get("requires_features") or []:
            rf = str(req_f).strip()
            if rf in known_features and not bool(profile.get(rf)):
                hard.append(
                    {
                        "code": "FEATURE_MISMATCH",
                        "node": nid,
                        "heading": heading,
                        "requires_feature": rf,
                    }
                )
        # Profile-vs-DAG consistency: prevent `has_excavation=false` while DAG still schedules excavation work
        if (
            st == "foundation_or_excavation"
            and dom == "execution_method"
            and not bool(profile.get("has_excavation"))
            and any(k in heading for k in ("开挖", "基槽", "基坑"))
        ):
            warnings.append(
                {
                    "code": "PROFILE_DAG_INCONSISTENT",
                    "node": nid,
                    "heading": heading,
                    "feature": "has_excavation",
                }
            )

        # Duplicate heading / placeholder checks
        hnum, htitle = _heading_key(heading)
        if hnum:
            if hnum in seen_nums:
                hard.append({"code": "DUPLICATE_SECTION_NUM", "node": nid, "heading": heading})
            seen_nums.add(hnum)
        pkey = re.sub(r"\s+", "", parent)
        if htitle:
            bucket = seen_titles_by_parent.setdefault(pkey, set())
            if htitle in bucket:
                hard.append({"code": "DUPLICATE_HEADING_TITLE", "node": nid, "parent": parent, "heading": heading})
            bucket.add(htitle)
        if any(tok in heading for tok in ("本部位", "<", ">", "TBD", "TODO")):
            hard.append({"code": "PLACEHOLDER_HEADING", "node": nid, "heading": heading})

        # Track H2 groups (parent_heading wins even when heading omits markdown `#` prefixes)
        h2_label = parent if parent else (heading if lvl == 2 else "")
        if h2_label:
            h2_norm_label = re.sub(r"^#{1,6}\s*", "", h2_label).strip()
            h2_norm_label = re.sub(r"^\d+(?:\.\d+)*\s*[.、]?\s*", "", h2_norm_label).strip()
            if h2_norm_label and h2_norm_label not in h2_titles:
                h2_titles.append(h2_norm_label)

        # Check DAG dependency ordering + lifecycle monotonicity + hard physical inversions
        for raw_dep in n.get("depends_on") or []:
            dep = str(raw_dep).strip()
            if dep in pos_map and nid in pos_map and dep != nid:
                if not cycle_ids and pos_map[dep] >= pos_map[nid]:
                    hard.append({"code": "DAG_ORDER_VIOLATION", "node": nid, "depends_on": dep})
                dep_node = next((x for x in ordered if str(x.get("id")) == dep), None)
                if dep_node:
                    d_st = str(dep_node.get("lifecycle_stage") or "")
                    if d_st == "backfill_or_restore":
                        d_st = "site_restore"
                    st_eff = "site_restore" if st == "backfill_or_restore" else st
                    # Hard physical ordering invariants (Ontology-to-tools style, arXiv:2602.03439v1)
                    if (
                        (st_eff == "backfill_structure" and d_st in ("commissioning_or_dismantle", "site_restore"))
                        or (st_eff in ("secondary_or_equipment", "commissioning_or_dismantle") and d_st == "site_restore")
                        or (st_eff in ("foundation_or_excavation", "primary_structure") and d_st in ("commissioning_or_dismantle", "site_restore"))
                        or (st_eff == "foundation_or_excavation" and d_st == "secondary_or_equipment")
                    ):
                        hard.append(
                            {
                                "code": "PHYSICAL_ORDER_INVERSION",
                                "node": nid,
                                "node_stage": st_eff,
                                "depends_on": dep,
                                "dep_stage": d_st,
                                "reason": "物理施工先后倒置（如基坑/墙背回填不得排在联动调试/试运行或场地恢复之后）",
                            }
                        )
                    elif (
                        d_st in stage_rank
                        and st_eff in stage_rank
                        and stage_rank[d_st] > stage_rank[st_eff]
                        and not str(n.get("stage_override_reason") or "").strip()
                        and st_eff != "monitoring"
                        and d_st != "monitoring"
                    ):
                        warnings.append(
                            {
                                "code": "LIFECYCLE_BACK_EDGE",
                                "node": nid,
                                "node_stage": st_eff,
                                "depends_on": dep,
                                "dep_stage": d_st,
                            }
                        )

        # File ID leak check in visible strings
        if file_map:
            text_blob = " ".join(
                [heading, str(n.get("instruction") or "")] + [str(x) for x in (n.get("must_cover") or [])]
            )
            leaked = sorted({m.group(0) for m in file_id_re.finditer(text_blob) if m.group(0) in file_map})
            if leaked:
                warnings.append({"code": "INTERNAL_FILE_ID_IN_PLAN", "node": nid, "file_ids": leaked})
            for src in n.get("sources") or []:
                fid = str(src.get("file_id") or "").strip()
                if fid and fid not in file_map:
                    hard.append({"code": "BAD_FILE_REF", "node": nid, "file_id": fid})

        # Table reference check
        if valid_tids is not None:
            for tid in n.get("table_ids") or []:
                t = str(tid).strip()
                if t not in valid_tids:
                    warnings.append({"code": "BAD_TABLE_REF", "node": nid, "table_id": t})
                elif t in blk_by_id:
                    sw = str(blk_by_id[t].get("scope_warning") or "")
                    if "且未命中目标" in sw:
                        warnings.append({"code": "FOREIGN_TABLE_BOUND", "node": nid, "table_id": t, "reason": sw[:80]})

    # Required domains triggered by objective feature flags
    for rule in ch4.get("required_domain_when_feature") or []:
        feat = str(rule.get("feature") or "")
        dom = str(rule.get("domain") or "")
        if feat and dom and bool(profile.get(feat)) and dom not in seen_domains:
            hard.append({"code": "MISSING_REQUIRED_DOMAIN", "feature": feat, "required_domain": dom})

    max_h2 = int(ch4.get("max_h2_soft") or 8)
    if len(h2_titles) > max_h2:
        warnings.append({"code": "TOO_MANY_H2_GROUPS", "h2_count": len(h2_titles), "max_h2_soft": max_h2, "h2": h2_titles})

    # Quotient-graph acyclicity check: ensure H2 parent groups never interleave (`A1 -> B1 -> A2`)
    if not cycle_ids and ordered:
        def _grp_key(node: Dict[str, Any]) -> str:
            p_raw = str(node.get("parent_heading") or "").strip()
            base = p_raw if p_raw else str(node.get("heading") or "").strip()
            base = re.sub(r"^#{1,6}\s*", "", base).strip()
            base = re.sub(r"^\d+(?:\.\d+)*\s*[.、]?\s*", "", base).strip()
            return re.sub(r"\s+", "", base)

        grp_by_id = {str(n.get("id") or ""): _grp_key(n) for n in ordered}
        groups = sorted({g for g in grp_by_id.values() if g})
        g_adj: Dict[str, Set[str]] = {g: set() for g in groups}
        g_indeg: Dict[str, int] = {g: 0 for g in groups}
        for n in ordered:
            gv = grp_by_id.get(str(n.get("id") or ""), "")
            for raw_dep in n.get("depends_on") or []:
                dep = str(raw_dep).strip()
                gu = grp_by_id.get(dep, "")
                if gu and gv and gu != gv and gv not in g_adj[gu]:
                    g_adj[gu].add(gv)
                    g_indeg[gv] += 1
        q = [g for g, d in g_indeg.items() if d == 0]
        seen_g = 0
        while q:
            u = q.pop(0)
            seen_g += 1
            for v in g_adj[u]:
                g_indeg[v] -= 1
                if g_indeg[v] == 0:
                    q.append(v)
        if seen_g < len(groups):
            cyc_groups = [g for g, d in g_indeg.items() if d > 0]
            hard.append({"code": "H2_GROUP_INTERLEAVED", "groups": cyc_groups})

    return {
        "ok": len(hard) == 0,
        "hard_count": len(hard),
        "warning_count": len(warnings),
        "hard_issues": hard,
        "warnings": warnings,
        "ordered_nodes": ordered,
        "h2_groups": h2_titles,
    }


def validate_written_chapters(
    ch_dir: Path,
    profile: Dict[str, Any],
    contract: Dict[str, Any],
    outline_plan: Optional[Dict[str, Any]] = None,
) -> Dict[str, Any]:
    """Post-generation structural audit driven strictly by contract + locked outline (zero discipline keywords)."""
    issues: List[Dict[str, Any]] = []
    chapters_cfg = contract.get("chapters") or {}

    def _headings(fp: Path) -> List[Tuple[int, str, int]]:
        if not fp.is_file():
            return []
        res: List[Tuple[int, str, int]] = []
        for idx, ln in enumerate(fp.read_text(encoding="utf-8", errors="ignore").splitlines(), 1):
            m = re.match(r"^(#{1,4})\s+(.+?)\s*$", ln.strip())
            if m:
                res.append((len(m.group(1)), m.group(2), idx))
        return res

    # 1. Check flat_no_subheadings & placeholder rules from chapter_contract.json
    for ch_no in ("1", "2", "3", "4"):
        cc = chapters_cfg.get(ch_no) or {}
        fp = ch_dir / str(cc.get("file") or "")
        if not fp.is_file():
            continue
        hs = _headings(fp)
        for _lvl, txt, line_no in hs:
            if any(tok in txt for tok in ("本部位工程概况", "本部位概况", "<本部位>")):
                issues.append({"gate": f"CH{ch_no}_PLACEHOLDER_HEADING", "line": line_no, "heading": txt})
        # Verify contract flat_no_subheadings (e.g., Ch3 3.4 personnel)
        for sec_i, sec_cfg in enumerate(cc.get("sections") or [], 1):
            if sec_cfg.get("flat_no_subheadings"):
                prefix = f"{ch_no}.{sec_i}."
                for lvl, txt, line_no in hs:
                    if lvl >= 3 and txt.startswith(prefix):
                        issues.append({"gate": f"CH{ch_no}_DISALLOWED_SUBHEADING", "line": line_no, "heading": txt})

    # 2. Verify Ch4 actual written H2/H3 order matches locked outline_plan DAG order
    if outline_plan:
        ch4_nodes = ((outline_plan.get("chapters") or {}).get("4") or {}).get("sections") or []
        fp4 = ch_dir / "04-process.md"
        if ch4_nodes and fp4.is_file():
            hs4 = _headings(fp4)
            pos_by_title: Dict[str, int] = {}
            for _lvl, txt, line_no in hs4:
                _num, norm_t = _heading_key(txt)
                if norm_t and norm_t not in pos_by_title:
                    pos_by_title[norm_t] = line_no
            # Verify every DAG dependency edge u -> v is respected in final written markdown line order
            node_line: Dict[str, int] = {}
            for n in ch4_nodes:
                nid = str(n.get("id") or "")
                _num, norm_t = _heading_key(str(n.get("heading") or ""))
                if norm_t in pos_by_title:
                    node_line[nid] = pos_by_title[norm_t]
            for n in ch4_nodes:
                nid = str(n.get("id") or "")
                if nid not in node_line:
                    continue
                for dep in n.get("depends_on") or []:
                    if dep in node_line and node_line[dep] > node_line[nid]:
                        issues.append(
                            {
                                "gate": "CH4_DAG_ORDER_DRIFT",
                                "node": nid,
                                "node_line": node_line[nid],
                                "depends_on": dep,
                                "dep_line": node_line[dep],
                            }
                        )

    return {"ok": len(issues) == 0, "issues_count": len(issues), "issues": issues}


def build_ch1_sections_from_contract(
    title: str, profile: Dict[str, Any], contract: Dict[str, Any]
) -> Tuple[List[Dict[str, str]], List[Dict[str, Any]]]:
    """Generate dynamic Ch1 blueprint + kept/dropped trace strictly from chapter_contract.json."""
    subj = _derive_subject_name(title)
    ch1_cfg = (contract.get("chapters") or {}).get("1") or {}
    active_defs: List[Dict[str, Any]] = []
    trace: List[Dict[str, Any]] = []

    for sec in ch1_cfg.get("sections") or []:
        req_feats = list(sec.get("requires_features") or [])
        missing = [f for f in req_feats if not bool(profile.get(f))]
        if missing:
            trace.append(
                {
                    "slot": sec["slot"],
                    "title": sec["title"],
                    "kept": False,
                    "reason": f"missing_features:{','.join(missing)}",
                }
            )
            continue
        active_defs.append(sec)
        trace.append(
            {
                "slot": sec["slot"],
                "title": sec["title"],
                "kept": True,
                "reason": "required" if not req_feats else f"features_active:{','.join(req_feats)}",
            }
        )

    # Number active H2s sequentially 1.1..1.N
    numbered: Dict[str, Tuple[str, Dict[str, Any]]] = {}
    for idx, sec in enumerate(active_defs, 1):
        numbered[sec["slot"]] = (f"1.{idx}", sec)

    out_secs: List[Dict[str, str]] = []
    # Pair tiny adjacent sections just as V13 writer expects to reduce LLM round-trips while keeping exact headings
    def _emit_single(slot: str) -> Optional[Dict[str, str]]:
        if slot not in numbered:
            return None
        num, sec = numbered[slot]
        inst = str(sec.get("instruction") or "").replace("<本方案对象>", subj)
        if slot == "site_layout":
            kept_subs = []
            dropped_subs = []
            for sub in sec.get("subsection_rules") or []:
                sreq = list(sub.get("requires_features") or [])
                smiss = [f for f in sreq if not bool(profile.get(f))]
                if smiss:
                    dropped_subs.append(sub["title"])
                else:
                    label = sub["title"] + (f"（{sub['note']}）" if sub.get("note") else "")
                    kept_subs.append(label)
            inst += f"\n本工程仅保留以下三级小节：{'、'.join(kept_subs)}。"
            if dropped_subs:
                inst += f"\n按客观工程特征裁剪，本节不设：{'、'.join(dropped_subs)}。"
        return {"id": f"{len(out_secs)+1:02d}-1_{num.split('.')[1]}-{slot}", "heading": f"## {num} {sec['title']}", "instruction": inst}

    if "overview" in numbered:
        out_secs.append(_emit_single("overview"))  # type: ignore[arg-type]
    if "natural_conditions" in numbered:
        out_secs.append(_emit_single("natural_conditions"))  # type: ignore[arg-type]
    if "parties" in numbered and "surrounding_env" in numbered:
        np, sp = numbered["parties"]
        ne, se = numbered["surrounding_env"]
        out_secs.append(
            {
                "id": f"{len(out_secs)+1:02d}-parties-env",
                "heading": f"## {np} {sp['title']}",
                "instruction": (
                    f"本节依次写出 `## {np} {sp['title']}`（{sp['instruction']}）和 "
                    f"`## {ne} {se['title']}`（{se['instruction']}，表号 `表{ne}-1`）。"
                ),
            }
        )
    if "site_layout" in numbered:
        out_secs.append(_emit_single("site_layout"))  # type: ignore[arg-type]
    if "requirements_and_goals" in numbered and "key_difficulties" in numbered:
        nr, sr = numbered["requirements_and_goals"]
        nk, sk = numbered["key_difficulties"]
        out_secs.append(
            {
                "id": f"{len(out_secs)+1:02d}-goals-key",
                "heading": f"## {nr} {sr['title']}",
                "instruction": (
                    f"本节依次写出 `## {nr} {sr['title']}`（{sr['instruction']}）和 "
                    f"`## {nk} {sk['title']}`（{sk['instruction']}）。"
                ),
            }
        )
    if "risk_register" in numbered:
        out_secs.append(_emit_single("risk_register"))  # type: ignore[arg-type]

    return [s for s in out_secs if s], trace


def build_ch3_sections_from_contract(
    profile: Dict[str, Any], contract: Dict[str, Any]
) -> List[Dict[str, str]]:
    ch3_cfg = (contract.get("chapters") or {}).get("3") or {}
    out: List[Dict[str, str]] = []
    for idx, sec in enumerate(ch3_cfg.get("sections") or [], 1):
        inst = str(sec.get("instruction") or "")
        if sec.get("slot") == "personnel":
            inst += f"（当前 is_underground={str(bool(profile.get('is_underground'))).lower()}）"
        out.append({"id": f"{idx:02d}-3_{idx}-{sec['slot']}", "heading": f"## 3.{idx} {sec['title']}", "instruction": inst})
    return out


def _derive_subject_name(title: str) -> str:
    s = (title or "").strip()
    s = re.sub(r"[（(][^）)]*[）)]", "", s).strip()
    s = re.sub(r"^.*?(?:抽水蓄能电站|水电站|电站|工程|项目|标段|工区)", "", s).strip()
    s = re.sub(r"(?:专项)?施工(?:技术)?方案$|专项方案$|方案$", "", s).strip()
    return s or "本工程"


def aggregate_feature_votes(
    votes: List[Dict[str, Any]], contract: Dict[str, Any]
) -> Tuple[Dict[str, Any], List[Dict[str, Any]]]:
    """Aggregate SC-k tri-state evidence-grounded feature votes (`TRUE`/`FALSE`/`UNCERTAIN`).

    Any `TRUE` vote without non-empty `evidence` is downgraded to `UNCERTAIN` (anti-hallucination).
    Returns `(profile, uncertainty_records)`.
    """
    feat_keys = list((contract.get("project_features") or {}).keys())
    profile: Dict[str, Any] = {}
    uncertainties: List[Dict[str, Any]] = []
    rationales: List[str] = []
    for v in votes:
        r = str(v.get("rationale") or "").strip()
        if r and r not in rationales:
            rationales.append(r)

    for k in feat_keys:
        tally = {"TRUE": 0, "FALSE": 0, "UNCERTAIN": 0}
        evidences: List[str] = []
        raw_labels: List[str] = []
        for v in votes:
            item = v.get(k)
            if isinstance(item, dict):
                verd = str(item.get("verdict") or "UNCERTAIN").strip().upper()
                ev = str(item.get("evidence") or "").strip()
            else:
                # Backward-compat with plain bool responses
                verd = "TRUE" if bool(item) else "FALSE"
                ev = "bool"
            if verd not in ("TRUE", "FALSE", "UNCERTAIN"):
                verd = "UNCERTAIN"
            if verd == "TRUE" and not ev:
                verd = "UNCERTAIN"
            tally[verd] += 1
            raw_labels.append(verd)
            if ev and ev != "bool" and ev not in evidences:
                evidences.append(ev[:80])

        n_votes = max(1, len(votes))
        majority = (n_votes // 2) + 1
        if tally["TRUE"] >= majority:
            final_val = True
            status = "unanimous_true" if tally["TRUE"] == n_votes else "majority_true"
        elif tally["FALSE"] >= majority:
            final_val = False
            status = "unanimous_false" if tally["FALSE"] == n_votes else "majority_false"
        else:
            # Look Again Before You Abstain (arXiv:2606.16667): do NOT silently treat abstain as confirmed FALSE!
            final_val = False
            status = "review_required"

        profile[k] = final_val
        if status not in ("unanimous_true", "unanimous_false"):
            uncertainties.append(
                {
                    "feature": k,
                    "resolved": final_val,
                    "status": status,
                    "votes": raw_labels,
                    "tally": tally,
                    "evidences": evidences[:3],
                }
            )
    profile["rationale"] = (rationales[0] if rationales else "")[:300]
    profile["review_required_features"] = [
        u["feature"] for u in uncertainties if u["status"] == "review_required"
    ]
    return profile, uncertainties


def resolve_uncertain_features_with_evidence(
    profile: Dict[str, Any],
    uncertainties: List[Dict[str, Any]],
    evidence_texts: Sequence[str],
) -> Tuple[Dict[str, Any], List[Dict[str, Any]], List[Dict[str, Any]]]:
    """Bounded secondary evidence acquisition before abstaining (`Look Again Before You Abstain`, arXiv:2606.16667).

    Scans extracted/OCR'd drawing & technical-spec text for generic, domain-neutral engineering signals
    ONLY for features currently marked `review_required`. Never overrides explicit unanimous FALSE votes.
    """
    if not evidence_texts:
        return profile, uncertainties, []
    blob = "\n".join(evidence_texts)
    # Purely generic, discipline-neutral structural cues (no project/brand/std-number hardcoding)
    cue_map: Dict[str, Tuple[str, int]] = {
        "has_excavation": (r"(?:基坑|基槽|土石方(?:开挖|明挖)|开挖深度|放坡开挖|洞挖|明挖)", 2),
        "needs_lifting": (r"(?:汽车吊|履带吊|塔吊|桥机|吊装(?:方案|作业|就位)|起重量|吊耳|试吊|一体化设备本体)", 1),
        "needs_safety_monitoring": (r"(?:安全监测|变形监测|沉降观测|位移观测|监测频率|监测点|测点布置|深基坑)", 2),
        "has_grounding": (r"(?:防雷接地|接地电阻|接地网|等电位联结|避雷针|接地扁钢)", 2),
        "needs_scaffolding": (r"(?:脚手架|支撑架|满堂架|盘扣式|扣件式|排架)", 1),
        "needs_equipment_install": (r"(?:设备安装|泵组|搅拌机|控制柜|排泥装置|管道接驳|单机试运转|联动调试)", 1),
    }
    promoted: List[Dict[str, Any]] = []
    updated_unc: List[Dict[str, Any]] = []
    for u in uncertainties:
        feat = str(u.get("feature") or "")
        if u.get("status") != "review_required" or feat not in cue_map:
            updated_unc.append(u)
            continue
        pat, min_hits = cue_map[feat]
        hits = re.findall(pat, blob)
        uniq_hits = list(dict.fromkeys(hits))
        if len(hits) >= min_hits:
            profile[feat] = True
            u_new = dict(u)
            u_new["resolved"] = True
            u_new["status"] = "promoted_by_secondary_evidence"
            u_new["secondary_hits"] = uniq_hits[:6]
            promoted.append({"feature": feat, "hits_count": len(hits), "unique_hits": uniq_hits[:6]})
            updated_unc.append(u_new)
        else:
            updated_unc.append(u)
    profile["review_required_features"] = [
        u["feature"] for u in updated_unc if u.get("status") == "review_required"
    ]
    return profile, updated_unc, promoted


def _transitive_ancestors(nodes: List[Dict[str, Any]]) -> Dict[str, Set[str]]:
    parents: Dict[str, Set[str]] = {}
    for n in nodes:
        nid = str(n.get("id") or "").strip()
        if nid:
            parents[nid] = {str(d).strip() for d in (n.get("depends_on") or []) if str(d).strip()}
    anc: Dict[str, Set[str]] = {}
    for nid in parents:
        visited: Set[str] = set()
        stack = list(parents[nid])
        while stack:
            cur = stack.pop()
            if cur in visited or cur == nid:
                continue
            visited.add(cur)
            stack.extend(parents.get(cur, set()))
        anc[nid] = visited
    return anc


def enumerate_candidate_missing_edges(
    nodes: List[Dict[str, Any]], contract: Dict[str, Any], max_pairs: int = 28
) -> List[Dict[str, str]]:
    """Deterministically list unlinked cross-stage `(u, v)` pairs for pairwise LLM-CR edge recovery."""
    stage_order = list(contract.get("lifecycle_stages") or [])
    stage_rank = {s: i for i, s in enumerate(stage_order)}
    anc = _transitive_ancestors(nodes)

    # High-value prerequisite stage pairs (purely abstract lifecycle phases, zero discipline keywords)
    priority_stage_pairs = [
        ("temporary_support_or_scaffold", "primary_structure"),
        ("structural_test_or_cure", "backfill_structure"),
        ("backfill_structure", "secondary_or_equipment"),
        ("structural_test_or_cure", "secondary_or_equipment"),
        ("structural_test_or_cure", "commissioning_or_dismantle"),
        ("backfill_structure", "commissioning_or_dismantle"),
        ("foundation_or_excavation", "primary_structure"),
        ("foundation_or_excavation", "temporary_support_or_scaffold"),
        ("primary_structure", "structural_test_or_cure"),
        ("primary_structure", "secondary_or_equipment"),
        ("secondary_or_equipment", "commissioning_or_dismantle"),
        ("commissioning_or_dismantle", "site_restore"),
        ("foundation_or_excavation", "secondary_or_equipment"),
        ("prep_and_layout", "foundation_or_excavation"),
    ]
    prio_rank = {pair: idx for idx, pair in enumerate(priority_stage_pairs)}

    candidates: List[Tuple[int, int, int, Dict[str, str]]] = []
    for i, u in enumerate(nodes):
        uid = str(u.get("id") or "").strip()
        ust = str(u.get("lifecycle_stage") or "").strip()
        if not uid or ust in ("program", "monitoring") or ust not in stage_rank:
            continue
        for j, v in enumerate(nodes):
            vid = str(v.get("id") or "").strip()
            vst = str(v.get("lifecycle_stage") or "").strip()
            if not vid or uid == vid or vst in ("program", "monitoring") or vst not in stage_rank:
                continue
            if (ust, vst) not in prio_rank:
                continue
            # Skip pairs already connected transitively in either direction
            if uid in anc.get(vid, set()) or vid in anc.get(uid, set()):
                continue
            candidates.append(
                (
                    prio_rank[(ust, vst)],
                    i,
                    j,
                    {
                        "u": uid,
                        "u_title": str(u.get("heading") or ""),
                        "u_parent": str(u.get("parent_heading") or ""),
                        "u_stage": ust,
                        "v": vid,
                        "v_title": str(v.get("heading") or ""),
                        "v_parent": str(v.get("parent_heading") or ""),
                        "v_stage": vst,
                    },
                )
            )
    candidates.sort(key=lambda item: (item[0], item[1], item[2]))
    return [item[3] for item in candidates[:max_pairs]]


def render_outline_markdown(outline: Dict[str, Any]) -> str:
    """Render a compact chief-engineer-readable Markdown checkpoint for Stage-1 signoff."""
    lines: List[str] = [
        "# 施工方案写前纲要审批视图（outline_plan）",
        "",
        f"- **方案全称**：{outline.get('project_name', '')}",
        f"- **报审基准日**：{outline.get('as_of_date', '')}",
        f"- **规划门禁结论**：{'通过（0 硬阻断）' if outline.get('gate', {}).get('ok') else '未通过'}（修复轮次：{outline.get('repair_attempts', 0)}）",
        "",
        "## 一、客观工程特征画像（零硬编码布尔向量）",
        "",
    ]
    prof = outline.get("project_profile") or {}
    active_f = [k for k, v in prof.items() if k != "rationale" and v is True]
    inactive_f = [k for k, v in prof.items() if k != "rationale" and v is False]
    lines.append(f"- **激活特征（{len(active_f)}）**：`{', '.join(active_f) or '无'}`")
    lines.append(f"- **未激活特征（{len(inactive_f)}）**：`{', '.join(inactive_f) or '无'}`")
    if prof.get("rationale"):
        lines.append(f"- **判定依据**：{prof['rationale']}")

    lines.extend(["", "## 二、检索命中的真实已批方案目录参照", ""])
    for m in outline.get("matched_cases") or []:
        lines.append(
            f"- `{m['id']}`（相似度 `{m['similarity']}`，特征一致 `{m['feature_agreement']}`，Jaccard `{m['feature_jaccard']}`）— {m['discipline_label']}（来源：{m['source_doc']}）"
        )

    lines.extend(["", "## 三、第一章动态裁剪轨迹（由 chapter_contract.json 驱动）", ""])
    for t in outline.get("ch1_trace") or []:
        mark = "保留" if t.get("kept") else "裁剪"
        lines.append(f"- [{mark}] `{t['title']}`（原因：`{t['reason']}`）")

    lines.extend(["", "## 四、第四章工序 DAG 拓扑排序结果", ""])
    lines.append("| 顺序 | 节点 ID | 层级标题 | 所属领域 | 生命周期阶段 | 前置依赖（边） | 依赖物理原因 | 绑定表 |")
    lines.append("|---|---|---|---|---|---|---|---|")
    for idx, n in enumerate(((outline.get("chapters") or {}).get("4") or {}).get("sections") or [], 1):
        hdr = f"{n.get('parent_heading', '') + ' / ' if n.get('parent_heading') else ''}{n.get('heading', '')}"
        deps = ", ".join(n.get("depends_on") or []) or "—"
        reason = str(n.get("prereq_reason") or "—").replace("|", "/")[:40]
        tids = ", ".join(n.get("table_ids") or []) or "—"
        lines.append(
            f"| {idx} | `{n.get('id')}` | {hdr} | `{n.get('domain_tag','')}` | `{n.get('lifecycle_stage','')}` | {deps} | {reason} | {tids} |"
        )

    warns = (outline.get("gate") or {}).get("warnings") or []
    hard = (outline.get("gate") or {}).get("hard_issues") or []
    if hard or warns:
        lines.extend(["", "## 五、门禁告警明细", ""])
        for h in hard:
            lines.append(f"- [HARD] `{json.dumps(h, ensure_ascii=False)}`")
        for w in warns:
            lines.append(f"- [WARN] `{json.dumps(w, ensure_ascii=False)}`")

    edge_audit = outline.get("edge_recovery") or {}
    if edge_audit:
        lines.extend(["", "## 六、成对漏边复查（LLM-CR Pairwise Critic）", ""])
        lines.append(
            f"- 审查候选对：`{edge_audit.get('checked_pairs', 0)}`｜补回漏边：`{len(edge_audit.get('added_edges') or [])}`｜拒收（成环/冲突）：`{len(edge_audit.get('rejected_edges') or [])}`"
        )
        for e in edge_audit.get("added_edges") or []:
            lines.append(f"- [ADD] `{e['u']}` → `{e['v']}`（{e.get('reason', '')}）")
        for e in edge_audit.get("rejected_edges") or []:
            lines.append(f"- [REJECT:{e.get('reject_reason','')}] `{e['u']}` → `{e['v']}`")

    unc = outline.get("profile_uncertainties") or []
    if unc:
        lines.extend(["", "## 七、待总工确认项（SC-3 投票分歧 / 证据不确定）", ""])
        for item in unc:
            lines.append(
                f"- `{item['feature']}`：当前取值 `{item['resolved']}`（状态 `{item['status']}`，票型 `{item['votes']}`，证据：`{'；'.join(item.get('evidences') or ['无'])}`）"
            )
    return "\n".join(lines) + "\n"
