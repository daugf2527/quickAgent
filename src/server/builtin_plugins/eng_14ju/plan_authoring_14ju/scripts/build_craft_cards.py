#!/usr/bin/env python3
"""Build RAG-verified, zero-project-specific standard craft cards for Bureau 14 plans.

STRICT PROVENANCE CONTRACT:
- Every quantitative clause in each card MUST come verbatim from live `rag-go`
  `POST /api/v1/retriever` `m["snippet"]` and pass `POST /api/v1/standards/check-batch`
  as `active` (never abolished/superseded).
- NEVER fabricates standard clauses or hardcoded numbers offline.
- Drops known off-domain or copied-boilerplate snippets before writing cards.

Python 3.7+ compatible.
"""

from __future__ import annotations

import argparse
import datetime
import json
import re
import sys
from pathlib import Path
from typing import Any, Dict, List

SCRIPT_DIR = Path(__file__).resolve().parent
PLAN_ROOT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import run_ch4_v11_ab as base_runner  # noqa: E402
import run_ch4_v13_proto as v13_ch4  # noqa: E402

# Generic supplier/gas-pipe boilerplate leak guard + narrow-domain scope guard (zero project/std hardcoding)
BOILERPLATE_LEAK_TOKENS = ("来气方向", "劳动局", "燃气管道")
OFF_SCOPE_NAME_TOKENS = ("黄土", "冻土", "盐渍", "膨胀土", "架空电力线路", "地下铁道", "铁路", "变电站", "公路桥涵")
# Narrower cross-industry names allowed only when no general/hydro/water hit exists; drop OCR-garbled chunks
GARBLED_OCR_RE = re.compile(r"(?:[（(]\s*[ａ-ｚＡ-Ｚｎｌｍ]{1,4}\s*){3,}")

CRAFT_MODULES: List[Dict[str, Any]] = [
    {
        "id": "earthwork_excavation",
        "title": "土石方基坑开挖、验槽与分层回填压实",
        "keywords": ["开挖", "基槽", "基坑", "验槽", "回填", "压实", "边坡", "垫层", "清基"],
        "queries": [
            "基坑开挖 放坡 基底验槽 钎探",
            "基坑 墙背 分层回填 压实度 每层厚度",
        ],
    },
    {
        "id": "concrete_rebar_waterstop",
        "title": "混凝土、钢筋、止水预埋、满水试验与防水防腐",
        "keywords": ["钢筋", "模板", "混凝土", "浇筑", "养护", "止水", "套管", "满水", "防水", "防腐", "池体"],
        "queries": [
            "混凝土 保护层厚度 抗渗 养护 14d",
            "水池 满水试验 渗水量 24h",
            "止水带 搭接 热熔 预埋套管",
            "防水砂浆 抹灰 配合比 厚度",
        ],
    },
    {
        "id": "scaffolding",
        "title": "脚手架与承重支撑架搭设、验收及拆除",
        "keywords": ["脚手架", "支撑架", "盘扣", "扣件", "满堂架", "排架", "拆架", "立杆"],
        "queries": [
            "脚手架 立杆间距 步距 剪刀撑 验收",
            "脚手架 拆除 顺序 六级风 停工",
        ],
    },
    {
        "id": "equipment_pipe_install",
        "title": "成套设备基础复核、安装、管道焊接与压力试验",
        "keywords": ["设备安装", "泵", "搅拌", "排泥", "管道", "阀门", "法兰", "焊接", "试压", "调试", "灌浆"],
        "queries": [
            "设备基础 复核 垫铁 二次灌浆",
            "给排水 压力管道 水压试验 强度 严密性",
            "焊接 咬边 焊缝 外观检验",
        ],
    },
    {
        "id": "crane_lifting",
        "title": "起重机械吊装、试吊、索具与大风停吊",
        "keywords": ["吊装", "起重", "汽车吊", "履带吊", "塔吊", "桥机", "试吊", "索具", "吊耳"],
        "queries": [
            "起重吊装 试吊 离地 警戒 六级风",
            "吊索具 钢丝绳 安全系数 报废",
        ],
    },
    {
        "id": "electrical_grounding",
        "title": "临时用电、电控仪表接线与防雷接地",
        "keywords": ["用电", "配电", "电控", "电缆", "仪表", "接地", "防雷", "接地电阻", "照明"],
        "queries": [
            "施工临时用电 三级配电 两级漏电 30mA 0.1s",
            "接地装置 接地电阻 搭接长度 焊接",
        ],
    },
    {
        "id": "safety_monitoring",
        "title": "施工期安全监测（测点、频率、报警阈值与反馈）",
        "keywords": ["监测", "沉降", "位移", "报警", "阈值", "测点", "收敛", "巡视"],
        "queries": [
            "基坑监测 监测频率 报警值 沉降 位移",
            "地下洞室 监测 频率 位移",
        ],
    },
    {
        "id": "modular_ancillary_rooms",
        "title": "装配式活动板房与附属控制/药剂间",
        "keywords": ["活动板房", "板房", "彩钢", "控制间", "药剂间", "值班室", "临建"],
        "queries": [
            "活动板房 A级 阻燃 防火间距 施工现场",
            "施工现场 临时房屋 消防 防火间距",
        ],
    },
]


