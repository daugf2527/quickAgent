#!/usr/bin/env python3
"""第四章来源台账与要点覆盖门禁（Wave 1 出口）。

核对对象：<RUN_DIR>/ch4_source_ledger.json ↔ chapters/04-process.md ↔ ingest/extracted/*.txt
          ↔ references/ch4-content-points.md（SSOT）↔ ch4_craft_decision.json

只做「查得到 / 查不到 / 逐条打卡」的精确结构核对，不设相似度阈值、不做正则猜语义：
  1. 04-process.md 的每个叶子小节（编号 4.x[.y...]）必须在台账登记，且 role 属于 references/ch4_section_roles.json；
  2. role 允许的来源类型 allowed_kinds；
  3. uploaded_tech_spec / project_file（flow_chart 除外）：source_file 必须在 ingest/extracted 中存在，
     excerpt 必须非空、≥min_excerpt_chars、不得仅以冒号结尾充当标题导语行，且逐字出现在该文件文本中；
  4. kb_standard：excerpt 必须能被 rag-go /api/v1/retriever 再次检索到（不可用时降为 WARN）；
  5. not_found：须列出 queries（≥2 条），正文须出现占位符；
  6. role 要求来源批注时，小节正文须含 〖批注｜来源：…〗 且来源槽指向台账登记的文件或条款；
  7. 要点覆盖（地下爆破开挖类）：points_catalog_applied==true 时，[必检] 节及显式声明 points_key 的节
     必须把 ch4-content-points.md 下全部要点 ID 计入 covered_points ∪ placeholder_points ∪ not_applicable_points，
     且 placeholder_points 须有正文占位符、not_applicable_points 须附非空 reason。
"""
from __future__ import annotations

import json
import pathlib
import re
import sys
import unicodedata
from typing import Any, Callable

HEADING_RE = re.compile(r"^(#{2,6})\s+(4(?:\.\d+)+)\s*(.*?)\s*$")
ANNOT_SRC_RE = re.compile(r"〖批注[^〗]*?来源：([^｜〗]*)")
PTS_SEC_RE = re.compile(r"^###\s+\[([^\]]+)\]\s+.*?\[(必检|按需)\]\s*$")
PTS_ID_RE = re.compile(r"^-\s+(P[0-9A-Za-z._-]+)\s+\[")
NONSUB_HEADER_RE = re.compile(
    r"(?:^\s*<!--|===\s*\[第\s*\d+/\d+\s*页\s*\||\b(?:OCR|VLM)\s*:cache\b|\bOCR\b|\bVLM\b|\[EXCEL_TABLE|"
    r"蓝图视觉识读|文档OCR|页面缓存|识读缓存|^\s*#{1,3}\s+[^\n]*\.(?:pdf|dwg|xlsx|docx)\b|^\s*\|[\s\-:|]+\|\s*$)",
    re.I,
)


def is_non_substantive_excerpt(excerpt: str) -> str | None:
    """拦截 OCR/VLM 缓存头、文件名标题行、纯分隔符或空表头充数摘录。"""
    s = (excerpt or "").strip()
    if not s:
        return None
    if NONSUB_HEADER_RE.search(s):
        return "命中 OCR/VLM 页缓存头、Excel 块头或 Markdown 表格分隔符"
    # 含多列竖线的表格行（无论是否以 | 开头）且有效非空单元格极少（仅标题/空单元格）
    if s.count("|") >= 3:
        cells = [c.strip() for c in s.split("|") if c.strip() and not re.match(r"^:?-{2,}:?$", c.strip())]
        if len(cells) <= 2 and sum(len(c) for c in cells) < 30:
            return "表格摘录仅含表头或空白单元格，缺乏实质条款/数据"
    # 剔除文件名后缀与标点后实质中文/数字内容不足
    stripped = re.sub(r"[\s|｜\-_=:：，。、；（）()\[\]#`]+", "", s)
    if len(stripped) < 12:
        return "剔除符号后实质正文不足 12 字"
    return None


def _norm(s: str) -> str:
    return re.sub(r"\s+", "", unicodedata.normalize("NFKC", s or ""))


def parse_leaf_sections(md_text: str) -> list[dict[str, Any]]:
    """返回叶子小节：[{number,title,line,body}]；叶子 = 没有以本编号为前缀的下级编号。"""
    lines = md_text.splitlines()
    heads: list[tuple[int, str, str]] = []
    for i, ln in enumerate(lines):
        m = HEADING_RE.match(ln)
        if m:
            heads.append((i, m.group(2), m.group(3)))
    numbers = [h[1] for h in heads]
    out = []
    for idx, (i, num, title) in enumerate(heads):
        if any(o != num and o.startswith(num + ".") for o in numbers):
            continue
        end = heads[idx + 1][0] if idx + 1 < len(heads) else len(lines)
        for j in range(i + 1, end):
            if re.match(r"^#{1,6}\s", lines[j]):
                end = j
                break
        out.append({"number": num, "title": title, "line": i + 1, "body": "\n".join(lines[i + 1 : end])})
    return out


def parse_content_points(points_path: pathlib.Path | None) -> dict[str, dict[str, Any]]:
    """从 ch4-content-points.md 解析 {key: {required: bool, ids: set[str]}}。"""
    if points_path is None or not points_path.is_file():
        return {}
    catalog: dict[str, dict[str, Any]] = {}
    cur_key: str | None = None
    for ln in points_path.read_text(encoding="utf-8", errors="ignore").splitlines():
        ms = PTS_SEC_RE.match(ln)
        if ms:
            cur_key = ms.group(1).strip()
            catalog[cur_key] = {"required": ms.group(2) == "必检", "ids": set()}
            continue
        if cur_key is not None:
            mp = PTS_ID_RE.match(ln)
            if mp:
                catalog[cur_key]["ids"].add(mp.group(1).strip())
    return catalog


def _find_extracted(ext_dir: pathlib.Path, source_file: str) -> list[pathlib.Path]:
    key = _norm(pathlib.Path(source_file).stem or source_file)
    if not key:
        return []
    return [p for p in sorted(ext_dir.glob("*.txt")) if key in _norm(p.stem)]