def _norm_code(code: str) -> str:
    return re.sub(r"\s+", "", (code or "")).upper()


def _extract_codes(match_obj: Dict[str, Any]) -> List[str]:
    blob = " ".join(
        str(match_obj.get(k) or "") for k in ("standard_code", "filename", "doc_title")
    )
    return sorted({_norm_code(m.group(0)): m.group(0).strip() for m in base_runner.STD_CODE_RE.finditer(blob)}.values())


def _is_active_record(codes: List[str], active_set: set, abolished_set: set) -> str:
    for c in codes:
        nc = _norm_code(c)
        if nc in abolished_set:
            return ""
        if nc in active_set:
            return c
    return ""


def _render_card_md(card: Dict[str, Any]) -> str:
    lines = [
        f"### 标准工艺卡：{card['title']}",
        "",
        f"- 核验基准日：{card['verified_as_of']}｜状态：仅收录现行有效规范原文（不含项目私有数值）",
        f"- 适用触发词：{'、'.join(card['keywords'])}",
        "",
    ]
    for idx, cl in enumerate(card["clauses"], 1):
        meta = " | ".join(
            x for x in (cl.get("standard_code"), cl.get("standard_name"), f"p.{cl['page_start']}" if cl.get("page_start") else "", cl.get("sector_label"), cl.get("binding_force_label")) if x
        )
        lines.append(f"{idx}. **[{meta}]**")
        if cl.get("precedence_note"):
            lines.append(f"   - 适用提示：{cl['precedence_note']}")
        lines.append(f"   - 原文摘录：{cl['snippet']}")
    if not card["clauses"]:
        lines.append("（本次检索未命中通过现行有效核验的原文条目。）")
    return "\n".join(lines) + "\n"