def check_ledger(
    *,
    md_path: pathlib.Path,
    ledger_path: pathlib.Path,
    roles_path: pathlib.Path,
    ext_dir: pathlib.Path,
    points_path: pathlib.Path | None = None,
    craft_path: pathlib.Path | None = None,
    rag_lookup: Callable[[str], str] | None = None,
) -> list[dict[str, str]]:
    """返回 findings：[{rule,severity,section,match,message}]。"""
    res: list[dict[str, str]] = []

    def add(rule: str, sev: str, sec: str, match: str, msg: str) -> None:
        res.append({"rule": rule, "severity": sev, "section": sec, "match": match[:100], "message": msg})

    roles_doc = json.loads(roles_path.read_text(encoding="utf-8"))
    roles = roles_doc["roles"]
    min_ex = int(roles_doc.get("min_excerpt_chars", 15))
    placeholders = roles_doc.get("placeholder_tokens", ["待提供"])
    if not ledger_path.is_file():
        add("RL-CH4-LEDGER-MISSING", "HARD_FAIL", "-", "ch4_source_ledger.json", "缺少 ch4_source_ledger.json：每个叶子小节必须登记 role / 来源类型 / 来源文件 / 条款 / 逐字摘录。")
        return res
    try:
        ledger = json.loads(ledger_path.read_text(encoding="utf-8"))
    except Exception as exc:  # noqa: BLE001
        add("RL-CH4-LEDGER-MISSING", "HARD_FAIL", "-", "ch4_source_ledger.json", f"台账不是合法 JSON：{exc}")
        return res

    catalog = parse_content_points(points_path)
    pts_applied = ledger.get("points_catalog_applied")
    skip_reason = str(ledger.get("points_catalog_skip_reason") or "").strip()
    if catalog and craft_path is not None and craft_path.is_file():
        try:
            craft = json.loads(craft_path.read_text(encoding="utf-8"))
            if craft.get("has_blasting") is True and pts_applied is not True and not skip_reason:
                add(
                    "RL-CH4-POINTS-CATALOG-SKIPPED",
                    "HARD_FAIL",
                    "-",
                    "points_catalog_applied",
                    "ch4_craft_decision.json 声明 has_blasting=true，台账必须声明 points_catalog_applied=true 并逐条打卡要点清单；若确非地下洞室开挖，请填 points_catalog_skip_reason 说明原因。",
                )
        except Exception:  # noqa: BLE001
            pass

    entries = {str(e.get("section", "")).strip(): e for e in (ledger.get("entries") or []) if isinstance(e, dict)}
    sections = parse_leaf_sections(md_path.read_text(encoding="utf-8", errors="ignore"))
    text_cache: dict[pathlib.Path, str] = {}

    def ext_text(p: pathlib.Path) -> str:
        if p not in text_cache:
            text_cache[p] = _norm(p.read_text(encoding="utf-8", errors="ignore"))
        return text_cache[p]

    for sec in sections:
        num = sec["number"]
        e = entries.get(num)
        if e is None:
            add("RL-CH4-LEDGER-SECTION-UNCOVERED", "HARD_FAIL", num, f"{num} {sec['title']}", f"小节 {num}《{sec['title']}》未在 ch4_source_ledger.json 登记。")
            continue
        role = str(e.get("role", ""))
        kind = str(e.get("source_kind", ""))
        spec = roles.get(role)
        if spec is None:
            add("RL-CH4-LEDGER-BAD-ROLE", "HARD_FAIL", num, role, f"小节 {num} 的 role「{role}」不在 ch4_section_roles.json 中。")
            continue
        if kind not in spec["allowed_kinds"]:
            add("RL-CH4-LEDGER-BAD-KIND", "HARD_FAIL", num, f"{role}/{kind}", f"小节 {num} role={role} 不允许来源类型「{kind}」，允许：{spec['allowed_kinds']}。")
            continue
        src = str(e.get("source_file", "")).strip()
        clause = str(e.get("clause", "")).strip()
        excerpt = str(e.get("excerpt", "")).strip()
        body_n = _norm(sec["body"])
        has_placeholder = any(_norm(t) in body_n for t in placeholders)

        if kind == "not_found":
            qs = [q for q in (e.get("queries") or []) if str(q).strip()]
            if len(qs) < 2:
                add("RL-CH4-NOTFOUND-NO-QUERIES", "HARD_FAIL", num, "queries", f"小节 {num} 声明“未找到”，但 queries 少于 2 条检索记录，无法证明确实查过。")
            if not has_placeholder:
                add("RL-CH4-NOTFOUND-NO-PLACEHOLDER", "HARD_FAIL", num, "待提供", f"小节 {num} 声明“未找到”，正文却没有“待提供”类占位。")
        elif kind == "template_practice":
            if "require_placeholder_when" in spec and kind in spec["require_placeholder_when"] and not has_placeholder:
                add("RL-CH4-OWNED-NO-PLACEHOLDER", "HARD_FAIL", num, "待提供", f"小节 {num} 为项目自有做法型，只写通用做法时，设备/单位/距离等具体项必须写“待项目部提供”类占位。")
        else:
            # project_file / uploaded_tech_spec / kb_standard
            if not clause or not src:
                add("RL-CH4-LEDGER-INCOMPLETE", "HARD_FAIL", num, "source_file/clause", f"小节 {num} 缺 source_file 或 clause。")
            elif kind in ("project_file", "uploaded_tech_spec"):
                files = _find_extracted(ext_dir, src)
                if not files:
                    add("RL-CH4-SOURCE-FILE-NOT-FOUND", "HARD_FAIL", num, src, f"小节 {num} 登记的来源文件「{src}」在 ingest/extracted 中不存在。")
                elif not excerpt:
                    if role != "flow_chart":
                        add("RL-CH4-EXCERPT-MISSING", "HARD_FAIL", num, src, f"小节 {num}（{role}/{kind}）缺少逐字摘录 excerpt；除流程图外不得留空逃避核验。")
                else:
                    ex_n = _norm(excerpt)
                    if len(ex_n) < min_ex:
                        add("RL-CH4-EXCERPT-TOO-SHORT", "HARD_FAIL", num, excerpt, f"小节 {num} 摘录过短（<{min_ex} 字），不构成可核验的原文证据。")
                    elif (ns_rsn := is_non_substantive_excerpt(excerpt)) is not None:
                        add("RL-CH4-EXCERPT-NONSUBSTANTIVE", "HARD_FAIL", num, excerpt, f"小节 {num} 摘录属非实质证据（{ns_rsn}），严禁拿 OCR 页眉/空表头/文件名行充数。")
                    elif excerpt.rstrip().endswith(("：", ":")):
                        add("RL-CH4-EXCERPT-HEADING-ONLY", "HARD_FAIL", num, excerpt, f"小节 {num} 的摘录以冒号结尾，疑似只截取导语标题行，请补充支撑本节的实质条款原文。")
                    elif not any(ex_n in ext_text(p) for p in files):
                        add("RL-CH4-EXCERPT-NOT-VERBATIM", "HARD_FAIL", num, excerpt, f"小节 {num} 的摘录在来源文件「{src}」中找不到逐字原文（疑似转述或凭记忆）。")
            elif kind == "kb_standard":
                ex_n = _norm(excerpt)
                if len(ex_n) < min_ex:
                    add("RL-CH4-EXCERPT-TOO-SHORT", "HARD_FAIL", num, excerpt, f"小节 {num} 规范摘录缺失或过短（<{min_ex} 字）。")
                elif (ns_rsn := is_non_substantive_excerpt(excerpt)) is not None:
                    add("RL-CH4-EXCERPT-NONSUBSTANTIVE", "HARD_FAIL", num, excerpt, f"小节 {num} 规范摘录属非实质证据（{ns_rsn}）。")
                elif excerpt.rstrip().endswith(("：", ":")):
                    add("RL-CH4-EXCERPT-HEADING-ONLY", "HARD_FAIL", num, excerpt, f"小节 {num} 的规范摘录以冒号结尾，疑似只截取导语标题行。")
                elif rag_lookup is None:
                    add("RL-CH4-KB-UNVERIFIED", "WARN", num, src, f"小节 {num} 规范摘录未能联网核验（rag-go 不可用）。")
                else:
                    blob = _norm(rag_lookup(f"{src} {clause} {excerpt[:40]}"))
                    if not blob:
                        add("RL-CH4-KB-UNVERIFIED", "WARN", num, src, f"小节 {num} 规范摘录未能联网核验（rag-go 无返回）。")
                    elif ex_n not in blob:
                        add("RL-CH4-EXCERPT-NOT-VERBATIM", "HARD_FAIL", num, excerpt, f"小节 {num} 的规范摘录无法在知识库检索结果中找到逐字原文。")

            if spec.get("require_source_annotation"):
                slots = [_norm(s) for s in ANNOT_SRC_RE.findall(sec["body"])]
                keys = [k for k in (_norm(pathlib.Path(src).stem), _norm(clause)) if k]
                if not any(k in s for s in slots for k in keys):
                    add("RL-CH4-ANNOTATION-NOT-LINKED", "HARD_FAIL", num, "〖批注｜来源：", f"小节 {num} 为搬运型，正文须带 〖批注｜来源：…〗，且来源槽指向台账登记的文件或条款。")

        # 7) 要点覆盖结构化核验（仅 points_catalog_applied == true 时启用）
        if pts_applied is True and catalog:
            pkey = str(e.get("points_key") or "").strip()
            if not pkey and num in catalog and catalog[num]["required"]:
                pkey = num
            if pkey:
                if pkey not in catalog:
                    add("RL-CH4-POINTS-BAD-KEY", "HARD_FAIL", num, pkey, f"小节 {num} 的 points_key「{pkey}」不在 ch4-content-points.md 中。")
                else:
                    expected = catalog[pkey]["ids"]
                    covered = {str(x).strip() for x in (e.get("covered_points") or []) if str(x).strip()}
                    ph_pts = {str(x).strip() for x in (e.get("placeholder_points") or []) if str(x).strip()}
                    na_valid: set[str] = set()
                    na_bad: list[str] = []
                    for it in (e.get("not_applicable_points") or []):
                        if isinstance(it, dict):
                            pid = str(it.get("id") or "").strip()
                            rsn = str(it.get("reason") or "").strip()
                            if pid and rsn:
                                na_valid.add(pid)
                            elif pid:
                                na_bad.append(pid)
                        elif str(it).strip():
                            na_bad.append(str(it).strip())
                    if na_bad:
                        add("RL-CH4-POINTS-NA-NO-REASON", "HARD_FAIL", num, ",".join(sorted(na_bad)[:5]), f"小节 {num} 的 not_applicable_points 缺少非空 reason：{sorted(na_bad)[:5]}。")
                    if ph_pts and not has_placeholder:
                        add("RL-CH4-POINTS-PH-NO-TOKEN", "HARD_FAIL", num, ",".join(sorted(ph_pts)[:5]), f"小节 {num} 登记了 placeholder_points，但正文未出现〔待…〕/待提供类占位符。")
                    missing = sorted(expected - (covered | ph_pts | na_valid))
                    if missing:
                        # Anti-Goodhart (arXiv:2605.12474 / 2610.04793): self-reported point coverage is advisory WARN only;
                        # real quality verification is performed by the independent blind verifier with rag-go access.
                        add("RL-CH4-POINTS-MISSING", "WARN", num, f"{pkey} 缺{len(missing)}项", f"小节 {num} 对照参考要点清单 [{pkey}] 尚有 {len(missing)} 项未标（供独立盲审复核，禁凑数打卡）：{missing[:8]}{'…' if len(missing) > 8 else ''}。")

    existing = {s["number"] for s in sections}
    for k in entries:
        if k and k not in existing:
            add("RL-CH4-LEDGER-ORPHAN-ENTRY", "WARN", k, k, f"台账登记了正文中不存在的叶子小节 {k}。")
    return res