def build_cards(
    rag_url: str,
    as_of_date: str,
    out_dir: Path,
    libraries: List[str],
    top_k: int = 4,
    industry: str = "pumped_storage_power",
) -> Dict[str, Any]:
    out_dir.mkdir(parents=True, exist_ok=True)
    raw_hits_by_mod: Dict[str, List[Dict[str, Any]]] = {}
    all_codes: set = set()
    blocked_pats = [
        re.compile(p["pattern"]) for p in v13_ch4.load_industry_blocked_patterns(industry)
    ]

    for mod in CRAFT_MODULES:
        collected: List[Dict[str, Any]] = []
        seen_sig = set()
        for q in mod["queries"]:
            resp = base_runner.rag_retrieve(rag_url, q, as_of_date, libraries, top_k=top_k)
            for m in (resp.get("text_matches") or [])[:top_k]:
                snip = str(m.get("snippet") or "").strip().replace("\n", " ")
                if len(snip) < 40 or any(tok in snip for tok in BOILERPLATE_LEAK_TOKENS):
                    continue
                if GARBLED_OCR_RE.search(snip):
                    continue
                fname = str(m.get("filename") or "")
                if any(tok in fname for tok in OFF_SCOPE_NAME_TOKENS):
                    continue
                codes = _extract_codes(m)
                if not codes:
                    continue
                if any(rx.search(c) for rx in blocked_pats for c in codes) or any(rx.search(snip) for rx in blocked_pats):
                    continue
                sig = (str(m.get("filename") or ""), str(m.get("page_start") or ""), snip[:80])
                if sig in seen_sig:
                    continue
                seen_sig.add(sig)
                all_codes.update(codes)
                collected.append({
                    "query": q,
                    "codes": codes,
                    "library": str(m.get("library_name") or ""),
                    "filename": str(m.get("filename") or ""),
                    "page_start": m.get("page_start"),
                    "sector_label": str(m.get("sector_label") or ""),
                    "binding_force_label": str(m.get("binding_force_label") or ""),
                    "precedence_note": str(m.get("precedence_note") or "").strip(),
                    "snippet": snip[:580],
                })
        raw_hits_by_mod[mod["id"]] = collected

    ledger = base_runner.rag_check_batch(rag_url, sorted(all_codes), as_of_date) if all_codes else {}
    abolished_set = {_norm_code(str(a.get("standard_code") or "")) for a in (ledger.get("abolished_alerts") or [])}
    active_set = set()
    code_names: Dict[str, str] = {}
    for rec in ledger.get("lifecycle_records") or []:
        if rec.get("match_kind") != "exact" or rec.get("superseded_by"):
            continue
        code = str(rec.get("standard_code") or "").strip()
        nc = _norm_code(code)
        st = str(rec.get("registry_norm_status") or rec.get("norm_status") or "").lower()
        if st == "active" and nc not in abolished_set:
            active_set.add(nc)
            code_names[nc] = str(rec.get("standard_name") or "").strip()

    index_cards: List[Dict[str, Any]] = []
    skipped_inactive = 0
    for mod in CRAFT_MODULES:
        verified_clauses: List[Dict[str, Any]] = []
        for h in raw_hits_by_mod.get(mod["id"]) or []:
            ok_code = _is_active_record(h["codes"], active_set, abolished_set)
            if not ok_code:
                skipped_inactive += 1
                continue
            std_name = code_names.get(_norm_code(ok_code), h["filename"].rsplit(".", 1)[0])
            if any(tok in std_name for tok in OFF_SCOPE_NAME_TOKENS):
                skipped_inactive += 1
                continue
            verified_clauses.append({
                "standard_code": ok_code,
                "standard_name": std_name,
                "library": h["library"],
                "filename": h["filename"],
                "page_start": h["page_start"],
                "sector_label": h["sector_label"],
                "binding_force_label": h["binding_force_label"],
                "precedence_note": h["precedence_note"],
                "snippet": h["snippet"],
                "query": h["query"],
            })
        card_obj = {
            "id": mod["id"],
            "title": mod["title"],
            "keywords": mod["keywords"],
            "verified_as_of": as_of_date,
            "verified_active_only": True,
            "clauses": verified_clauses[:6],
        }
        (out_dir / f"{mod['id']}.json").write_text(json.dumps(card_obj, ensure_ascii=False, indent=2), encoding="utf-8")
        (out_dir / f"{mod['id']}.md").write_text(_render_card_md(card_obj), encoding="utf-8")
        index_cards.append({
            "id": mod["id"],
            "title": mod["title"],
            "keywords": mod["keywords"],
            "json_file": f"{mod['id']}.json",
            "md_file": f"{mod['id']}.md",
            "clauses_count": len(card_obj["clauses"]),
            "standards": sorted({c["standard_code"] for c in card_obj["clauses"]}),
            "verified_as_of": as_of_date,
            "verified_active_only": True,
        })

    idx_obj = {
        "schema_version": 1,
        "generated_at": as_of_date,
        "rag_url": rag_url,
        "libraries": libraries,
        "skipped_inactive_or_unverified": skipped_inactive,
        "cards": index_cards,
    }
    (out_dir / "index.json").write_text(json.dumps(idx_obj, ensure_ascii=False, indent=2), encoding="utf-8")
    return idx_obj


def main() -> int:
    ap = argparse.ArgumentParser(description="Build RAG-verified active-standard craft cards.")
    ap.add_argument("--rag-url", default="http://127.0.0.1:8082")
    ap.add_argument("--as-of-date", default=datetime.date.today().isoformat())
    ap.add_argument("--out-dir", default=str(PLAN_ROOT / "references" / "craft_cards"))
    ap.add_argument("--libraries", default="")
    ap.add_argument("--top-k", type=int, default=6)
    ap.add_argument("--industry", default="pumped_storage_power", help="Industry profile for SSOT blockedPatterns filter")
    args = ap.parse_args()

    lib_override = [x.strip() for x in args.libraries.split(",") if x.strip()]
    libs = base_runner.fetch_controlled_libraries(args.rag_url, lib_override)
    idx = build_cards(args.rag_url, args.as_of_date, Path(args.out_dir), libs, top_k=args.top_k, industry=args.industry)
    print(json.dumps(idx, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