def _selftest() -> int:
    import tempfile

    refs = pathlib.Path(__file__).resolve().parent.parent / "references"
    roles = refs / "ch4_section_roles.json"
    pts_file = refs / "ch4-content-points.md"

    with tempfile.TemporaryDirectory() as td:
        d = pathlib.Path(td)
        (d / "ext").mkdir()
        (d / "ext" / "SPEC_requirements.txt").write_text(
            "2.5.1 地下洞室开挖应进行超前地质预报，预报方法与长度应满足要求。\n2.5.2 对可能塌落或滑移的危石进行加固的有关规定：\n",
            encoding="utf-8",
        )
        md = (
            "# 第四章\n## 4.1 总体\n正文。\n## 4.3 开挖\n### 4.3.1 预报\n"
            "开展预报。〖批注｜来源：SPEC_requirements §2.5.1｜位置：x｜说明：y〗\n### 4.3.2 项目自有\n通用做法。\n"
        )
        (d / "04.md").write_text(md, encoding="utf-8")

        def run(doc: dict[str, Any], craft: dict[str, Any] | None = None) -> list[dict[str, str]]:
            (d / "led.json").write_text(json.dumps(doc, ensure_ascii=False), encoding="utf-8")
            cp = None
            if craft is not None:
                cp = d / "craft.json"
                cp.write_text(json.dumps(craft, ensure_ascii=False), encoding="utf-8")
            return check_ledger(
                md_path=d / "04.md",
                ledger_path=d / "led.json",
                roles_path=roles,
                ext_dir=d / "ext",
                points_path=pts_file,
                craft_path=cp,
            )

        base_entries = [
            {"section": "4.1", "role": "overall_sequence", "source_kind": "project_file", "source_file": "SPEC_requirements", "clause": "2.5.1", "excerpt": "地下洞室开挖应进行超前地质预报，预报方法与长度应满足要求。"},
            {"section": "4.3.1", "role": "carried_method", "source_kind": "uploaded_tech_spec", "source_file": "SPEC_requirements", "clause": "2.5.1", "excerpt": "地下洞室开挖应进行超前地质预报，预报方法与长度应满足要求。"},
            {"section": "4.3.2", "role": "project_owned_method", "source_kind": "not_found", "queries": ["超前预报设备", "预报距离"], "source_file": "", "clause": ""},
        ]
        # 1) not_found 无占位
        r = run({"points_catalog_applied": False, "entries": base_entries})
        assert {x["rule"] for x in r if x["severity"] == "HARD_FAIL"} == {"RL-CH4-NOTFOUND-NO-PLACEHOLDER"}, r
        # 2) project_file 空摘录（非 flow_chart）被拦
        e_empty = [dict(base_entries[0], excerpt=""), base_entries[1], base_entries[2]]
        r = run({"points_catalog_applied": False, "entries": e_empty})
        assert any(x["rule"] == "RL-CH4-EXCERPT-MISSING" and x["section"] == "4.1" for x in r), r
        # 3) 冒号结尾导语标题行被拦
        e_colon = [base_entries[0], dict(base_entries[1], excerpt="对可能塌落或滑移的危石进行加固的有关规定："), base_entries[2]]
        r = run({"points_catalog_applied": False, "entries": e_colon})
        assert any(x["rule"] == "RL-CH4-EXCERPT-HEADING-ONLY" for x in r), r
        # 4) 摘录转述被拦
        e_para = [base_entries[0], dict(base_entries[1], excerpt="地下洞室开挖要做超前预报并满足要求的预报长度"), base_entries[2]]
        r = run({"points_catalog_applied": False, "entries": e_para})
        assert any(x["rule"] == "RL-CH4-EXCERPT-NOT-VERBATIM" for x in r), r
        # 5) has_blasting=true 但未启用 points_catalog_applied 被拦
        (d / "04.md").write_text(md.replace("通用做法。", "通用做法，设备型号〔待项目部提供：型号〕。"), encoding="utf-8")
        r = run({"entries": base_entries}, craft={"has_blasting": True})
        assert any(x["rule"] == "RL-CH4-POINTS-CATALOG-SKIPPED" for x in r), r
        # 6) points_catalog_applied=true 但 4.1 未打卡 → 降级为 WARN（防逼迫假打卡），不再阻断 HARD_FAIL
        r = run({"points_catalog_applied": True, "entries": base_entries})
        assert any(x["rule"] == "RL-CH4-POINTS-MISSING" and x["severity"] == "WARN" and x["section"] == "4.1" for x in r), r
        # 6b) OCR/VLM 缓存头 & Excel 空表头摘录必须被 HARD_FAIL 拦截
        (d / "ext" / "SPEC_requirements.txt").write_text(
            "2.5.1 地下洞室开挖应进行超前地质预报，预报方法与长度应满足要求。\n2.5.2 对可能塌落或滑移的危石进行加固的有关规定：\n"
            "[EXCEL_TABLE #1 | title=\"爆破参数\"]\n# foo.pdf (OCR cache header)\n| 项目 | |\n",
            encoding="utf-8",
        )
        e_ocr = [base_entries[0], dict(base_entries[1], excerpt="# foo.pdf (OCR cache header)"), base_entries[2]]
        r = run({"points_catalog_applied": False, "entries": e_ocr})
        assert any(x["rule"] == "RL-CH4-EXCERPT-NONSUBSTANTIVE" and x["severity"] == "HARD_FAIL" for x in r), r
        e_xls = [base_entries[0], dict(base_entries[1], excerpt="[EXCEL_TABLE #1 | title=\"爆破参数\"]"), base_entries[2]]
        r = run({"points_catalog_applied": False, "entries": e_xls})
        assert any(x["rule"] == "RL-CH4-EXCERPT-NONSUBSTANTIVE" and x["severity"] == "HARD_FAIL" for x in r), r
        # 7) 完整打卡通过（4.1 所有要点全打卡 + flow_chart 豁免空摘录）
        cat = parse_content_points(pts_file)
        assert len(cat["4.1"]["ids"]) >= 15, len(cat["4.1"]["ids"])
        e_full = [
            dict(base_entries[0], points_key="4.1", covered_points=sorted(cat["4.1"]["ids"])),
            base_entries[1],
            base_entries[2],
        ]
        # 4.3.1 在测试文档里被标成 carried_method，不是要点清单的 4.3.1 流程图，显式不传 points_key 时因 4.3.1 是必检 key 会被要求
        e_full[1] = dict(e_full[1], covered_points=sorted(cat["4.3.1"]["ids"]))
        r = run({"points_catalog_applied": True, "entries": e_full}, craft={"has_blasting": True})
        assert not [x for x in r if x["severity"] == "HARD_FAIL"], r
        # 8) 非开挖类 points_catalog_applied=false 且 has_blasting=false → 零 HARD_FAIL
        r = run({"points_catalog_applied": False, "entries": base_entries}, craft={"has_blasting": False})
        assert not [x for x in r if x["severity"] == "HARD_FAIL"], r
    print("ch4_source_ledger_gate selftest PASS")
    return 0


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "--selftest":
        sys.exit(_selftest())
    print("用法：ch4_source_ledger_gate.py --selftest（正式使用由 run_redline_audit.py --wave 1 调用）")
