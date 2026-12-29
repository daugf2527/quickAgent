#!/usr/bin/env python3
"""
run_redline_audit.py — 行业合规红线、禁用/过期规范、跨章节参数一致性、算术闭合与结构完整性自动审计器
（扫描正文红线时自动剔除 〖批注｜...〗 内部的文件名/冲突说明文字，同时对批注做内部 .md 模板名防泄露检查，并强制拦截气象表文打架、分层高程差不闭合、人员合计不闭合、LEC未打分或乘积不符、强条打包引用、表格“同上”偷懒、第2章悬空引用等评审一票否决项）
"""
from __future__ import annotations
import argparse
import contextlib
import datetime
import json
import pathlib
import re
import sys

PLACEHOLDER_RE = re.compile(r"\[待[^\]]+\]")
DEFERRED_PLACEHOLDER_RE = re.compile(r"〔待[^〕]*〕")
TPL_BRANCH_LABEL_RE = re.compile(r"^(?:#{2,6}\s+.*分支\s*[AB]|.*\|\s*分支\s*[AB]\s*\|)")
COMMENT_RE = re.compile(r"〖\s*批注\s*[｜|:：]\s*([^〗]+?)\s*〗|【\s*批注\s*[｜|:：]\s*([^】]+?)\s*】")
NEGATION_GUARD_RE = re.compile(r"(?:严禁|禁止|不得|杜绝|禁用|严禁使用|不得采用|严禁配备|不得配置|已淘汰|淘汰)")
TPL_LEAK_RE = re.compile(
    r"(?:ch0[5-9]-common|0[1-5]-(?:underground|shaft|concrete|slope|hoisting|rock-support|monitoring)|"
    r"craft-modules|universal-ch[13]|母稿库|"
    r"(?:resource_bus|method_bus|g1_card|ch4_slots|ch5_9_slots|calcs_input|calcs_receipt|focused_context|kb_catalog|cad_catalog|index)\.(?:json|md)|"
    r"[a-z0-9_-]+\.md)",
    flags=re.I,
)
TPL_HINT_RE = re.compile(
    r"[（(][^）)\n]{0,38}(?:时写|时启用|选写|选填|适用时启用|涉及[^）)\n]{0,12}时写|涉[^）)\n]{0,10}时启用)[^）)\n]{0,12}[）)]|【可选子块|>>>\s*【插槽|\{\{[^}\n]+\}\}"
)
SURFACE_TUNNEL_BLACKLIST = (
    "掌子面",
    "钻爆台车",
    "支护台车",
    "相交洞口",
    "洞内应急物资柜",
    "洞内自救器",
    "隔绝式压缩氧自救器",
    "洞室围岩稳定判定",
    "洞内施工严禁使用碘钨灯",
)


def strip_comments_simple(txt: str) -> str:
    return COMMENT_RE.sub("", txt or "")


def parse_cn_date(s: str) -> datetime.date | None:
    m = re.search(r"(20\d{2})\s*[-./年]\s*(\d{1,2})\s*[-./月]\s*(\d{1,2})", str(s or ""))
    if not m:
        return None
    try:
        return datetime.date(int(m.group(1)), int(m.group(2)), int(m.group(3)))
    except ValueError:
        return None


def detect_is_surface_project(ch_dir: pathlib.Path, clean_by_file: dict[str, str]) -> tuple[bool, bool]:
    """Derive (is_surface_project, has_blasting) purely from Wave 1 ch4_craft_decision.json or Ch1/Ch4 facts (zero legacy slots)."""
    run_root = ch_dir.parent
    c4_p = run_root / "ch4_craft_decision.json"
    if c4_p.is_file():
        with contextlib.suppress(Exception):
            c4 = json.loads(c4_p.read_text(encoding="utf-8"))
            has_blast = bool(c4.get("has_blasting", False))
            env_val = str(c4.get("work_environment") or c4.get("site_type") or "").strip().lower()
            if any(k in env_val for k in ("surface", "outdoor", "地表", "露天", "地面")):
                return True, has_blast
            if any(k in env_val for k in ("underground", "cavern", "tunnel", "shaft", "地下", "洞", "井")):
                return False, has_blast
            if c4.get("drainage_mode_by_slope") and not any(k in str(c4.get("layering_plan") or "") for k in ("露天", "地表")):
                # Fall through to prose check when environment field is absent
                pass
            if "地表露天" in json.dumps(c4, ensure_ascii=False):
                return True, has_blast
    ch1_4 = (
        next((v for k, v in clean_by_file.items() if k.startswith("01")), "")
        + "\n"
        + next((v for k, v in clean_by_file.items() if k.startswith("04")), "")
    )
    has_blast_p = any(bt in next((v for k, v in clean_by_file.items() if k.startswith("04")), "") for bt in ("爆破", "装药", "炮孔", "雷管"))
    if "地表露天" in ch1_4 or "不涉及洞内暗挖" in ch1_4:
        return True, has_blast_p
    return False, has_blast_p


def add_finding(findings: list, rule_id: str, severity: str, fname: str, line_no: int, match: str, msg: str, ctx: str) -> None:
    findings.append({
        "ruleId": rule_id,
        "severity": severity,
        "file": fname,
        "line": line_no,
        "match": match,
        "message": msg,
        "context": ctx[:140],
    })


def parse_clean_markdown_tables(clean_lines: list[str]) -> list[tuple[int, list[list[str]]]]:
    """Return list of (1-based start line, rows including header row) for all markdown tables."""
    tables = []
    idx = 0
    while idx < len(clean_lines):
        if clean_lines[idx].strip().startswith("|") and idx + 1 < len(clean_lines) and re.match(r"^\|\s*:?-{2,}", clean_lines[idx + 1].strip()):
            start_ln = idx + 1
            rows = []
            while idx < len(clean_lines) and clean_lines[idx].strip().startswith("|"):
                rs = clean_lines[idx].strip()
                if not re.match(r"^\|\s*:?-{2,}", rs):
                    rows.append([c.strip() for c in rs.strip("|").split("|")])
                idx += 1
            if len(rows) >= 2:
                tables.append((start_ln, rows))
            continue
        idx += 1
    return tables


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--chapters-dir", required=True, help="待检查的章节 Markdown 目录")
    ap.add_argument("--rules", default="", help="compliance-redlines.json/.yaml 路径")
    ap.add_argument("--industry", default="pumped_storage_power", help="行业开关")
    ap.add_argument("--out", required=True, help="输出 JSON 报告路径")
    ap.add_argument("--rag-url", default="", help="可选：rag-go 服务地址（默认读 $RAG_V2_BASE_URL 或 http://127.0.0.1:8082）")
    ap.add_argument("--as-of-date", default="", help="可选：规范核验基准日 YYYY-MM-DD")
    ap.add_argument("--wave", type=int, choices=[0, 1, 2, 3, 4], default=0, help="按波次执行前置门禁（1=仅审计04-process.md与几何/规范表/未附原图门禁）")
    ap.add_argument("--skip-rag", action="store_true", help="跳过在线 rag-go 台账/强条实时核验")
    ap.add_argument("--strict", action="store_true", help="若发现任何 HARD_FAIL 红线或跨章矛盾则以退出码 2 失败")
    args = ap.parse_args()

    base = pathlib.Path(__file__).resolve().parent.parent
    if args.rules:
        rules_path = pathlib.Path(args.rules)
    else:
        json_p = base / "rules" / "compliance-redlines.json"
        rules_path = json_p if json_p.is_file() else (base / "rules" / "compliance-redlines.yaml")
    if rules_path.suffix.lower() == ".json":
        rules_doc = json.loads(rules_path.read_text(encoding="utf-8"))
    else:
        import yaml  # noqa: PLC0415
        rules_doc = yaml.safe_load(rules_path.read_text(encoding="utf-8"))

    ch_dir = pathlib.Path(args.chapters_dir)
    if args.wave == 1:
        md_files = sorted(ch_dir.glob("04-*.md"))
        if not md_files:
            md_files = sorted(ch_dir.glob("*process*.md"))
    else:
        md_files = sorted(ch_dir.glob("*.md"))
    findings = []
    placeholders = []
    deferred_placeholders = []
    comments_by_file = {}
    clean_by_file = {}
    raw_by_file = {}
    tables_by_file = {}

    for f in md_files:
        raw_text = f.read_text(encoding="utf-8", errors="ignore")
        raw_by_file[f.name] = raw_text
        comments_by_file[f.name] = len(COMMENT_RE.findall(raw_text))
        lines = raw_text.splitlines()
        clean_lines = []
        for ln_no, raw_line in enumerate(lines, 1):
            # 0) Check comments for internal .md/.json artifact leaks AND body-vs-comment AXIS_DIM contradiction
            body_preview = COMMENT_RE.sub("", raw_line)
            for cm in COMMENT_RE.finditer(raw_line):
                c_body = (cm.group(1) or cm.group(2) or "").strip()
                m_leak = TPL_LEAK_RE.search(c_body)
                if m_leak:
                    add_finding(
                        findings,
                        "RL-CMT-TPL-LEAK",
                        "HARD_FAIL",
                        f.name,
                        ln_no,
                        m_leak.group(0),
                        "气泡溯源批注暴露了内部母稿/中间 JSON 数据文件名（如 resource_bus.json / .md），必须仅标注真实上游工程文件名或国家/行业技术规范！",
                        c_body[:120],
                    )
                m_ax = re.search(r"轴线(?:总)?标注\s*(\d{4,6}(?:\.\d+)?)\s*mm", c_body)
                if m_ax:
                    ax_m = round(float(m_ax.group(1)) / 1000.0, 2)
                    for m_bm in re.finditer(r"(?:总长|包封尺寸|平面尺寸|长)[为约：:\s]*(\d{2,3}(?:\.\d+)?)\s*m(?![m²³])", body_preview):
                        b_val = float(m_bm.group(1))
                        if abs(b_val - ax_m) >= 5.0 and f"{int(ax_m)}m" not in body_preview:
                            add_finding(
                                findings,
                                "RL-PROSE-CMT-CONFLICT",
                                "HARD_FAIL",
                                f.name,
                                ln_no,
                                f"正文{b_val:g}m vs 批注轴线实标{ax_m:g}m",
                                f"批注中已读出 CAD 轴线实标尺寸 {ax_m:g}m（{m_ax.group(1)}mm），但同句正文仍沿用封面旧标题写了 {b_val:g}m！必须以轴线实标尺寸为准修正正文及构件数！",
                                body_preview.strip()[:120],
                            )

            body_line = COMMENT_RE.sub("", raw_line)
            clean_lines.append(body_line)
            for m in PLACEHOLDER_RE.finditer(body_line):
                placeholders.append({
                    "file": f.name, "line": ln_no, "token": m.group(0), "context": body_line.strip()[:120],
                })
            for m_dp in DEFERRED_PLACEHOLDER_RE.finditer(body_line):
                deferred_placeholders.append({
                    "file": f.name, "line": ln_no, "token": m_dp.group(0), "context": body_line.strip()[:120],
                })
            if TPL_BRANCH_LABEL_RE.search(body_line.strip()):
                add_finding(
                    findings,
                    "RL-TPL-BRANCH-LABEL",
                    "HARD_FAIL",
                    f.name,
                    ln_no,
                    body_line.strip()[:48],
                    "正文标题或表格中残留模板标签“分支 A / 分支 B”，装配时必须按项目选定工艺并彻底删除模板分支标签！",
                    body_line.strip()[:120],
                )
            if (
                "电子雷管" in body_line
                and re.search(r"同段并联.{0,3}异段串联", body_line)
                and not NEGATION_GUARD_RE.search(body_line[max(0, body_line.find("同段并联") - 22):body_line.find("同段并联")])
            ):
                add_finding(
                    findings,
                    "RL-BLAST-DETONATOR-MIX",
                    "HARD_FAIL",
                    f.name,
                    ln_no,
                    "电子雷管+同段并联异段串联",
                    "数码电子雷管须按厂方规程总线/支线并联挂接并编程延时，严禁混套旧式电雷管“同段并联、异段串联”接法！",
                    body_line.strip()[:120],
                )
            if "PVC" in body_line.upper() and "热熔" in body_line:
                pvc_idx = body_line.find("热熔")
                if not NEGATION_GUARD_RE.search(body_line[max(0, pvc_idx - 16):pvc_idx]):
                    add_finding(
                        findings,
                        "RL-PIPE-PVC-HEAT-FUSION",
                        "HARD_FAIL",
                        f.name,
                        ln_no,
                        "PVC+热熔连接",
                        "PVC-U 硬质排水管严禁热熔连接（仅 PE 管可热熔/电熔）；PVC-U 应采用承插粘接、橡胶密封圈或法兰连接！",
                        body_line.strip()[:120],
                    )
            for _rs_name, rs in rules_doc.get("ruleSets", {}).items():
                applies = rs.get("appliesToIndustries", ["*"])
                if "*" not in applies and args.industry not in applies:
                    continue
                for rule in rs.get("rules", []):
                    sev_raw = str(rule.get("severity") or "").strip().lower()
                    sev_mapped = "HARD_FAIL" if sev_raw in ("error", "critical", "hard_fail") else str(rule.get("severity") or "WARN")
                    for term in rule.get("forbiddenTerms", []):
                        if term in body_line:
                            add_finding(findings, rule["id"], sev_mapped, f.name, ln_no, term, rule["name"], body_line.strip())
                    for bp in rule.get("blockedPatterns", []):
                        bp_app = bp.get("appliesToIndustries", ["*"])
                        if "*" not in bp_app and args.industry not in bp_app:
                            continue
                        for m in re.finditer(bp["pattern"], body_line):
                            if bp.get("allowNegation"):
                                # Inspect the same clause (up to previous punctuation) or right before the action verb
                                matched_text = m.group(0)
                                prefix = body_line[max(0, m.start() - 16):m.start()]
                                last_punct = max(prefix.rfind("。"), prefix.rfind("；"), prefix.rfind("，"), prefix.rfind("："))
                                clause_prefix = prefix[last_punct + 1:] if last_punct >= 0 else prefix
                                # Also catch negation inside the span (e.g. "危险废物...；严禁掩埋")
                                if NEGATION_GUARD_RE.search(clause_prefix) or NEGATION_GUARD_RE.search(matched_text):
                                    continue
                            add_finding(findings, rule["id"], sev_mapped, f.name, ln_no, m.group(0), bp["reason"], body_line.strip())

            # Structural & reviewer disqualifier checks per line
            s_strip = body_line.strip()
            # 1) Heading 1 consistency: allow Bureau 14 10-chapter layout (10-drawings-calcs.md / 10-mandatory.md)
            if re.match(r"^#\s+[1-9]\s+\S+", s_strip):
                add_finding(findings, "RL-STRUCT-H1", "HARD_FAIL", f.name, ln_no, s_strip, "一级章节标题必须统一采用“# 第X章 标题”格式，严禁混用“# 5 标题”", s_strip)
            has_10ch = (ch_dir / "10-drawings-calcs.md").is_file() or (ch_dir / "10-mandatory.md").is_file()
            if (not has_10ch) and re.match(r"^#{1,2}\s*10\s+计算书", s_strip):
                add_finding(findings, "RL-STRUCT-CH10", "HARD_FAIL", f.name, ln_no, s_strip, "九章制方案严禁在文末凭空编造“第10章 计算书”，应改用独立第十章文件 10-drawings-calcs.md（# 第十章 计算书及相关施工图纸）", s_strip)
            # 2) Fake '[已附]' on unattached external blueprints/Gantt/PDFs
            if "— [已附]" in s_strip and any(k in s_strip for k in ("蓝图", "横道图", "技术联系单", "总平面布置图")):
                add_finding(findings, "RL-FAB-ATTACH", "HARD_FAIL", f.name, ln_no, "— [已附]", "Word单文件未物理嵌入外部PDF/DWG原件时严禁虚假标注“[已附]”，应标“[报审合卷附原件]”", s_strip)
            # 3) Lazy reference inside technical parameter tables
            if s_strip.startswith("|") and re.search(r"按《[^》]+》配置", s_strip):
                add_finding(findings, "RL-LAZY-PARAM", "HARD_FAIL", f.name, ln_no, "按《...》配置", "技术参数表单元格必须填入图纸具体参数值（如股数、孔径、锁定荷载），严禁偷懒写“按《XX图》配置”", s_strip)
            # 4) Vague unnumbered mandatory clause in Ch9
            if f.name.startswith("09") and s_strip.startswith("|") and "按现行版" in s_strip:
                add_finding(findings, "RL-MAND-VAGUE", "HARD_FAIL", f.name, ln_no, "按现行版...", "第9章强制性条文表必须填写精确黑体字强条条文号（如 3.0.5），严禁编造“按现行版X.X节”模糊非强条", s_strip)
            # 5) Unpaired '**' markdown bold markers after stripping comments
            if s_strip and s_strip.count("**") % 2 != 0:
                add_finding(findings, "RL-FMT-UNPAIRED-BOLD", "HARD_FAIL", f.name, ln_no, "**未闭合", "行内粗体标记 ** 未成对闭合（导出Word会残留星号）", s_strip)
            # 5b) Unclosed '〖批注' / '【批注' tag left in body text
            if "〖批注" in body_line or "【批注" in body_line or "〖" in body_line:
                add_finding(findings, "RL-CMT-UNCLOSED", "HARD_FAIL", f.name, ln_no, "〖批注未闭合〗", "存在漏写闭合右括号“〗”的溯源批注标记，会导致批注源码串入正文！", s_strip)
            # 5c) Residual template hint parentheticals, raw 5+ level '#####' headings, illegal acceptance organizer, or 'C15厚' formwork typo
            m_hint = TPL_HINT_RE.search(s_strip)
            if m_hint:
                add_finding(findings, "RL-TPL-HDR-HINT", "HARD_FAIL", f.name, ln_no, m_hint.group(0)[:40], "正文或标题中残留了母稿内部提示语（如“（蓝图含……时写）”“……时启用”或未替换槽位），必须彻底剥离！", s_strip)
            if re.match(r"^#{5,}\s+", s_strip):
                add_finding(findings, "RL-FMT-RAW-H5", "HARD_FAIL", f.name, ln_no, s_strip[:32], "存在五级及以上裸 Markdown 标题符号“##### ”（Word 仅支持 1～4 级 Heading，五级符号会原样印出露馅），请改为加粗段“**（1）……**”！", s_strip)
            if re.search(r"建设单位[^。；\n]{0,20}组织[^。；\n]{0,28}(?:危大|危险性较大|专项)[^。；\n]{0,18}验收", s_strip):
                add_finding(findings, "RL-ACCEPT-ORG-ILLEGAL", "HARD_FAIL", f.name, ln_no, s_strip[:48], "违反住建部令第37号第21条：危大工程完工验收必须由【施工总承包单位】组织相关单位验收，严禁写由建设单位组织！", s_strip)

        # 6) Duplicate H1 '# 第X章 ...' and duplicate Table Numbers ('表X.Y-Z') in the same chapter file
        h1_seen = set()
        tbl_no_seen = set()
        for idx_l, cl_ln in enumerate(clean_lines, 1):
            st = cl_ln.strip()
            if re.match(r"^#\s+\S+", st):
                if st in h1_seen:
                    add_finding(findings, "RL-FMT-DUP-H1", "HARD_FAIL", f.name, idx_l, st, "同一章节内出现重复的一级大标题", st)
                h1_seen.add(st)
            st_cap = re.sub(r"^[-*]\s+", "", st).strip("*").strip()
            m_tno = re.match(r"^(表\s*\d+(?:\.\d+)*-\d+)\s+\S+", st_cap)
            if m_tno and len(st_cap) < 85:
                tno_key = re.sub(r"\s+", "", m_tno.group(1))
                if tno_key in tbl_no_seen:
                    add_finding(findings, "RL-TBL-DUP-NO", "HARD_FAIL", f.name, idx_l, tno_key, f"同一章节内出现重复表号 {tno_key}，必须顺次编号！", st_cap)
                tbl_no_seen.add(tno_key)

        # 7) Table-level universal audits (ditto cells, required semantic columns, headcount sums, elevation diff, LEC scoring, Ch9 single-clause)
        REQUIRED_SEMANTIC_COLUMNS_BY_CAPTION = {
            "表1.1.2-2": [("名称", "项目"), ("单位",), ("工程量", "数量")],
            "表3.1-1": [("部位", "工序", "项目", "名称"), ("开始", "开工"), ("完成", "完工", "结束"), ("工期", "天数", "历时")],
            "表3.2-1": [("设备", "机械", "名称"), ("型号", "规格", "参数"), ("数量", "台数")],
            "表3.3-1": [("材料", "名称"), ("单位",), ("数量", "工程量")],
            "表1.8-5": [("工序", "部位", "作业", "活动", "危险源"), ("危险源", "风险", "因素"), ("等级",), ("措施",), ("责任",)],
            "表5.1.6-5": [("工序", "部位", "作业", "活动", "危险源"), ("危险源", "风险", "因素"), ("等级",), ("措施",), ("责任",)],
            "表6.1-1": [("岗位", "职务", "工种", "类别"), ("人数", "数量")],
            "表6.1-2": [("工种", "岗位", "班组", "职务"), ("人数", "数量")],
            "表6.2-1": [("工种", "岗位", "类别"), ("人数", "数量"), ("证", "资格")],
            "表8.3-1": [("职务", "岗位"), ("姓名", "负责人"), ("电话", "联系", "手机")],
        }
        file_tables = parse_clean_markdown_tables(clean_lines)
        tables_by_file[f.name] = file_tables
        for tbl_start, t_rows in file_tables:
            hdr = t_rows[0]
            # Check caption in preceding 4 non-empty lines for required semantic columns
            cap_key = None
            for back_ln in reversed(clean_lines[max(0, tbl_start - 5): tbl_start - 1]):
                bs = re.sub(r"^[-*]\s+", "", back_ln.strip()).strip("*").strip()
                m_ck = re.match(r"^(表\s*\d+(?:\.\d+)*-\d+)\b", bs)
                if m_ck:
                    cap_key = re.sub(r"\s+", "", m_ck.group(1))
                    break
            if cap_key in REQUIRED_SEMANTIC_COLUMNS_BY_CAPTION:
                req_groups = REQUIRED_SEMANTIC_COLUMNS_BY_CAPTION[cap_key]
                hdr_norm = [h.replace(" ", "") for h in hdr]
                missing_sem = []
                for grp in req_groups:
                    if not any(any(tok in hc for tok in grp) for hc in hdr_norm):
                        missing_sem.append("/".join(grp))
                if missing_sem:
                    add_finding(
                        findings,
                        "RL-TBL-SEMANTIC-COL-MISSING",
                        "HARD_FAIL",
                        f.name,
                        tbl_start,
                        f"{cap_key}: 缺 {'、'.join(missing_sem)}",
                        f"{cap_key} 缺少核心语义列：{'、'.join(missing_sem)}（允许同义表头措辞与附加列，但不得缺失关键业务字段）！",
                        " | ".join(hdr),
                    )
            # 7a) Zero '同上' ditto cell check across all tables
            for r_offset, row in enumerate(t_rows[1:], 1):
                for cell in row:
                    if cell.strip() == "同上":
                        add_finding(
                            findings,
                            "RL-TBL-DITTO",
                            "HARD_FAIL",
                            f.name,
                            tbl_start + r_offset,
                            "同上",
                            "正式工程报审表格单元格严禁填写“同上”偷懒占位，必须写明具体技术指标或检验频次！",
                            " | ".join(row),
                        )
                        break

            # 7b) Universal numeric sum check for '人数/配置人数/数量/配备数量' tables with '合计/总计' row + Ch6.2 note split check
            cnt_col = next((ci for ci, h in enumerate(hdr) if h in ("人数", "配置人数")), None)
            if cnt_col is not None and len(t_rows) >= 3:
                tot_row = next((r for r in t_rows[1:] if any(c in ("合计", "总计") for c in r[:2])), None)
                sub_rows = [r for r in t_rows[1:] if not any(c in ("合计", "总计") for c in r[:2])]
                if tot_row and cnt_col < len(tot_row) and tot_row[cnt_col].isdigit():
                    stated_tot = int(tot_row[cnt_col])
                    if sub_rows and all(cnt_col < len(r) and r[cnt_col].isdigit() for r in sub_rows):
                        actual_sum = sum(int(r[cnt_col]) for r in sub_rows)
                        if actual_sum != stated_tot:
                            add_finding(findings, "RL-TBL-HEADCOUNT-SUM", "HARD_FAIL", f.name, tbl_start, f"{actual_sum} != {stated_tot}", f"人员配置表分项人数之和（{actual_sum}）与合计行（{stated_tot}）算术不闭合！", " | ".join(tot_row))
                    tot_joined = " ".join(tot_row)
                    m_split = re.search(r"安全管理人员\s*(\d+)\s*名[、，,]\s*特种作业人员\s*(\d+)\s*名", tot_joined)
                    if m_split and (int(m_split.group(1)) + int(m_split.group(2)) != stated_tot):
                        add_finding(
                            findings,
                            "RL-TBL-HEADCOUNT-SUM",
                            "HARD_FAIL",
                            f.name,
                            tbl_start,
                            f"{m_split.group(1)}+{m_split.group(2)} != {stated_tot}",
                            f"表6.2-1合计行备注“安全管理人员{m_split.group(1)}名+特种作业人员{m_split.group(2)}名={int(m_split.group(1))+int(m_split.group(2))}名”与合计人数（{stated_tot}）自相矛盾！",
                            tot_joined[:120],
                        )

            # 7b-2) Ch3 表3.1-1 schedule start/end date vs calendar duration (d) arithmetic check (dynamic semantic column lookup)
            if cap_key == "表3.1-1":
                i_task = next((ci for ci, h in enumerate(hdr) if any(k in h for k in ("部位", "工序", "项目", "名称"))), None)
                i_st = next((ci for ci, h in enumerate(hdr) if any(k in h for k in ("开始", "开工"))), None)
                i_ed = next((ci for ci, h in enumerate(hdr) if any(k in h for k in ("完成", "完工", "结束"))), None)
                i_dur = next((ci for ci, h in enumerate(hdr) if any(k in h for k in ("工期", "天数", "历时"))), None)
                if i_task is not None and i_st is not None and i_ed is not None and i_dur is not None:
                    for r_offset, row in enumerate(t_rows[1:], 1):
                        if max(i_task, i_st, i_ed, i_dur) < len(row) and "合计" not in row[i_task] and "总工期" not in row[i_task]:
                            d1, d2 = parse_cn_date(row[i_st]), parse_cn_date(row[i_ed])
                            m_days = re.match(r"^(\d+)(?:\s*(?:d|天|日历天))?$", row[i_dur].strip(), flags=re.I)
                            if d1 and d2 and m_days:
                                span_d = (d2 - d1).days + 1
                                stated_d = int(m_days.group(1))
                                if abs(span_d - stated_d) > 2:
                                    add_finding(
                                        findings,
                                        "RL-CH3-DATE-CLOSURE",
                                        "HARD_FAIL",
                                        f.name,
                                        tbl_start + r_offset,
                                        f"{row[i_st]}~{row[i_ed]}={span_d}d != {stated_d}d",
                                        f"表3.1-1工序“{row[i_task]}”起止日期日历天数（{span_d}d）与工期列（{stated_d}d）算术不闭合！",
                                        " | ".join(row),
                                    )

            # 7b-3) Blasting parameter table powder-factor physics check (charge_kg / volume_m3 == powder_factor)
            vol_ci = next((ci for ci, h in enumerate(hdr) if any(k in h for k in ("爆破方量", "开挖方量", "每循环方量", "循环方量"))), None)
            adv_ci = next((ci for ci, h in enumerate(hdr) if any(k in h for k in ("循环进尺", "进尺")) and "日" not in h and "月" not in h), None)
            area_ci = next((ci for ci, h in enumerate(hdr) if any(k in h for k in ("开挖断面", "断面积", "开挖面积"))), None)
            chg_ci = next((ci for ci, h in enumerate(hdr) if any(k in h for k in ("总装药", "每循环装药", "循环药量", "单循环装药", "总药量")) and "单孔" not in h and "单响" not in h and "最大单段" not in h), None)
            pf_ci = next((ci for ci, h in enumerate(hdr) if "单耗" in h), None)
            if chg_ci is not None and (vol_ci is not None or (adv_ci is not None and area_ci is not None)):
                for r_offset, row in enumerate(t_rows[1:], 1):
                    if chg_ci >= len(row):
                        continue
                    v_val = None
                    if vol_ci is not None and vol_ci < len(row):
                        m_v = re.search(r"\d+(?:\.\d+)?", row[vol_ci])
                        if m_v:
                            v_val = float(m_v.group(0))
                    elif adv_ci is not None and area_ci is not None and max(adv_ci, area_ci) < len(row):
                        m_adv = re.search(r"\d+(?:\.\d+)?", row[adv_ci])
                        m_area = re.search(r"\d+(?:\.\d+)?", row[area_ci])
                        if m_adv and m_area:
                            v_val = round(float(m_adv.group(0)) * float(m_area.group(0)), 3)
                    m_q = re.search(r"\d+(?:\.\d+)?", row[chg_ci])
                    if v_val and v_val > 0 and m_q:
                        q_val = float(m_q.group(0))
                        calc_pf = round(q_val / v_val, 3)
                        if pf_ci is not None and pf_ci < len(row):
                            m_pf = re.search(r"\d+(?:\.\d+)?", row[pf_ci])
                            if m_pf:
                                st_pf = float(m_pf.group(0))
                                if st_pf > 0 and abs(calc_pf - st_pf) / st_pf > 0.15:
                                    add_finding(
                                        findings,
                                        "RL-CH4-BLAST-POWDER-FACTOR",
                                        "HARD_FAIL",
                                        f.name,
                                        tbl_start + r_offset,
                                        f"{q_val}/{v_val}={calc_pf} != {st_pf}",
                                        f"钻爆参数表行“{row[0]}”总装药量（{q_val}kg）÷ 爆破方量（{v_val}m³）= {calc_pf}kg/m³，与所填炸药单耗（{st_pf}kg/m³）严重不符（疑似将长进尺装药量错套到短进尺行）！",
                                        " | ".join(row),
                                    )
                        elif calc_pf > 2.65:
                            add_finding(
                                findings,
                                "RL-CH4-BLAST-POWDER-FACTOR",
                                "HARD_FAIL",
                                f.name,
                                tbl_start + r_offset,
                                f"单耗={calc_pf}kg/m³",
                                f"钻爆参数表行“{row[0]}”折算炸药单耗高达 {calc_pf}kg/m³（远超常规 0.5～2.2kg/m³），请核查进尺与总装药量是否错位！",
                                " | ".join(row),
                            )

            # 7c) Elevation range difference vs layer height check (e.g. EL.1766.45~EL.1758.70 -> 7.75 != 7.76)
            el_col = next((ci for ci, h in enumerate(hdr) if "高程" in h), None)
            ht_col = next((ci for ci, h in enumerate(hdr) if "层高" in h), None)
            if el_col is not None and ht_col is not None:
                for r_offset, row in enumerate(t_rows[1:], 1):
                    if el_col < len(row) and ht_col < len(row):
                        nums = re.findall(r"\d+(?:\.\d+)?", row[el_col])
                        m_ht = re.match(r"^(\d+(?:\.\d+)?)(?:\s*m)?$", row[ht_col].strip())
                        if len(nums) == 2 and m_ht:
                            diff = round(abs(float(nums[0]) - float(nums[1])), 3)
                            stated = float(m_ht.group(1))
                            if abs(diff - stated) > 0.02:
                                add_finding(
                                    findings,
                                    "RL-CH4-ELEV-DIFF",
                                    "HARD_FAIL",
                                    f.name,
                                    tbl_start + r_offset,
                                    f"|{nums[0]}-{nums[1]}|={diff} != {stated}",
                                    f"分层表起止高程差（{diff}m）与所填层高（{stated}m）算术不闭合！",
                                    " | ".join(row),
                                )

            # 7d) Ch1 (1.8) & Ch5 11-column LEC table product & Kinney interval check
            if (f.name.startswith("01") or f.name.startswith("05")) and "风险等级" in hdr and "D" in hdr and "L" in hdr and "E" in hdr and "C" in hdr:
                iL, iE, iC, iD, iG = hdr.index("L"), hdr.index("E"), hdr.index("C"), hdr.index("D"), hdr.index("风险等级")
                for r_offset, row in enumerate(t_rows[1:], 1):
                    if max(iL, iE, iC, iD, iG) >= len(row):
                        continue
                    try:
                        vL, vE, vC, vD = float(row[iL]), float(row[iE]), float(row[iC]), float(row[iD])
                    except ValueError:
                        add_finding(findings, "RL-CH5-LEC-CALC", "HARD_FAIL", f.name, tbl_start + r_offset, f"L/E/C/D={row[iL]}/{row[iE]}/{row[iC]}/{row[iD]}", "LEC风险评估表每一行必须给出具体的 L、E、C、D 定量打分数值，严禁缺省！", " | ".join(row))
                        continue
                    if abs(vL * vE * vC - vD) > 0.25:
                        add_finding(findings, "RL-CH5-LEC-CALC", "HARD_FAIL", f.name, tbl_start + r_offset, f"{vL}*{vE}*{vC}={round(vL*vE*vC,2)} != {vD}", "LEC风险评估表 D 值不等于 L×E×C 乘积！", " | ".join(row))
                    g_txt = row[iG]
                    bad_grade = (
                        (("极度" in g_txt or "特别重大" in g_txt or "重大" in g_txt or "一级" in g_txt) and vD < 320)
                        or (("高度" in g_txt or "较大" in g_txt or "二级" in g_txt) and not (160 <= vD < 320))
                        or (("显著" in g_txt or "明显" in g_txt or "三级" in g_txt) and not (70 <= vD < 160))
                        or (("一般" in g_txt or "需要注意" in g_txt or "四级" in g_txt) and not (20 <= vD < 70))
                        or (("稍有" in g_txt or "低" in g_txt or "轻微" in g_txt or "五级" in g_txt) and vD >= 20)
                    )
                    if bad_grade:
                        add_finding(findings, "RL-CH5-LEC-RANGE", "HARD_FAIL", f.name, tbl_start + r_offset, f"D={vD} vs {g_txt}", "LEC风险评估表 D 值与风险等级区间不匹配（稍有<20、一般/需要注意20~70、显著/明显70~160、高度/较大160~320、极度/重大≥320）！", " | ".join(row))
                    if vD >= 160.0:
                        add_finding(
                            findings,
                            "RL-CH5-LEC-STOPWORK-SCORE",
                            "HARD_FAIL",
                            f.name,
                            tbl_start + r_offset,
                            f"D={vD:g} >= 160（{g_txt}）",
                            "LEC 控后风险分值 D≥160 属于“高度/极度危险，需立即停工整改”区间，直接报审会被专家退件！应按落实数码电子雷管、机械通风与专项防控后的剩余风险取值（L 取低档，确保 D<160）。",
                            " | ".join(row),
                        )

            # 7e) Ch9 mandatory clause table: forbid bundling multiple clause numbers in one row
            if f.name.startswith("09") and "条文号" in hdr:
                ic = hdr.index("条文号")
                for r_offset, row in enumerate(t_rows[1:], 1):
                    if ic < len(row):
                        c_no = row[ic].strip()
                        if any(sep in c_no for sep in ("/", "、", "～", "~", "，", ",")):
                            add_finding(
                                findings,
                                "RL-CH9-BUNDLED",
                                "HARD_FAIL",
                                f.name,
                                tbl_start + r_offset,
                                c_no,
                                "第9章强制性条文表必须执行“一条强条独立一行”，严禁将多个条文号打包塞入同一行！",
                                " | ".join(row),
                            )

        clean_by_file[f.name] = "\n".join(clean_lines)

    # Cross-chapter & per-chapter completeness checks
    ch1_txt = next((v for k, v in clean_by_file.items() if k.startswith("01")), "")
    ch2_exists = any(k.startswith("02") for k in clean_by_file)
    ch3_txt = next((v for k, v in clean_by_file.items() if k.startswith("03")), "")
    ch4_txt = next((v for k, v in clean_by_file.items() if k.startswith("04")), "")
    ch5_txt = next((v for k, v in clean_by_file.items() if k.startswith("05")), "")
    ch7_txt = next((v for k, v in clean_by_file.items() if k.startswith("07")), "")
    ch8_txt = next((v for k, v in clean_by_file.items() if k.startswith("08")), "")
    ch9_txt = next((v for k, v in clean_by_file.items() if k.startswith("09")), "")
    ch10_txt = next((v for k, v in clean_by_file.items() if k.startswith("10")), "")
    calc_txt_all = ch10_txt or ch9_txt
    calc_fname_lbl = "10-drawings-calcs.md" if ch10_txt else "09-mandatory.md"

    if ch1_txt and not re.search(r"^##\s*1\.7\b", ch1_txt, flags=re.M):
        add_finding(findings, "RL-CH1-1.7", "HARD_FAIL", "01-overview.md", 1, "缺1.7节", "第1章缺少“1.7 施工重难点分析及应对措施”必备章节", "01-overview.md")

    # Ch1 meteorology prose vs meteorological table annual column self-consistency check
    if ch1_txt:
        ch1_fname = next((k for k in clean_by_file if k.startswith("01")), "01-overview.md")
        m_temp_prose = re.search(r"多年平均气温[为约]?\s*(-?\d+(?:\.\d+)?)\s*℃", ch1_txt)
        for tbl_start, t_rows in tables_by_file.get(ch1_fname, []):
            for r_off, row in enumerate(t_rows[1:], 1):
                if row and "多年平均气温" in row[0] and m_temp_prose:
                    nums = [float(x) for c in row[1:] for x in re.findall(r"-?\d+(?:\.\d+)?", c)]
                    if len(nums) >= 12:
                        annual_tbl = nums[-1]
                        prose_val = float(m_temp_prose.group(1))
                        if abs(prose_val - annual_tbl) >= 0.1:
                            add_finding(
                                findings,
                                "RL-CH1-METEO-CONFLICT",
                                "HARD_FAIL",
                                ch1_fname,
                                tbl_start + r_off,
                                f"正文{prose_val}℃ vs 表年值{annual_tbl}℃",
                                "1.2.3节正文叙述的多年平均气温与气象特征表“全年/年值”列互相矛盾（混用了两个不同统计年份文件）！",
                                " | ".join(row[:5]) + " ... " + row[-1],
                            )

    if ch3_txt:
        m_mat = re.search(r"##\s*3\.3[\s\S]*?(?=##\s*3\.4|\Z)", ch3_txt)
        if m_mat and any(bad in m_mat.group(0) for bad in ("| 1 | 石方洞挖", "| 石方洞挖 |", "| 土石方开挖 |")):
            add_finding(findings, "RL-CH3-MAT-EXCAV", "HARD_FAIL", "03-construction-plan.md", 1, "石方洞挖列入材料表", "表3.3-1 施工材料计划表严禁将“石方洞挖/土石方开挖”工程量当成材料列入", "3.3 施工材料计划")

    # Cross-chapter craft -> acceptance table check (zero hardcoded section number like 7.1.3)
    if ch4_txt and ch7_txt and "预应力锚索" in ch4_txt:
        m_7_cable = re.search(r"^#{2,4}\s+[^\n]*预应力锚索[\s\S]*?(?=^#{2,4}\s|\Z)", ch7_txt, flags=re.M)
        if not m_7_cable or ("|" not in m_7_cable.group(0)):
            add_finding(findings, "RL-CH7-CABLE-TBL", "HARD_FAIL", "07-acceptance.md", 1, "缺预应力锚索验收表", "第4章含预应力锚索核心工序，但第7章缺少对应的《预应力锚索质量检验验收表》！", "07-acceptance.md")

    # Ch8 internal checks (hospital slot sanity only)
    if ch8_txt:
        for m_hosp in re.finditer(r"^\s*-\s*[^：\n]*(?:医疗机构|救治医院)：([^\n]+)$", ch8_txt, flags=re.M):
            h_val = m_hosp.group(1).strip()
            if any(b in h_val for b in ("应急管理局", "公安局", "派出所", "人民政府")) and not any(g in h_val for g in ("医院", "卫生院", "急救中心", "医务室", "诊所", "保健院")):
                add_finding(findings, "RL-CH8-HOSP-TYPE", "HARD_FAIL", "08-emergency.md", 1, h_val[:40], "第8.7节定点救治医院槽位误填了非医疗政府/公安机构（无医院信息时应填正式待核说明）", m_hosp.group(0))

    # Legacy 7-column inline LEC score vs risk grade consistency check
    if ch5_txt:
        for ln_no, ln in enumerate(ch5_txt.splitlines(), 1):
            if ln.strip().startswith("|"):
                m_lec = re.search(r"(重大|较大|一般|一级|二级|三级)[^|]*?(?:LEC\s*分值|D\s*[=＝:：])\s*(\d+(?:\.\d+)?)", ln, flags=re.I)
                if m_lec:
                    lvl_kw, d_num = m_lec.group(1), float(m_lec.group(2))
                    bad_lec = (
                        (lvl_kw in ("重大", "一级") and d_num <= 320)
                        or (lvl_kw in ("较大", "二级") and not (160 < d_num <= 320))
                        or (lvl_kw in ("一般", "三级") and not (70 < d_num <= 160))
                    )
                    if bad_lec:
                        add_finding(findings, "RL-CH5-LEC-RANGE", "HARD_FAIL", "05-guarantee.md", ln_no, m_lec.group(0), "表5.1.6-5中的LEC分值与表5.1.6-4风险等级D值区间自相矛盾", ln.strip())
                    if d_num >= 160.0:
                        add_finding(
                            findings,
                            "RL-CH5-LEC-STOPWORK-SCORE",
                            "HARD_FAIL",
                            "05-guarantee.md",
                            ln_no,
                            f"D={d_num:g} >= 160",
                            "LEC 控后风险分值 D≥160 属于“高度/极度危险，需立即停工整改”，报审会被专家退件！请按落实防控措施后的剩余风险取值（确保 D<160）。",
                            ln.strip(),
                        )

    # Ch9 dangling Chapter 2 reference check when 02-basis.md is absent
    if ch9_txt and not ch2_exists and "第2章" in ch9_txt:
        add_finding(findings, "RL-CH9-DANGLING-CH2", "HARD_FAIL", "09-mandatory.md", 1, "第2章（悬空引用）", "当前合册未包含第2章文件，但第9章正文出现了“第2章”悬空引用！", "09-mandatory.md")

    # Ch1 single-duty pump flow vs working pump total flow check
    if ch1_txt:
        m_pump = re.search(r"Q\s*=\s*(\d+(?:\.\d+)?)\s*m³/h[^。]*?一用一备[\s\S]{0,120}?工作泵总排量\s*(\d+(?:\.\d+)?)\s*m³/h", ch1_txt)
        if m_pump and abs(float(m_pump.group(1)) - float(m_pump.group(2))) > 0.5:
            add_finding(findings, "RL-CH1-PUMP-FLOW", "HARD_FAIL", "01-overview.md", 1, f"一用一备Q={m_pump.group(1)} vs 总排量{m_pump.group(2)}", "1.5.7节主排水泵采用“一用一备”时，单台工作泵排量必须等于工作泵总排量，严禁前后数字打架！", m_pump.group(0)[:100])

    # Cross-chapter pouring/placing concrete temperature contradiction check (Ch1 vs Ch4)
    if ch1_txt and ch4_txt:
        m_t1 = re.search(r"(?:浇筑温度|入仓温度)不大于\s*(\d+(?:\.\d+)?)\s*℃", ch1_txt)
        m_t4 = re.search(r"(?:浇筑|入仓)温度不大于\s*(\d+(?:\.\d+)?)\s*℃", ch4_txt)
        if m_t1 and m_t4 and abs(float(m_t1.group(1)) - float(m_t4.group(1))) >= 1.0:
            add_finding(
                findings,
                "RL-CONSIST-TEMP",
                "HARD_FAIL",
                "01-overview.md / 04-process.md",
                1,
                f"第1章≤{m_t1.group(1)}℃ vs 第4章≤{m_t4.group(1)}℃",
                "第1章与第4章混凝土最高浇筑/入仓温度控制标准前后自相矛盾！必须统一按设计施工技术要求数值填写！",
                f"Ch1={m_t1.group(0)} vs Ch4={m_t4.group(0)}",
            )

    # 8) Surface project cross-domain tunnel terminology blacklist check
    is_surface_proj, surface_has_blast = detect_is_surface_project(ch_dir, clean_by_file)
    if is_surface_proj:
        for fname_k, ftxt_v in clean_by_file.items():
            for lno_k, ln_v in enumerate(ftxt_v.splitlines(), 1):
                for bad_ug in SURFACE_TUNNEL_BLACKLIST:
                    if bad_ug in ln_v:
                        add_finding(
                            findings,
                            "RL-ENV-SURFACE-TUNNEL-BLEED",
                            "HARD_FAIL",
                            fname_k,
                            lno_k,
                            bad_ug,
                            f"地表露天工程方案中串入了地下隧洞专属术语“{bad_ug}”，必须清除！",
                            ln_v.strip(),
                        )
                if not surface_has_blast and "盲炮" in ln_v:
                    add_finding(
                        findings,
                        "RL-ENV-SURFACE-TUNNEL-BLEED",
                        "HARD_FAIL",
                        fname_k,
                        lno_k,
                        "盲炮",
                        "非爆破地表工程方案中混入了“盲炮”涉爆表述！",
                        ln_v.strip(),
                    )

    # 9) Ch4 physical construction topology order check (forbid cladding/roofing before primary steel frame / crane hoisting)
    if ch4_txt:
        h2_titles = []
        for idx_h, ln in enumerate(ch4_txt.splitlines(), 1):
            m_h2 = re.match(r"^##\s+4\.\d+\s+(.+)$", ln.strip())
            if m_h2:
                h2_titles.append((idx_h, m_h2.group(1)))
        cladding_ln = next((lno for lno, t in h2_titles if any(k in t for k in ("彩钢", "压型钢板", "压型金属板", "屋面板", "围护板"))), None)
        primary_frame_lns = [lno for lno, t in h2_titles if any(k in t for k in ("门式刚架", "钢结构及设备起重吊装", "钢柱", "刚架"))]
        if cladding_ln is not None and primary_frame_lns and cladding_ln < max(primary_frame_lns):
            add_finding(
                findings,
                "RL-CH4-TOPO-ORDER",
                "HARD_FAIL",
                "04-process.md",
                cladding_ln,
                "先写压型彩钢板、后写刚架/吊装",
                "第4章施工工序顺序倒置：屋面/墙面压型彩钢板围护章节排在了主体门式刚架安装与起重吊装之前！必须按“基础→主体刚架拼装与吊装→次结构→围护彩钢板→防雷涂装”顺序编排！",
                " | ".join(t for _, t in h2_titles),
            )

    # 10) Ch6 prose vs 表6.2-1 arithmetic closure + Cross-chapter special trade completeness (架子工 / 起重司索 / 涉爆人员)
    ch6_fname = next((k for k in clean_by_file if k.startswith("06")), "")
    ch6_txt = clean_by_file.get(ch6_fname, "")
    if ch6_txt:
        m_c6 = re.search(r"专职安全生产管理人员\s*(\d+)\s*名[、，,]\s*特种作业人员\s*(\d+)\s*名[（(][^）)\n]*?合计\s*(\d+)\s*名[）)]", ch6_txt)
        tbl_621_tot = None
        spec_trade_blob = ""
        for _ts, t_rows in tables_by_file.get(ch6_fname, []):
            if t_rows[0] and "岗位/特种工种类别" in t_rows[0]:
                for r in t_rows[1:]:
                    if len(r) >= 3:
                        if "合计" in r[1] and r[2].isdigit():
                            tbl_621_tot = int(r[2])
                        elif not r[2].isdigit() or int(r[2]) > 0:
                            spec_trade_blob += " " + r[1]
        if m_c6:
            n_saf, n_spc, n_sum = int(m_c6.group(1)), int(m_c6.group(2)), int(m_c6.group(3))
            if n_saf + n_spc != n_sum:
                add_finding(findings, "RL-CH6-CERT-CLOSURE", "HARD_FAIL", ch6_fname, 1, f"{n_saf}+{n_spc}!={n_sum}", "6.2节正文专职安全管理人员与特种作业人员相加不等于正文所写合计人数！", m_c6.group(0))
            if tbl_621_tot is not None and n_sum != tbl_621_tot:
                add_finding(findings, "RL-CH6-CERT-CLOSURE", "HARD_FAIL", ch6_fname, 1, f"正文合计{n_sum} != 表6.2-1合计{tbl_621_tot}", f"6.2节正文持证人员合计（{n_sum}名）与表6.2-1合计行（{tbl_621_tot}名）前后打架！", m_c6.group(0))

        # Cross-chapter active craft -> mandatory certified special trade check
        scaf_active = bool(re.search(r"^#{2,4}\s+.*(?:脚手架|盘扣|高支模)", ch4_txt + "\n" + ch5_txt, flags=re.M))
        if scaf_active and "架子工" not in spec_trade_blob:
            add_finding(findings, "RL-XREF-SPECIAL-TRADE", "HARD_FAIL", ch6_fname, 1, "缺建筑架子工", "第4/5章包含脚手架/支撑架搭拆专节，但第6章表6.2-1特种作业人员配置表中未配置持证“架子工”（人数>0）！", "表6.2-1")
        hoist_active = bool(re.search(r"^#{2,4}\s+.*(?:起重吊装|汽车起重机)", ch4_txt, flags=re.M))
        if hoist_active and not any(k in spec_trade_blob for k in ("起重", "司索", "信号")):
            add_finding(findings, "RL-XREF-SPECIAL-TRADE", "HARD_FAIL", ch6_fname, 1, "缺起重司机/信号司索工", "第4章包含起重吊装专节，但第6章表6.2-1未配置持证起重机司机及信号司索工！", "表6.2-1")
        blast_active = bool(re.search(r"^#{2,4}\s+.*(?:钻爆设计|爆破参数|装药)", ch4_txt, flags=re.M))
        if blast_active and "爆破" not in spec_trade_blob:
            add_finding(findings, "RL-XREF-SPECIAL-TRADE", "HARD_FAIL", ch6_fname, 1, "缺涉爆持证人员", "第4章包含钻爆开挖专节，但第6章表6.2-1未配置持《爆破作业人员许可证》的涉爆人员！", "表6.2-1")

    # 11) Ch1 ventilation duct clearance vs tunnel width, rural/external power feed overload, & crashed calc-script check
    calc_err_p = ch_dir.parent / "calcs_err.txt"
    calc_rec_p = ch_dir.parent / "calcs_receipt.json"
    if calc_err_p.is_file() and calc_err_p.stat().st_size > 0 and ((not calc_rec_p.is_file()) or (calc_err_p.stat().st_mtime > calc_rec_p.stat().st_mtime)):
        add_finding(
            findings,
            "RL-CALC-CRASH",
            "HARD_FAIL",
            "calcs_err.txt",
            1,
            "verify_plan_calcs.py 未通过",
            "检测到确定性物理计算校核存在未解决的报错记录 calcs_err.txt 且无更新的合格 calcs_receipt.json，严禁绕开物理校核脚本手编风水电参数！",
            calc_err_p.read_text(encoding="utf-8", errors="ignore").splitlines()[-1][:120],
        )
    if ch1_txt:
        # 11a) Small-section tunnel oversized duct check
        m_vent_sec = re.search(r"###\s*1\.5\.6\s*施工通风[\s\S]*?(?=###\s*1\.5\.|##\s*1\.6|\Z)", ch1_txt)
        if m_vent_sec:
            vtxt = m_vent_sec.group(0)
            m_duct = re.search(r"[φΦ]\s*(1[6-9]\d\d|2\d\d\d)\s*mm\s*(?:阻燃|柔性|正压|送风)?风[筒管]|风[筒管](?:直径)?[为采用\s]*[φΦ]?\s*(1[6-9]\d\d|2\d\d\d)\s*mm", vtxt)
            # Check if primary tunnel/adit in 1.1.2 has width <= 5.5m (and max span < 15m so large caverns aren't misclassified)
            m_112 = re.search(r"###\s*1\.1\.2[\s\S]*?(?=##\s*1\.2|\Z)", ch1_txt)
            s112 = m_112.group(0) if m_112 else ""
            spans_found = [float(m.group(1)) for m in re.finditer(r"(?:断面(?:尺寸)?|净断面(?:尺寸)?|开挖(?:断面)?尺寸)[为：:\s]*(\d+(?:\.\d+)?)\s*m?\s*[×xX]\s*(\d+(?:\.\d+)?)\s*m", s112)]
            is_small_tunnel = bool(spans_found) and min(spans_found) <= 5.5 and max(spans_found) < 15.0
            if m_duct and is_small_tunnel:
                d_mm = m_duct.group(1) or m_duct.group(2)
                add_finding(
                    findings,
                    "RL-CH1-VENT-CLEARANCE",
                    "HARD_FAIL",
                    "01-overview.md",
                    1,
                    f"洞宽{min(spans_found)}m 配 φ{d_mm}mm 风筒",
                    f"1.5.6节风筒净空严重干涉：本隧洞主通风洞段断面宽度仅 {min(spans_found)}m，却配置了直径 φ{d_mm}mm 的巨型风筒（占据35%～48%洞宽导致出渣车与台车无法通行）！中小断面隧洞风筒直径应≤0.30×洞宽（常规φ800～φ1200mm）！",
                    vtxt[:130],
                )
        # 11b) External / rural grid power supply capacity overload check
        m_pow_sec = re.search(r"###\s*1\.5\.\d+\s*施工供电[\s\S]*?(?=###\s*1\.5\.|##\s*1\.6|\Z)", ch1_txt)
        if m_pow_sec:
            ptxt = m_pow_sec.group(0)
            m_feed = re.search(r"(?:农网|外电)[^。\n]{0,45}?供电容量\s*\$?(\d{2,5}(?:\.\d+)?)\$?\s*kVA|(?:农网电源|外电电源)[^。\n]{0,25}?\$?(\d{2,5}(?:\.\d+)?)\$?\s*kVA", ptxt)
            m_req = re.search(
                r"(?:(?:需求|计算)变压器容量|变压器(?:计算|需求)容量)\s*[=＝约为:：]?\s*\$?(\d{3,5}(?:\.\d+)?)\$?\s*(?:\\text\{\s*)?kVA"
                r"|(?:P\s*_?\s*\{?(?:\\text\{)?变\}?\}?|总视在功率|计算视在功率|计算容量)[^=＝。\n]{0,25}[=＝]\s*[^。\n]{0,55}?\$?(\d{3,5}(?:\.\d+)?)\$?\s*(?:\\text\{\s*)?kVA",
                ptxt,
            )
            if m_feed and m_req:
                feed_kva = float(m_feed.group(1) or m_feed.group(2))
                req_kva = float(m_req.group(1) or m_req.group(2))
                if req_kva > feed_kva and not re.search(rf"一期[^。；\n]{{0,45}}[≤＜<]\s*{int(feed_kva)}\s*kVA", ptxt):
                    add_finding(
                        findings,
                        "RL-CH1-POWER-OVERLOAD",
                        "HARD_FAIL",
                        "01-overview.md",
                        1,
                        f"需求{req_kva}kVA > 外电容量{feed_kva}kVA",
                        f"1.5节施工供电过载矛盾：正文写明外部/一期农网供电容量仅 {feed_kva:g}kVA，但核算变压器视在功率需求达 {req_kva:g}kVA（>{feed_kva:g}kVA）且未给出满足 ≤{feed_kva:g}kVA 的一期错峰实际运行负荷核算！",
                        m_req.group(0)[:120],
                    )

    # 12) Universal Expert Review Check: Monitoring section must include warning threshold + stop-work/evacuation response
    if ch4_txt:
        m_mon = re.search(r"^##\s+4\.\d+\s+.*(?:安全监测|监控量测)[\s\S]*?(?=^##\s+4\.|\Z)", ch4_txt, flags=re.M)
        if m_mon:
            mbody = m_mon.group(0)
            has_thresh = any(k in mbody for k in ("预警", "报警", "阈值", "控制值", "速率"))
            has_resp = any(k in mbody for k in ("停工", "撤离", "暂停", "加固", "会商"))
            if not (has_thresh and has_resp):
                add_finding(
                    findings,
                    "RL-MON-NO-THRESHOLD",
                    "HARD_FAIL",
                    "04-process.md",
                    1,
                    "监测缺预警阈值或停工撤离响应",
                    "第4章安全监测专节未形成闭环：必须同时明确监测预警/控制阈值及数据超限异常后的立即停工、人员撤离与会商加固处置流程！",
                    mbody[:120],
                )

    # 13) Universal Expert Review Check: Dangling internal table reference ('详见表X.Y-Z' where chapter X exists but table doesn't)
    present_ch_nums = set()
    all_defined_tables = set()
    for fname_k, ftxt_v in clean_by_file.items():
        m_cn = re.match(r"^0?(\d+)-", fname_k)
        if m_cn:
            present_ch_nums.add(m_cn.group(1))
        for m_tb_def in re.finditer(r"(?:^\s*(?:\*\*|-\s*)?表\s*(\d+(?:\.\d+)*-\d+)\b)", ftxt_v, flags=re.M):
            all_defined_tables.add(m_tb_def.group(1))
    for fname_k, ftxt_v in clean_by_file.items():
        for lno_k, ln_v in enumerate(ftxt_v.splitlines(), 1):
            if re.match(r"^\s*(?:\*\*|-\s*)?表\s*\d+", ln_v):
                continue
            for m_ref in re.finditer(r"(?:详见|见本方案|见第\d+章)\s*表\s*(\d+(?:\.\d+)*-\d+)\b", ln_v):
                ref_tb = m_ref.group(1)
                target_ch = ref_tb.split(".", 1)[0]
                if target_ch in present_ch_nums and ref_tb not in all_defined_tables:
                    add_finding(
                        findings,
                        "RL-XREF-DANGLING",
                        "HARD_FAIL",
                        fname_k,
                        lno_k,
                        f"表{ref_tb}（悬空引用）",
                        f"正文引用了“表{ref_tb}”，但第{target_ch}章中并不存在该表号（疑似表号错配或漏表）！",
                        ln_v.strip(),
                    )

    # 14) Causal-chain structured craft metadata (zero legacy ch5_9_slots.json / ch4_slots.json)
    c4_meta = {}
    c4_meta_p = ch_dir.parent / "ch4_craft_decision.json"
    if c4_meta_p.is_file():
        with contextlib.suppress(Exception):
            c4_meta = json.loads(c4_meta_p.read_text(encoding="utf-8"))
    c3_meta = {}
    c3_meta_p = ch_dir.parent / "ch3_resource_plan.json"
    if c3_meta_p.is_file():
        with contextlib.suppress(Exception):
            c3_meta = json.loads(c3_meta_p.read_text(encoding="utf-8"))
    all_joined = "\n".join(clean_by_file.values())

    # 14c) Backup generator anti-backfeed interlock check
    if "柴油发电机" in all_joined and not any(k in all_joined for k in ("防反送电", "闭锁", "互锁", "严禁并列运行")):
        add_finding(findings, "RL-POWER-ANTI-BACKFEED", "HARD_FAIL", "all", 1, "缺防反送电闭锁", "启用备用柴油发电机组但未写明机械/电气双重防反送电闭锁互锁措施！", "柴油发电机")

    # 14d) Stub calc book check in Ch10 (or legacy Ch9)
    calc_host = clean_by_file.get("10-drawings-calcs.md", "") or clean_by_file.get("09-drawings-calcs.md", "") or ch9_txt
    if calc_host and ("专项工程计算书" in calc_host or "计算书" in calc_host):
        m_cs = re.search(r"##\s*(?:9|10)\.\d+\s*[^\n]*计算书[\s\S]*?(?=\n##\s|\n#\s|\Z)", calc_host)
        if m_cs:
            cbody = m_cs.group(0)
            if "详见附件" in cbody and not any(sym in cbody for sym in ("=", "＝", "kVA", "kPa", "Pa", "MPa", "kN")):
                add_finding(findings, "RL-CH9-STUB-CALC", "HARD_FAIL", calc_fname_lbl, 1, "计算书仅写详见附件", "计算书专节无公式与代入数值验算，仅写“详见附件”甩锅！", cbody[:120])

    # 15) Trajectory-grounded integrity gates (anti-unread claim, Ch4 order, surface dam bleed, weld-toe & orientation)
    # 15a) RL-UNREAD-BASIS-CLAIM: cross-check 02-basis.md 2.2.5 against ingest/read_manifest.json
    manifest_p = ch_dir.parent / "ingest" / "read_manifest.json"
    ch2_raw = clean_by_file.get("02-basis.md", "")
    if manifest_p.is_file() and ch2_raw:
        try:
            rm_data = json.loads(manifest_p.read_text(encoding="utf-8"))
            rm_files = rm_data.get("files") or []
            rm_by_base = {str(x.get("basename") or ""): x for x in rm_files if x.get("basename")}
            m_225 = re.search(r"###\s*2\.2\.\d+[^\n]*(?:设计文件|技术要求|施工图纸)[\s\S]*?(?=###\s*2\.2\.|##\s*2\.3|\Z)", ch2_raw) or re.search(r"###\s*2\.2\.5[\s\S]*?(?=##\s*2\.3|\Z)", ch2_raw)
            s_225 = m_225.group(0) if m_225 else ""
            for ln_i, ln_s in enumerate(s_225.splitlines(), 1):
                if not any(k in ln_s for k in ("已读取", "已提取", "已核读")):
                    continue
                for mb in re.finditer(r"《([^》]+\.(?:dwg|dxf|pdf|docx|doc|xlsx|xls))》", ln_s, flags=re.I):
                    bn = pathlib.Path(mb.group(1).strip()).name
                    rec = rm_by_base.get(bn)
                    if rec and not rec.get("actually_extracted") and not rec.get("paired_cad_extracted"):
                        add_finding(
                            findings,
                            "RL-UNREAD-BASIS-CLAIM",
                            "HARD_FAIL",
                            "02-basis.md",
                            ln_i,
                            bn,
                            f"《{bn}》在 read_manifest.json 中尚未实际提取正文（status={rec.get('status')}，needs_vlm={rec.get('needs_vlm')}），但编制依据表宣称“已读取”！请先读取/OCR 提取或诚实标注“未附可读正文/待核”。",
                            ln_s.strip()[:120],
                        )
        except Exception:
            pass

    # 15b) RL-CH4-ORDER-INVERSION: enforce physical construction sequence in Ch4 H2 headings
    if ch4_txt:
        h2_list = []
        for lno_4, ln_4 in enumerate(ch4_txt.splitlines(), 1):
            mh = re.match(r"^##\s+4\.(\d+)\s+(.+)$", ln_4.strip())
            if mh:
                h2_list.append((int(mh.group(1)), lno_4, mh.group(2).strip()))
        survey_secs = [x for x in h2_list if any(k in x[2] for k in ("测量放线", "轴网实标核查", "控制网放样"))]
        found_secs = [x for x in h2_list if any(k in x[2] for k in ("基槽开挖", "独立基础", "柱下基础", "基础短柱"))]
        erect_secs = [x for x in h2_list if any(k in x[2] for k in ("钢柱", "桁架", "主体混凝土浇筑", "一期主体混凝土", "屋面", "彩钢瓦", "起重吊装"))]
        if survey_secs and erect_secs and min(x[0] for x in survey_secs) > min(x[0] for x in erect_secs):
            s_bad = min(survey_secs, key=lambda x: x[0])
            e_first = min(erect_secs, key=lambda x: x[0])
            add_finding(
                findings,
                "RL-CH4-ORDER-INVERSION",
                "HARD_FAIL",
                "04-process.md",
                s_bad[1],
                f"4.{s_bad[0]} {s_bad[2]} 排在 4.{e_first[0]} {e_first[2]} 之后",
                "第4章施工工艺顺序严重倒挂：测量放线/轴网核查必须排在基础开挖、主体混凝土及钢柱吊装之前！",
                f"4.{s_bad[0]} vs 4.{e_first[0]}",
            )
        if found_secs and is_surface_proj:
            steel_secs = [x for x in h2_list if any(k in x[2] for k in ("钢柱", "桁架", "屋面", "彩钢"))]
            if steel_secs and min(x[0] for x in found_secs) > min(x[0] for x in steel_secs):
                f_bad = min(found_secs, key=lambda x: x[0])
                st_first = min(steel_secs, key=lambda x: x[0])
                add_finding(
                    findings,
                    "RL-CH4-ORDER-INVERSION",
                    "HARD_FAIL",
                    "04-process.md",
                    f_bad[1],
                    f"4.{f_bad[0]} {f_bad[2]} 排在 4.{st_first[0]} {st_first[2]} 之后",
                    "第4章施工工艺顺序严重倒挂：独立基础/基槽开挖必须排在钢柱、桁架及彩钢板安装之前！",
                    f"4.{f_bad[0]} vs 4.{st_first[0]}",
                )
        # Water test / backfill / commissioning must follow foundation/slab/wall construction
        struct_secs = [x for x in h2_list if any(k in x[2] for k in ("筏板基础", "独立基础", "池壁", "底板混凝土"))]
        post_secs = [x for x in h2_list if any(k in x[2] for k in ("满水试验", "闭水试验", "土方回填", "墙背回填", "系统调试", "72h性能验收"))]
        if struct_secs and post_secs and min(x[0] for x in post_secs) < max(x[0] for x in struct_secs):
            p_bad = min(post_secs, key=lambda x: x[0])
            s_last = max(struct_secs, key=lambda x: x[0])
            add_finding(
                findings,
                "RL-CH4-ORDER-INVERSION",
                "HARD_FAIL",
                "04-process.md",
                p_bad[1],
                f"4.{p_bad[0]} {p_bad[2]} 排在 4.{s_last[0]} {s_last[2]} 之前",
                "第4章施工工艺顺序严重倒挂：满水试验/回填/调试必须排在筏板基础与池壁主体结构完成之后！",
                f"4.{p_bad[0]} vs 4.{s_last[0]}",
            )
        # Warn on duplicate Ch4 H2 craft topics (e.g. two scaffolding H2s or two concrete pouring H2s)
        for topic_lbl, topic_kws in (
            ("脚手架", ("脚手架",)),
            ("混凝土浇筑/入仓", ("入仓平仓", "主体混凝土浇筑")),
            ("独立基础", ("独立基础",)),
        ):
            hits_t = [x for x in h2_list if any(k in x[2] for k in topic_kws) and not any(ex in x[2] for ex in ("拆除", "拆模", "监控", "监测"))]
            if len(hits_t) >= 2:
                add_finding(
                    findings,
                    "RL-CH4-DUP-TOPIC",
                    "HARD_FAIL",
                    "04-process.md",
                    hits_t[1][1],
                    f"重复小节：{hits_t[0][0]}/{hits_t[1][0]} {topic_lbl}",
                    f"第4章出现重复的「{topic_lbl}」二级标题（4.{hits_t[0][0]} 与 4.{hits_t[1][0]}），请去重合并！",
                    f"4.{hits_t[0][0]} vs 4.{hits_t[1][0]}",
                )

    # 15b-2) RL-CH6-ZERO-SAFETY-OFFICER: never allow 0 full-time safety officers in Ch6.2
    ch6_clean = clean_by_file.get("06-management.md", "")
    if ch6_clean and re.search(r"专职安全生产管理人员\s*0\s*名|含专职安全管理人员\s*0\s*名", ch6_clean):
        add_finding(
            findings,
            "RL-CH6-ZERO-SAFETY-OFFICER",
            "HARD_FAIL",
            "06-management.md",
            1,
            "专职安全生产管理人员0名",
            "第6.2节专职安全生产管理人员配置为0名！危大工程必须配备持C证专职安全生产管理人员。",
            "专职安全生产管理人员0名",
        )

    # 15e) RL-UNVERIFIED-ORIENTATION: warn when no CAD has verified coordinates/north arrow
    cf_dir = ch_dir.parent / "ingest" / "cad_frames"
    ch1_clean = clean_by_file.get("01-overview.md", "")
    if cf_dir.is_dir() and ch1_clean:
        cf_files = list(cf_dir.glob("*.json"))
        if cf_files:
            any_verified = False
            for cfp in cf_files:
                try:
                    cobj = json.loads(cfp.read_text(encoding="utf-8"))
                    if (cobj.get("spatial_orientation") or {}).get("orientation_verified"):
                        any_verified = True
                        break
                except Exception:
                    pass
            if not any_verified:
                m_dir = re.search(r"(?:东侧|西侧|南侧|北侧)[^。\n]{0,30}(?:东侧|西侧|南侧|北侧)", ch1_clean)
                if m_dir:
                    add_finding(
                        findings,
                        "RL-UNVERIFIED-ORIENTATION",
                        "WARN",
                        "01-overview.md",
                        1,
                        m_dir.group(0)[:40],
                        "全部 CAD 均未检出大地坐标或指北针（orientation_verified=false），请核实第1章东西南北方位表述是否有文字版总平面图或现场勘察依据！",
                        m_dir.group(0)[:120],
                    )

    # 15f) RL-MORTAR-GRADE-CONFLICT: catch Ch1/Ch2/Ch3 vs Ch4/Ch5/Ch7 mortar bolt grade conflicts (e.g. M25 vs M30)
    def _extract_mortar_grades(txt_m: str) -> set[str]:
        found_g = set()
        for pat_m in (
            r"(?:砂浆锚杆|锚杆(?:注浆)?砂浆|锚杆水泥砂浆|系统锚杆)[^。\n；|]{0,35}?(M(?:20|25|30|35|40))",
            r"(M(?:20|25|30|35|40))\s*(?:水泥)?砂浆锚杆",
        ):
            for mg in re.findall(pat_m, txt_m or "", flags=re.I):
                found_g.add(mg.upper())
        return found_g

    g_front = _extract_mortar_grades(ch1_txt + "\n" + ch2_raw + "\n" + ch3_txt)
    g_back = _extract_mortar_grades(ch4_txt + "\n" + ch5_txt + "\n" + ch7_txt)
    if len(g_front) == 1 and g_back and not (g_front & g_back):
        add_finding(
            findings,
            "RL-MORTAR-GRADE-CONFLICT",
            "HARD_FAIL",
            "04-process.md",
            1,
            f"前3章{sorted(g_front)} vs 第4～7章{sorted(g_back)}",
            f"锚杆砂浆强度等级跨章冲突：第1～3章为 {sorted(g_front)}，但第4～7章写为 {sorted(g_back)}！必须以蓝图/技术联系单规定标号全书统一。",
            f"front={sorted(g_front)} back={sorted(g_back)}",
        )

    # 15g) RL-CALC-RECEIPT-CONFLICT: broken formula placeholders, Qs drift vs calcs_receipt.json, missing UG calcs
    for fn_c, txt_c in clean_by_file.items():
        for lno_c, ln_c in enumerate(txt_c.splitlines(), 1):
            if re.search(r"(?:[=＝×+÷-]\s*\.\.\.\?|=\s*\?(?!\d))", ln_c):
                add_finding(
                    findings,
                    "RL-CALC-RECEIPT-CONFLICT",
                    "HARD_FAIL",
                    fn_c,
                    lno_c,
                    "残缺公式占位(...?)",
                    "正文检出未算完的残缺公式占位（如 `= ...?`），严禁将草稿公式直接报审！",
                    ln_c.strip()[:120],
                )
    receipt_p = ch_dir.parent / "calcs_receipt.json"
    if receipt_p.is_file():
        try:
            rc_obj = json.loads(receipt_p.read_text(encoding="utf-8"))
            if not is_surface_proj:
                missing_ug_mods = [mk for mk in ("power", "water") if mk not in rc_obj]
                if missing_ug_mods:
                    add_finding(
                        findings,
                        "RL-CALC-INCOMPLETE",
                        "HARD_FAIL",
                        "calcs_receipt.json",
                        1,
                        f"缺失地下计算模块：{missing_ug_mods}",
                        f"地下暗挖/洞室工程 calcs_receipt.json 缺失必填计算校核模块 {missing_ug_mods}，必须补跑 verify_plan_calcs.py 闭合供水/供电校核！",
                        str(sorted(rc_obj.keys())),
                    )
            if ch1_txt and isinstance(rc_obj.get("water"), dict) and rc_obj["water"].get("Qs_L_s"):
                rc_qs = float(rc_obj["water"]["Qs_L_s"])
                m_wsec = re.search(r"###\s*1\.5\.\d+\s*施工供水[\s\S]*?(?=###\s*1\.5\.|##\s*1\.6|\Z)", ch1_txt)
                if m_wsec:
                    m_qs = re.search(r"Q\s*_?\s*\{?s\}?\s*[=＝≈约为:：]\s*(\d+(?:\.\d+)?)\s*L/s", m_wsec.group(0), flags=re.I)
                    if m_qs:
                        prose_qs = float(m_qs.group(1))
                        if rc_qs > 0 and abs(prose_qs - rc_qs) / rc_qs > 0.20:
                            add_finding(
                                findings,
                                "RL-CALC-RECEIPT-CONFLICT",
                                "HARD_FAIL",
                                "01-overview.md",
                                1,
                                f"正文Qs={prose_qs} L/s vs 回执Qs={rc_qs} L/s",
                                f"1.5节施工供水正文 Qs={prose_qs} L/s 与 calcs_receipt.json 校核值 {rc_qs} L/s 偏差超过 20%（疑似旧版误除8h结果或未同步更新）！",
                                m_qs.group(0),
                            )
        except Exception:
            pass

    # 15h) RL-SUBPART-OMITTED: check named subparts from dynamic must_cover_checklist.json / ch4_craft_decision.json
    required_subparts: list[str] = []
    for sp_extra in (c4_meta.get("required_subparts") or c4_meta.get("subparts") or []):
        sp_s = str(sp_extra.get("name") if isinstance(sp_extra, dict) else (sp_extra or "")).strip()
        if sp_s and sp_s not in required_subparts:
            required_subparts.append(sp_s)
    if ch1_txt and ch4_txt and len(required_subparts) >= 2:
        missing_sp_items = []
        for sp_name in required_subparts:
            in_ch1 = sp_name in ch1_txt
            in_ch4 = sp_name in ch4_txt
            if not (in_ch1 and in_ch4):
                where_miss = "、".join([lbl for ok_f, lbl in ((in_ch1, "第1章"), (in_ch4, "第4章")) if not ok_f])
                missing_sp_items.append(f"{sp_name}（缺{where_miss}）")
        if missing_sp_items:
            add_finding(
                findings,
                "RL-SUBPART-OMITTED",
                "HARD_FAIL",
                "01-overview.md / 04-process.md",
                1,
                "；".join(missing_sp_items[:6]),
                f"方案标题/必写清单包含多个实体子部位，但正文遗漏：{'；'.join(missing_sp_items)}！严禁漏写任一子洞或附属结构！",
                str(required_subparts[:4]),
            )

    # 15i) RL-CH4-8-TECH-SPEC-UNGROUNDED: ensure extracted Tier-1 tech specs / tech memos listed in 2.2 design-file subsection are cited in Ch4 and Ch5-7
    if ch2_raw and ch4_txt:
        m_225_ts = re.search(r"###\s*2\.2\.\d+[^\n]*(?:设计文件|技术要求|施工图纸)[\s\S]*?(?=###\s*2\.2\.|##\s*2\.3|\Z)", ch2_raw) or re.search(r"###\s*2\.2\.5[\s\S]*?(?=##\s*2\.3|\Z)", ch2_raw)
        s_225_ts = m_225_ts.group(0) if m_225_ts else ""
        spec_tokens = set()
        for ms_doc in re.findall(r"《([^》]*(?:施工技术要求|技术要求|技术联系单|设计通知单)[^》]*)》", s_225_ts):
            stem = re.sub(r"\.(?:pdf|docx?|xlsx?|dwg|dxf)$", "", pathlib.Path(ms_doc).name, flags=re.I)
            stem = re.sub(r"^\d+[_、.\s-]*", "", stem).strip()
            if len(stem) >= 4:
                spec_tokens.add(stem[:12])
        for ms_code in re.findall(r"(?<![A-Za-z/])\b[A-Z]{2,8}-[A-Z0-9]+(?:-[A-Z0-9]+)*\b|技联\[\d{4}\]-?\d+|\d{2,3}号设计通知单", s_225_ts):
            spec_tokens.add(ms_code)
        if spec_tokens:
            ch4_raw_full = (ch_dir / "04-process.md").read_text(encoding="utf-8", errors="ignore") if (ch_dir / "04-process.md").is_file() else ""
            ch5_7_raw_full = "\n".join(
                (ch_dir / fn_t).read_text(encoding="utf-8", errors="ignore")
                for fn_t in ("05-guarantee.md", "06-management.md", "07-acceptance.md")
                if (ch_dir / fn_t).is_file()
            )
            rx_ts_all = re.compile("|".join(re.escape(tk) for tk in sorted(spec_tokens, key=len, reverse=True)))
            c4_hits = len(rx_ts_all.findall(ch4_raw_full))
            c57_hits = len(rx_ts_all.findall(ch5_7_raw_full))
            if c4_hits < 2 or c57_hits < 1:
                add_finding(
                    findings,
                    "RL-CH4-8-TECH-SPEC-UNGROUNDED",
                    "HARD_FAIL",
                    "04-process.md / 05-07",
                    1,
                    f"第4章引用{c4_hits}次 / 第5～7章引用{c57_hits}次",
                    f"第2.2.5节已列明本项目专用技术要求/技联单/设计通知单（{sorted(spec_tokens)[:4]}），但正文落实不足（须显式引用具体文号/简称，要求第4章≥2处、第5～7章≥1处）！",
                    "双源闭合：国行标 + 本项目技术要求/技联单",
                )

    # 16) Pure-principle strict gates (placeholders, escaped newlines, HTML comments, debug leaks, topo inversion, Ch5 bloat, calcs backfill, pump bypass, cross-equip)
    if placeholders:
        first_ph = placeholders[0]
        add_finding(
            findings,
            "RL-UNFILLED-PLACEHOLDER",
            "HARD_FAIL",
            first_ph["file"],
            first_ph["line"],
            first_ph["token"],
            f"全文存在 {len(placeholders)} 处未消除的方括号占位符（如 {first_ph['token']}）！请核实填写或改为正式中文“待开工前现场核验确认”说明并在气泡批注中注明核验来源。",
            first_ph["context"],
        )

    for f_raw_obj in md_files:
        raw_t = f_raw_obj.read_text(encoding="utf-8", errors="ignore")
        if "\\n\\n" in raw_t:
            ln_sn = next((i for i, l in enumerate(raw_t.splitlines(), 1) if "\\n\\n" in l), 1)
            add_finding(findings, "RL-LITERAL-ESCAPED-NEWLINE", "HARD_FAIL", f_raw_obj.name, ln_sn, "\\n\\n", "检测到字面双转义换行符 \\n\\n（会导致整节单行坍缩崩版），必须替换为真实换行！", "")
        if "<!--" in raw_t:
            ln_hc = next((i for i, l in enumerate(raw_t.splitlines(), 1) if "<!--" in l), 1)
            add_finding(findings, "RL-HTML-COMMENT-LEAK", "HARD_FAIL", f_raw_obj.name, ln_hc, "<!--", "正文或批注残留原始 HTML 注释标记 <!--，必须彻底清除！", "")
        for dbg_tok in ("已被脚本拦截", "required_ventilation_fan_kw", "calcs_receipt.json", "focused_context.md"):
            if dbg_tok in strip_comments_simple(raw_t):
                ln_db = next((i for i, l in enumerate(raw_t.splitlines(), 1) if dbg_tok in l), 1)
                add_finding(findings, "RL-INTERNAL-DEBUG-LEAK", "HARD_FAIL", f_raw_obj.name, ln_db, dbg_tok, f"正文泄露内部调试语或脚本字段名“{dbg_tok}”，必须删除并改为工程书面语！", "")

    # 16b) Extended Ch4 physical topological sequence checks
    if ch4_txt:
        h2_topo = []
        for lno_t, ln_t in enumerate(ch4_txt.splitlines(), 1):
            m_ht = re.match(r"^##\s+4\.(\d+)\s+(.+)$", ln_t.strip())
            if m_ht:
                h2_topo.append((int(m_ht.group(1)), lno_t, m_ht.group(2).strip()))
        # Rebar/formwork/pour must NOT precede site/base prep or excavation
        prep_exc = [x for x in h2_topo if any(k in x[2] for k in ("建基面", "岩台基面", "基槽开挖", "测量放线"))]
        rb_fw = [x for x in h2_topo if any(k in x[2] for k in ("钢筋绑扎", "模板安装", "池壁钢筋"))]
        if prep_exc and rb_fw and min(x[0] for x in rb_fw) < min(x[0] for x in prep_exc if "测量" not in x[2]) if any("测量" not in x[2] for x in prep_exc) else False:
            r_bad = min(rb_fw, key=lambda x: x[0])
            p_lat = min((x for x in prep_exc if "测量" not in x[2]), key=lambda x: x[0])
            add_finding(findings, "RL-CH4-TOPO-INVERSION", "HARD_FAIL", "04-process.md", r_bad[1], f"4.{r_bad[0]} vs 4.{p_lat[0]}", f"第4章工序倒挂：{r_bad[2]} 排在 {p_lat[2]} 之前！", f"4.{r_bad[0]} {r_bad[2]}")
        # Scaffolding erection must NOT follow the vertical concrete wall/beam it supports
        # (Note: in Bureau 14 underground excavation schemes, standalone H2 4.8 脚手架安装、拆除
        #  lawfully follows H2 4.6 安全监测 and H2 4.7 防雷接地施工.)
        scaf_secs = [x for x in h2_topo if "脚手架" in x[2] or "承重架" in x[2]]
        wall_pour = [x for x in h2_topo if any(k in x[2] for k in ("池壁", "吊车梁混凝土", "岩锚梁混凝土")) and "脚手架" not in x[2]]
        if scaf_secs and wall_pour and min(x[0] for x in wall_pour) < min(x[0] for x in scaf_secs):
            w_f = min(wall_pour, key=lambda x: x[0])
            sc_b = min(scaf_secs, key=lambda x: x[0])
            add_finding(findings, "RL-CH4-TOPO-INVERSION", "HARD_FAIL", "04-process.md", w_f[1], f"4.{w_f[0]} vs 4.{sc_b[0]}", f"第4章工序倒挂：{w_f[2]} 排在其支撑脚手架（4.{sc_b[0]} {sc_b[2]}）之前！", w_f[2])
        # Slope retaining wall / foot wall must NOT follow upper main equipment base or scaffolding
        retain_secs = [x for x in h2_topo if any(k in x[2] for k in ("挡墙", "护脚墙"))]
        upper_secs = [x for x in h2_topo if any(k in x[2] for k in ("主机楼", "粉料罐基础", "水池", "沉淀池"))]
        if retain_secs and upper_secs and min(x[0] for x in upper_secs) < min(x[0] for x in retain_secs):
            u_f = min(upper_secs, key=lambda x: x[0])
            rt_l = min(retain_secs, key=lambda x: x[0])
            add_finding(findings, "RL-CH4-TOPO-INVERSION", "HARD_FAIL", "04-process.md", u_f[1], f"4.{u_f[0]} vs 4.{rt_l[0]}", f"第4章工序倒挂：上部基础/水池（4.{u_f[0]} {u_f[2]}）排在挡墙/护脚墙（4.{rt_l[0]} {rt_l[2]}）之前！", u_f[2])
        # Water test must precede chemical room masonry and 72h commissioning
        wt_secs = [x for x in h2_topo if "满水试验" in x[2]]
        after_wt = [x for x in h2_topo if any(k in x[2] for k in ("药剂间砌体", "72h", "联动试运行"))]
        if wt_secs and after_wt and min(x[0] for x in after_wt) < min(x[0] for x in wt_secs):
            a_f = min(after_wt, key=lambda x: x[0])
            wt_l = min(wt_secs, key=lambda x: x[0])
            add_finding(findings, "RL-CH4-TOPO-INVERSION", "HARD_FAIL", "04-process.md", a_f[1], f"4.{a_f[0]} vs 4.{wt_l[0]}", f"第4章工序倒挂：{a_f[2]} 排在满水试验（4.{wt_l[0]}）之前！", a_f[2])
        # Waterproof/anticorrosion inside tank must precede tank equipment install when both exist
        wp_secs = [x for x in h2_topo if any(k in x[2] for k in ("防水防腐", "池体防水", "防腐涂装")) and "钢构" not in x[2]]
        eq_secs = [x for x in h2_topo if any(k in x[2] for k in ("水处理设备", "工艺设备安装", "水泵安装"))]
        if wp_secs and eq_secs and min(x[0] for x in eq_secs) < min(x[0] for x in wp_secs):
            e_f = min(eq_secs, key=lambda x: x[0])
            wp_l = min(wp_secs, key=lambda x: x[0])
            add_finding(findings, "RL-CH4-TOPO-INVERSION", "HARD_FAIL", "04-process.md", e_f[1], f"4.{e_f[0]} vs 4.{wp_l[0]}", f"第4章工序倒挂：池内设备安装（4.{e_f[0]}）排在池体防水防腐（4.{wp_l[0]}）之前！", e_f[2])

    # 16c) Ch5 dual-source substantive completeness gate (requires substantive sections, not mere keyword mentions)
    if ch5_txt:
        ch5_clean = re.sub(r"〖批注[\s\S]*?〗", "", ch5_txt)
        m_51 = re.search(r"^##\s*5\.1[\s\S]*?(?=^##\s*5\.[2-9]|\Z)", ch5_clean, flags=re.M)
        sec_51 = m_51.group(0) if m_51 else ch5_clean
        m_55 = re.search(r"^##\s*5\.5[\s\S]*?(?=^##\s*5\.[6-9]|\Z)", ch5_clean, flags=re.M)
        sec_55 = m_55.group(0) if m_55 else ch5_clean

        def _has_substantive_clause(body: str, pat: str, min_chars: int = 80) -> bool:
            m = re.search(pat, body)
            if not m:
                return False
            win = body[max(0, m.start() - 40) : min(len(body), m.end() + 260)]
            return len(re.sub(r"\s+", "", win)) >= min_chars

        missing_51 = []
        if not (_has_substantive_clause(sec_51, r"(?:施工用电|临时用电|配电箱)[\s\S]{0,400}(?:30\s*mA|剩余电流)") or _has_substantive_clause(sec_51, r"(?:30\s*mA|剩余电流)[\s\S]{0,200}(?:0\.1\s*s|配电箱|漏电)")):
            missing_51.append("施工用电三级保护(30mA/剩余电流)")
        if not _has_substantive_clause(sec_51, r"(?:消防|防火)[\s\S]{0,300}(?:动火|灭火器|A\s*级)"):
            missing_51.append("消防防火(动火/灭火器/A级阻燃)")
        if not _has_substantive_clause(sec_51, r"劳动保护|个体防护"):
            missing_51.append("劳动保护/个体防护")
        if not _has_substantive_clause(sec_51, r"安全施工作业票|作业票"):
            missing_51.append("安全施工作业票")
        if missing_51:
            add_finding(
                findings,
                "RL-CH5-DUAL-SOURCE-COMPLETENESS",
                "HARD_FAIL",
                "05-guarantee.md",
                1,
                "5.1缺项：" + "、".join(missing_51),
                "第5.1节未完整落地现行国行标与设计院《安全文明施工技术要求》必审安全分项（缺失：" + "、".join(missing_51) + "）！请对照 ch5_8_tech_specs_digest.md 与 frozen_standards.json 逐节写透。",
                ", ".join(missing_51),
            )

        missing_55 = []
        if not _has_substantive_clause(sec_55, r"废水|污水", 60):
            missing_55.append("废水/污水处理回用")
        if not _has_substantive_clause(sec_55, r"扬尘|粉尘|大气", 60):
            missing_55.append("大气/扬尘/粉尘防治")
        if not _has_substantive_clause(sec_55, r"噪声", 50):
            missing_55.append("噪声控制")
        if not _has_substantive_clause(sec_55, r"危废|危险废物", 60):
            missing_55.append("危险废物暂存转移")
        if not _has_substantive_clause(sec_55, r"(?:水土保持|水保)[\s\S]{0,300}(?:表土|迹地恢复|挡护|植被)", 60):
            missing_55.append("水土保持(表土/迹地恢复/挡护)")
        if missing_55:
            add_finding(
                findings,
                "RL-CH5-DUAL-SOURCE-COMPLETENESS",
                "HARD_FAIL",
                "05-guarantee.md",
                1,
                "5.5缺项：" + "、".join(missing_55),
                "第5.5节未完整落地《环境保护施工技术要求》与《水土保持施工技术要求》核心必审要素（缺失：" + "、".join(missing_55) + "）！",
                ", ".join(missing_55),
            )

    # 16d) Mandatory calcs_receipt.json + process-driven water/air requirement + receipt backfill + pump-head bypass scan
    rc_path2 = ch_dir.parent / "calcs_receipt.json"
    ci_path2 = ch_dir.parent / "calcs_input.json"
    if args.wave == 1:
        pass
    elif not rc_path2.is_file():
        add_finding(findings, "RL-CALC-BACKFILL-MISSING", "HARD_FAIL", "calcs_receipt.json", 1, "缺失calcs_receipt.json", "必须运行 verify_plan_calcs.py 生成 calcs_receipt.json 回执并回填至第 1/3/9 章正文！", "")
    else:
        try:
            rc2 = json.loads(rc_path2.read_text(encoding="utf-8"))
            if ch4_txt and any(k in ch4_txt for k in ("湿式凿岩", "喷射混凝土", "满水试验")) and "water" not in rc2:
                add_finding(findings, "RL-CALC-BACKFILL-MISSING", "HARD_FAIL", "calcs_receipt.json", 1, "漏跑water计算", "第4章涉及湿式凿岩/喷射混凝土/满水试验，但 calcs_receipt.json 漏跑 water 供水模块！", "")
            if ch4_txt and any(k in ch4_txt for k in ("手风钻", "潜孔钻", "风动凿岩")) and "air" not in rc2:
                add_finding(findings, "RL-CALC-BACKFILL-MISSING", "HARD_FAIL", "calcs_receipt.json", 1, "漏跑air计算", "第4章涉及手风钻/潜孔钻/风动凿岩，但 calcs_receipt.json 漏跑 air 供风模块！", "")
            ch1_calc_txt = (ch1_txt or "") + "\n" + (calc_txt_all or "")
            p_calc_v = (rc2.get("power") or {}).get("P_calc_kw")
            if p_calc_v is not None:
                p_tokens = {str(p_calc_v), f"{float(p_calc_v):.1f}"}
                if not any(tk in (calc_txt_all or "") for tk in p_tokens):
                    add_finding(findings, "RL-CALC-BACKFILL-MISSING", "HARD_FAIL", calc_fname_lbl, 1, f"P_calc_kw={p_calc_v}", f"calcs_receipt.json 中计算负荷 P_calc_kw={p_calc_v} kW 未在 {calc_fname_lbl} 计算书正文回填！", "")
                if ch1_txt and not any(tk in ch1_txt for tk in p_tokens):
                    add_finding(findings, "RL-CALC-STALE-DESYNC", "HARD_FAIL", "01-overview.md", 1, f"P_calc_kw={p_calc_v}", f"第 1.5 节缺失最新计算负荷 {p_calc_v} kW（前后两本账未同步）！", "")
                if ch1_txt:
                    for mp_old in re.finditer(r"P_?calc\s*[=＝]\s*(\d+(?:\.\d+)?)\s*kW", ch1_txt, flags=re.I):
                        old_v = float(mp_old.group(1))
                        if abs(old_v - float(p_calc_v)) > 0.2:
                            add_finding(findings, "RL-CALC-STALE-DESYNC", "HARD_FAIL", "01-overview.md", 1, mp_old.group(0), f"第 1.5 节残留旧版计算负荷 {mp_old.group(0)}，与最新回执 {p_calc_v} kW 冲突！", "")
            w_qs = (rc2.get("water") or {}).get("Qs_L_s")
            if w_qs is not None:
                w_m3h = f"{float(w_qs) * 3.6:.1f}"
                w_tokens = {str(w_qs), f"{float(w_qs):.2f}", w_m3h}
                if not any(tk in ch1_calc_txt for tk in w_tokens):
                    add_finding(findings, "RL-CALC-BACKFILL-MISSING", "HARD_FAIL", f"01-overview.md / {calc_fname_lbl}", 1, f"Qs={w_qs}L/s", f"calcs_receipt.json 中供水 Qs={w_qs} L/s（{w_m3h} m³/h）未在第 1 章与计算书正文回填！", "")
                elif ch1_txt and not any(tk in ch1_txt for tk in w_tokens):
                    add_finding(findings, "RL-CALC-STALE-DESYNC", "HARD_FAIL", "01-overview.md", 1, f"Qs={w_qs}L/s", f"第 1.5 节缺失最新施工供水流量 {w_qs} L/s（{w_m3h} m³/h）！", "")
                elif calc_txt_all and not any(tk in calc_txt_all for tk in w_tokens):
                    add_finding(findings, "RL-CALC-STALE-DESYNC", "HARD_FAIL", calc_fname_lbl, 1, f"Qs={w_qs}L/s", f"计算书（{calc_fname_lbl}）缺失最新施工供水流量 {w_qs} L/s（{w_m3h} m³/h）！", "")
        except Exception:
            pass

    # 16e) Structured cross-check: 表3.2-1 AST vs ch3_resource_plan.json / calcs_input.json / calcs_receipt.json
    if rc_path2.is_file():
        with contextlib.suppress(Exception):
            rc_chk = json.loads(rc_path2.read_text(encoding="utf-8"))
            for mod_nm, mod_val in rc_chk.items():
                if isinstance(mod_val, dict) and mod_val.get("ok") is False:
                    add_finding(findings, "RL-CALC-MODULE-FAIL", "HARD_FAIL", "calcs_receipt.json", 1, mod_nm, f"calcs_receipt.json 模块 {mod_nm} 复算未通过（ok=false）！", "")
    if ch3_txt and ci_path2.is_file():
        with contextlib.suppress(Exception):
            ci2 = json.loads(ci_path2.read_text(encoding="utf-8"))
            # Parse 表3.2-1 via Markdown table AST regardless of unit string (台/套/座/辆)
            tbl32_rows = []
            for _ts3, t_rows3 in tables_by_file.get(next((k for k in clean_by_file if k.startswith("03")), "03-construction-plan.md"), []):
                if t_rows3[0] and "设备名称" in t_rows3[0] and "数量" in t_rows3[0]:
                    tbl32_rows = t_rows3
                    break
            if tbl32_rows:
                hdr3 = tbl32_rows[0]
                i_nm3 = hdr3.index("设备名称")
                i_sp3 = hdr3.index("规格型号") if "规格型号" in hdr3 else -1
                i_qt3 = hdr3.index("数量")
                air_ci = ci2.get("air") or {}
                air_cap_ci = float(air_ci.get("station_capacity_m3min") or 0.0)
                if not air_cap_ci and air_ci.get("compressors"):
                    air_cap_ci = sum(float(c.get("unit_m3min", 0)) * float(c.get("duty_count", 0)) for c in air_ci["compressors"])
                if air_cap_ci > 0:
                    tbl_air_sum = 0.0
                    found_tbl_air = False
                    for r3 in tbl32_rows[1:]:
                        if max(i_nm3, i_qt3) >= len(r3):
                            continue
                        if any(k in r3[i_nm3] for k in ("空压机", "压风机")):
                            spec_ac = r3[i_sp3] if (0 <= i_sp3 < len(r3)) else ""
                            m_cnt = re.search(r"(\d+(?:\.\d+)?)", r3[i_qt3])
                            m_q = re.search(r"(\d+(?:\.\d+)?)\s*m\s*[³3]\s*/\s*min", spec_ac, flags=re.I)
                            if m_cnt and m_q:
                                found_tbl_air = True
                                tbl_air_sum += float(m_cnt.group(1)) * float(m_q.group(1))
                    if found_tbl_air and air_cap_ci > tbl_air_sum + 1.0:
                        add_finding(
                            findings,
                            "RL-CROSS-EQUIP-MISMATCH",
                            "HARD_FAIL",
                            "03-construction-plan.md / calcs_input.json",
                            1,
                            f"空压机表列={tbl_air_sum:g}m³/min vs 计算={air_cap_ci:g}m³/min",
                            f"表3.2-1 空压机实配总排气量仅 {tbl_air_sum:g} m³/min，但供风验算按 {air_cap_ci:g} m³/min 填报（禁止凑数）！",
                            "",
                        )

    # 16f) Machine artifact leak gate (no 【证据:hex】 or lowercase snake_case code keys in visible prose/tables)
    for fn_m, txt_m in clean_by_file.items():
        if re.search(r"【\s*证据\s*[:：]\s*[0-9a-fA-F]{6,32}\s*】", txt_m):
            m_ev = re.search(r"【\s*证据\s*[:：]\s*[0-9a-fA-F]{6,32}\s*】", txt_m)
            ln_ev = txt_m[: m_ev.start()].count("\n") + 1
            add_finding(findings, "RL-MACHINE-ARTIFACT-LEAK", "HARD_FAIL", fn_m, ln_ev, m_ev.group(0), "可见正文或表格残留检索哈希标记【证据:xxxxxxxx】，正式稿必须清零（证据短号只放在批注或独立台账）！", "")
        # Strip image paths ![](figures/...) before scanning snake_case identifiers
        txt_no_imgs = re.sub(r"!\[[^\]]*\]\([^)]+\)", "", txt_m)
        txt_no_imgs = re.sub(r"https?://\S+", "", txt_no_imgs)
        bad_snakes = sorted(set(re.findall(r"\b[a-z]{2,}_[a-z0-9_]{2,}\b", txt_no_imgs)))
        # Allow legitimate chemistry/units only if ever needed
        allow_snakes = {"co_2", "h_2", "n_2", "o_2", "no_x"}
        bad_snakes = [bs for bs in bad_snakes if bs not in allow_snakes and not bs.startswith("http")]
        if bad_snakes:
            add_finding(findings, "RL-MACHINE-ARTIFACT-LEAK", "HARD_FAIL", fn_m, 1, ", ".join(bad_snakes[:6]), f"正文泄露英文下划线内部变量名（{', '.join(bad_snakes[:6])}），必须改为平实中文工程术语！", "")

    # 16g) Bureau 14 / PowerChina expert meeting standards (Ch5 title, mandatory risk/contact table columns)
    if ch5_txt:
        first_h1_5 = next((ln.strip() for ln in ch5_txt.splitlines() if ln.strip().startswith("# ")), "")
        if first_h1_5 and "施工安全保证措施" not in first_h1_5:
            add_finding(findings, "RL-CH5-TITLE-NONSTANDARD", "HARD_FAIL", "05-guarantee.md", 1, first_h1_5, "电建专家上会规矩要求：第 5 章一级标题必须命名为“# 第五章 施工安全保证措施”！", "")
        if "表5.1-1" in ch5_txt and not re.search(r"责任(?:部门|岗位|人)", ch5_txt):
            add_finding(findings, "RL-EXPERT-TABLE-COLUMNS", "HARD_FAIL", "05-guarantee.md", 1, "表5.1-1缺少责任部门/岗位列", "专家组审查要求：风险分级管控表必须包含责任部门或责任岗位列！", "")
    if ch8_txt and ("8.3" in ch8_txt) and not re.search(r"(?:电话|联系方式|手机)", ch8_txt):
        add_finding(findings, "RL-EXPERT-TABLE-COLUMNS", "HARD_FAIL", "08-emergency.md", 1, "8.3缺少联系电话", "专家组审查要求：8.3 应急组织机构必须附成员名单与联系电话！", "")
    if ch9_txt and ("表9.3-1" in ch9_txt) and not re.search(r"表9\.3-1[\s\S]{0,600}(?:电话|联系方式|手机)", ch9_txt):
        add_finding(findings, "RL-EXPERT-TABLE-COLUMNS", "WARN", "09-mandatory.md", 1, "表9.3-1建议补联系电话", "建议在表9.3-1强条检查人员表中补齐联系方式列（无真实号码则写“待项目部开工前填报”）。", "")

    # 16h) Required title subparts hard gate (from must_cover_checklist.json)
    mc_path = ch_dir.parent / "ingest" / "must_cover_checklist.json"
    if mc_path.is_file():
        try:
            mc_obj = json.loads(mc_path.read_text(encoding="utf-8"))
            req_subs = mc_obj.get("required_title_subparts") or []
            missing_sub = [rs for rs in req_subs if rs not in (ch1_txt or "") or rs not in (ch4_txt or "")]
            if missing_sub:
                add_finding(findings, "RL-MISSING-TITLE-SUBPART", "HARD_FAIL", "01-overview.md / 04-process.md", 1, "、".join(missing_sub), f"方案标题点名的子部位（{'、'.join(missing_sub)}）未在第 1 章和第 4 章完整覆盖，严禁漏项或吞并！", "")
        except Exception:
            pass

    # 16i) Schedule date inversion check inside schedule table (dynamic semantic column lookup)
    if ch3_txt:
        def _parse_dt(s_d: str):
            m_d = re.search(r"(20\d{2})[-./年](\d{1,2})[-./月](\d{1,2})", s_d)
            if not m_d:
                return None
            return (int(m_d.group(1)), int(m_d.group(2)), int(m_d.group(3)))

        ch3_fn_key = next((k for k in clean_by_file if k.startswith("03")), "03-construction-plan.md")
        sched_rows = []
        for _ts_s, t_rows_s in tables_by_file.get(ch3_fn_key, []):
            hdr_s = t_rows_s[0]
            i_task_s = next((ci for ci, h in enumerate(hdr_s) if any(k in h for k in ("部位", "工序", "项目", "名称"))), None)
            i_st_s = next((ci for ci, h in enumerate(hdr_s) if any(k in h for k in ("开始", "开工"))), None)
            if i_task_s is None or i_st_s is None:
                continue
            for r_s in t_rows_s[1:]:
                if max(i_task_s, i_st_s) < len(r_s):
                    dt_st = _parse_dt(r_s[i_st_s])
                    if dt_st:
                        sched_rows.append((r_s[i_task_s], dt_st))
        pour_starts = [x for x in sched_rows if "混凝土浇筑" in x[0] and "垫层" not in x[0]]
        prep_starts = [x for x in sched_rows if any(k in x[0] for k in ("钢筋绑扎", "钢筋制安", "模板安装"))]
        if pour_starts and prep_starts:
            p_nm, p_dt = min(pour_starts, key=lambda x: x[1])
            r_nm, r_dt = min(prep_starts, key=lambda x: x[1])
            if p_dt < r_dt:
                add_finding(findings, "RL-SCHEDULE-DATE-INVERSION", "HARD_FAIL", ch3_fn_key, 1, f"{p_nm}({p_dt}) < {r_nm}({r_dt})", f"表3.1-1 工序日期倒挂：{p_nm} 开工日期（{p_dt[0]}-{p_dt[1]:02d}-{p_dt[2]:02d}）早于前置工序 {r_nm}（{r_dt[0]}-{r_dt[1]:02d}-{r_dt[2]:02d}）！", "")

    # 16j) Embedded figures check (>=2 valid images referenced & existing on disk)
    all_raw_md = "\n".join(f.read_text(encoding="utf-8", errors="ignore") for f in md_files)
    img_refs = re.findall(r"!\[[^\]]*\]\(([^)]+)\)", all_raw_md)
    valid_imgs = []
    for ir in img_refs:
        ir_c = ir.strip()
        if (ch_dir.parent / ir_c).is_file() or (ch_dir / ir_c).is_file() or pathlib.Path(ir_c).is_file():
            valid_imgs.append(ir_c)
    if len(valid_imgs) < 2:
        add_finding(findings, "RL-MISSING-PROCESS-FIGURES", "HARD_FAIL", "04-process.md", 1, f"有效插图={len(valid_imgs)}", f"正文有效嵌入施工插图不足 2 张（当前 {len(valid_imgs)} 张）！必须先调用 render_14ju_figures.py 生成十四局 CAD 工艺流程框图与关键断面/布置图（或裁切蓝图页）并嵌入第 1/4 章！", "")

    # 16k) Chief-Engineer causal chain & field disqualifier checks (4 -> 3 -> 1)
    # Wave 1 only produces ch4_craft_decision.json; ch3_resource_plan.json is Wave 2 output.
    if args.wave != 1 and (ch_dir.parent / "upstream_facts.json").is_file():
        missing_causal = [fn_c for fn_c in ("ch4_craft_decision.json", "ch3_resource_plan.json") if not (ch_dir.parent / fn_c).is_file()]
        if missing_causal:
            add_finding(
                findings,
                "RL-CAUSAL-CHAIN-ARTIFACTS",
                "HARD_FAIL",
                ", ".join(missing_causal),
                1,
                "缺失因果交底单",
                f"三波因果编制流程缺少必交产物：{'、'.join(missing_causal)}（必须先定第4章 ch4_craft_decision.json，再定第3章 ch3_resource_plan.json，最后算风水电写第1/2/9章）！",
                "",
            )

    # Single tunnel face simultaneous crew <= 9 people (structured ch3_resource_plan.json + prose check)
    if not is_surface_proj and c3_meta.get("max_crew_per_face") is not None:
        with contextlib.suppress(Exception):
            mc_face = float(c3_meta["max_crew_per_face"])
            if mc_face > 9:
                add_finding(
                    findings,
                    "RL-TUNNEL-FACE-CREW-OVER9",
                    "HARD_FAIL",
                    "ch3_resource_plan.json",
                    1,
                    f"max_crew_per_face={mc_face:g} > 9",
                    "地下单条隧洞/掌子面同时作业人数严禁超过 9 人（按 6～9 人管控）！",
                    str(c3_meta.get("max_crew_per_face")),
                )
    face_crew_rx = re.compile(r"(?:单[一条个]?|每[一条个]?|同一)(?:隧洞|平洞|掌子面|洞室工作面)[^。；\n]{0,18}同时作业[^。；\n]{0,12}?(1[0-9]|[2-9]\d)\s*人")
    for fn_fc in ("01-overview.md", "03-construction-plan.md", "04-process.md", "06-management.md"):
        txt_fc = clean_by_file.get(fn_fc, "")
        for m_fc in face_crew_rx.finditer(txt_fc):
            ln_fc = txt_fc[: m_fc.start()].count("\n") + 1
            add_finding(
                findings,
                "RL-TUNNEL-FACE-CREW-OVER9",
                "HARD_FAIL",
                fn_fc,
                ln_fc,
                m_fc.group(0)[:48],
                "地下单条隧洞/掌子面同时作业人数严禁超过 9 人（按 6～9 人管控）！",
                m_fc.group(0)[:100],
            )

    # No explosives magazine in 1.5 when Ch4 has zero blasting craft
    if ch1_txt and ch4_txt and not any(bt in ch4_txt for bt in ("爆破", "装药", "炮孔", "雷管")):
        m_15 = re.search(r"##\s*1\.5[\s\S]*?(?=##\s*1\.6|\Z)", ch1_txt)
        if m_15:
            for ln_off_m, ln_m in enumerate(m_15.group(0).splitlines(), 1):
                if any(kw_m in ln_m for kw_m in ("炸药库", "火工品库")):
                    if any(neg_m in ln_m for neg_m in ("不设", "不涉及", "无炸药", "无需", "不含", "取消", "不配置", "不使用", "免设")):
                        continue
                    add_finding(
                        findings,
                        "RL-NO-BLAST-MAGAZINE",
                        "HARD_FAIL",
                        "01-overview.md",
                        ln_off_m,
                        ln_m.strip()[:36],
                        "第4章不涉及爆破作业，第1.5节严禁保留炸药库/火工品库布置！",
                        ln_m.strip()[:100],
                    )
                    break

    # No orphan jacks / tensioning pumps in 表3.2-1 without matching Ch4 craft
    if ch3_txt and ch4_txt and re.search(r"\|[^|\n]*(?:千斤顶|张拉油泵)[^|\n]*\|", ch3_txt) and not any(kw_j in ch4_txt for kw_j in ("锚索", "预应力", "张拉", "载荷试验", "顶升", "调平")):
        add_finding(
            findings,
            "RL-ORPHAN-JACK-EQUIP",
            "HARD_FAIL",
            "03-construction-plan.md",
            1,
            "表3.2-1含千斤顶/张拉油泵但Ch4无对应工序",
            "设备配置必须由第4章工艺反推：表3.2-1 列有千斤顶/张拉油泵，但第4章无锚索、预应力张拉、载荷试验或顶升调平工序！",
            "",
        )

    # 17a) Cross-chapter crew total consistency invariant (3.4 vs Ch6 labor table, if 3.4 states totals)
    if ch3_txt and ch6_txt:
        ch3_fn_key2 = next((k for k in clean_by_file if k.startswith("03")), "03-construction-plan.md")
        ch6_tbl_tot = None
        for _ts6, t_rows6 in tables_by_file.get(ch6_fname, []):
            hdr6 = t_rows6[0]
            if any(k in " ".join(hdr6) for k in ("工种", "班组")) and any("人数" in h for h in hdr6):
                ic6 = next((i for i, h in enumerate(hdr6) if "人数" in h), None)
                tot_r6 = next((r for r in t_rows6[1:] if any(c in ("合计", "总计") for c in r[:2])), None)
                if ic6 is not None and tot_r6 and ic6 < len(tot_r6) and tot_r6[ic6].isdigit():
                    ch6_tbl_tot = int(tot_r6[ic6])
                    break
        if ch6_tbl_tot is not None:
            m_34_sec = re.search(r"##\s*3\.4[\s\S]*?(?=\n##\s|\Z)", ch3_txt)
            ch3_crew_totals = []
            if m_34_sec:
                s34_txt = m_34_sec.group(0)
                for _ts34, t_rows34 in parse_clean_markdown_tables(s34_txt.splitlines()):
                    hdr34 = t_rows34[0]
                    ic34 = next((i for i, h in enumerate(hdr34) if "人数" in h), None)
                    tot_r34 = next((r for r in t_rows34[1:] if any(c in ("合计", "总计") for c in r[:2])), None)
                    if ic34 is not None and tot_r34 and ic34 < len(tot_r34) and tot_r34[ic34].isdigit():
                        ch3_crew_totals.append(int(tot_r34[ic34]))
                for m_tot34 in re.finditer(r"作业人员(?:合计|总计|共[计]?)\s*(\d+)\s*人", s34_txt):
                    ch3_crew_totals.append(int(m_tot34.group(1)))
            for n3 in ch3_crew_totals:
                if n3 != ch6_tbl_tot:
                    add_finding(
                        findings,
                        "RL-CH3-CH6-CREW-MISMATCH",
                        "HARD_FAIL",
                        ch3_fn_key2,
                        1,
                        f"3.4节作业人员{n3}人 != 第6章作业人员表{ch6_tbl_tot}人",
                        f"跨章人数不一致：第 3.4 节列明作业人员 {n3} 人，但第 6 章表6.1-2 作业人员合计为 {ch6_tbl_tot} 人，请核对统一！",
                        f"Ch3.4={n3} vs Ch6={ch6_tbl_tot}",
                    )

    # 17d) Prose/table fake GB/T 706 steel section guard (e.g. I18 with i=173.3mm / A=15397mm²)
    GB706_I_REF = {
        "I10": (1430.0, 41.2), "I12.6": (1810.0, 51.4), "I14": (2150.0, 57.6),
        "I16": (2610.0, 65.8), "I18": (3060.0, 73.7), "I20A": (3550.0, 81.9),
        "I20B": (3960.0, 80.1), "I22A": (4200.0, 90.0), "I22B": (4650.0, 88.2),
        "I25A": (4850.0, 102.0), "I25B": (5360.0, 100.0), "I28A": (5550.0, 113.0),
        "I28B": (6110.0, 111.0), "I32A": (6710.0, 129.0), "I32B": (7360.0, 127.0),
        "I36A": (7640.0, 144.0), "I36B": (8370.0, 142.0), "I40A": (8610.0, 159.0),
        "I40B": (9400.0, 157.0), "I45A": (10240.0, 178.0), "I45B": (11100.0, 176.0),
        "I50A": (11900.0, 197.0), "I56A": (13500.0, 219.0), "I63A": (15400.0, 245.0),
    }
    steel_tok_rx = re.compile(
        r"(?<![A-Za-z0-9])(I(?:10|12\.6|14|16|18|20[abAB]|22[abAB]|25[abAB]|28[abAB]|32[abAB]|36[abAB]|40[abAB]|45[abAB]|50[abAB]|56[abAB]|63[abAB]))(?![A-Za-z0-9])"
        r"|(?<![\d.])(10|12\.6|14|16|18|20[abAB]?|22[abAB]?|25[abAB]?|28[abAB]?|32[abAB]?|36[abAB]?|40[abAB]?|45[abAB]?|50[abAB]?|56[abAB]?|63[abAB]?)\s*(?:号|#)\s*工字钢"
    )
    for fn_st in (k for k in clean_by_file if k.startswith(("01", "04", "09", "10"))):
        txt_st = clean_by_file[fn_st]
        for ms in steel_tok_rx.finditer(txt_st):
            raw_sk = (ms.group(1) or ("I" + ms.group(2))).upper()
            sk = raw_sk if raw_sk in GB706_I_REF else (raw_sk + "A" if (raw_sk + "A") in GB706_I_REF else raw_sk)
            if sk not in GB706_I_REF:
                continue
            ref_a, ref_i = GB706_I_REF[sk]
            win_st = txt_st[max(0, ms.start() - 15) : min(len(txt_st), ms.end() + 100)]
            lno_st = txt_st[: ms.start()].count("\n") + 1
            for mi in re.finditer(r"(?:回转半径\s*(?:[iI]\s*)?(?:[=＝为]\s*)?|\b[iI]\s*[=＝为]\s*)(\d+(?:\.\d+)?)\s*mm", win_st):
                iv = float(mi.group(1))
                if abs(iv - ref_i) / ref_i > 0.15:
                    add_finding(
                        findings,
                        "RL-FAKE-STEEL-SECTION-PROSE",
                        "HARD_FAIL",
                        fn_st,
                        lno_st,
                        f"{sk}: i={iv:g}mm (GB/T 706标准{ref_i:g}mm)",
                        f"正文/表格中 {sk} 工字钢回转半径 i={iv:g}mm 严重偏离 GB/T 706 标准值 {ref_i:g}mm（偏差>15%），严禁照抄失真旧计算书截面参数！",
                        win_st.replace("\n", " ")[:120],
                    )
            for ma in re.finditer(r"(?:截面面积|面积)\s*(?:[A]\s*)?(?:[=＝为]\s*)?(\d+(?:\.\d+)?)\s*mm[²2]", win_st):
                av = float(ma.group(1))
                if abs(av - ref_a) / ref_a > 0.15:
                    add_finding(
                        findings,
                        "RL-FAKE-STEEL-SECTION-PROSE",
                        "HARD_FAIL",
                        fn_st,
                        lno_st,
                        f"{sk}: A={av:g}mm² (GB/T 706标准{ref_a:g}mm²)",
                        f"正文/表格中 {sk} 工字钢截面面积 A={av:g}mm² 严重偏离 GB/T 706 标准值 {ref_a:g}mm²（偏差>15%），严禁照抄失真旧计算书截面参数！",
                        win_st.replace("\n", " ")[:120],
                    )

    # 17e) Structured per-phase pump redundancy identity & same-sentence arithmetic check (zero cross-phase global bleed)
    if ci_path2.is_file():
        with contextlib.suppress(Exception):
            ci_p = json.loads(ci_path2.read_text(encoding="utf-8"))
            for ph_d in ((ci_p.get("drainage") or {}).get("phases") or []):
                if str(ph_d.get("mode") or "").strip() != "pumping":
                    continue
                p_lbl = " ".join(str(ph_d.get(k) or "") for k in ("name", "pump_desc", "note", "notes"))
                inst_v = ph_d.get("installed_pump_count")
                duty_v = ph_d.get("duty_pump_count")
                stby_v = ph_d.get("standby_pump_count")
                if inst_v is not None and duty_v is not None and stby_v is not None and int(inst_v) != int(duty_v) + int(stby_v):
                    add_finding(
                        findings,
                        "RL-PUMP-STANDBY-LIE",
                        "HARD_FAIL",
                        "calcs_input.json",
                        1,
                        f"{ph_d.get('name', '排水阶段')}: 装机{inst_v} != 工作{duty_v} + 备用{stby_v}",
                        "排水泵台数恒等式不闭合：单阶段必须满足 installed_pump_count = duty_pump_count + standby_pump_count！",
                        p_lbl[:100],
                    )
                m_lbl_ub = re.search(r"(\d+)\s*用\s*(\d+)\s*备", p_lbl)
                if m_lbl_ub and duty_v is not None:
                    exp_duty, exp_stby = int(m_lbl_ub.group(1)), int(m_lbl_ub.group(2))
                    if int(duty_v) != exp_duty or (stby_v is not None and int(stby_v) != exp_stby):
                        add_finding(
                            findings,
                            "RL-PUMP-STANDBY-LIE",
                            "HARD_FAIL",
                            "calcs_input.json",
                            1,
                            f"{ph_d.get('name', '排水阶段')}: 标注{exp_duty}用{exp_stby}备但duty={duty_v}/standby={stby_v}",
                            f"排水阶段标注“{exp_duty}用{exp_stby}备”，但结构化台数填报不一致（严禁把备用泵算作同时工作流量）！",
                            p_lbl[:100],
                        )
    for fn_pm in (k for k in clean_by_file if k.startswith(("01", "09", "10"))):
        txt_pm = clean_by_file[fn_pm]
        for lno_pm, ln_pm in enumerate(txt_pm.splitlines(), 1):
            for sent_pm in re.split(r"[。；;]", ln_pm):
                m_ub = re.search(r"(\d+)\s*用\s*(\d+)\s*备", sent_pm)
                if not m_ub:
                    continue
                x_use, y_stby = int(m_ub.group(1)), int(m_ub.group(2))
                if y_stby <= 0:
                    continue
                for m_mul in re.finditer(r"(\d+)\s*[×xX*]\s*(\d+(?:\.\d+)?)\s*m\s*[³3]\s*/\s*h", sent_pm):
                    n_mul = int(m_mul.group(1))
                    if n_mul == x_use + y_stby:
                        add_finding(
                            findings,
                            "RL-PUMP-STANDBY-LIE",
                            "HARD_FAIL",
                            fn_pm,
                            lno_pm,
                            f"{x_use}用{y_stby}备却按{m_mul.group(0)}计算",
                            f"同句标注“{x_use}用{y_stby}备”仅允许按 {x_use} 台工作泵流量计入总排量，严禁把备用泵计入（按 {n_mul}×单台流量翻倍）！",
                            sent_pm.strip()[:120],
                        )

    # 17f) Electrical equipment 36V conflation guard (36V/24V applies ONLY to local lighting, never power equipment)
    elec_36_rx = re.compile(r"(?:电气设备|动力设备|用电设备)(?:工作)?电压(?:不得超过|不大于|≤|不超过)\s*36\s*V")
    for fn_el, txt_el in clean_by_file.items():
        for me in elec_36_rx.finditer(txt_el):
            lno_el = txt_el[: me.start()].count("\n") + 1
            add_finding(
                findings,
                "RL-ELEC-36V-CONFLATION",
                "HARD_FAIL",
                fn_el,
                lno_el,
                me.group(0),
                "电气常识错误：36V/24V 安全电压仅适用于局部照明或手提行灯，严禁将动力/电气设备工作电压误写为“不得超过36V”（动力用电为380V/220V TN-S三级漏保）！",
                me.group(0),
            )

    # 17g) Pre-filled '签认合格 / 检查合格' inside Ch9 表9.3-2 before construction starts
    if ch9_txt:
        ch9_fn = next((k for k in clean_by_file if k.startswith("09")), "09-mandatory.md")
        for tbl_s9, t_rows9 in tables_by_file.get(ch9_fn, []):
            hdr9 = t_rows9[0]
            ic_res = next((i for i, h in enumerate(hdr9) if any(k in h for k in ("执行情况", "检查结论", "结果"))), None)
            if ic_res is not None and any("条文" in h for h in hdr9):
                for r_off9, row9 in enumerate(t_rows9[1:], 1):
                    if ic_res < len(row9):
                        val9 = row9[ic_res].strip()
                        if any(bad_pf in val9 for bad_pf in ("签认合格", "检查合格", "已落实合格", "验收合格")):
                            add_finding(
                                findings,
                                "RL-CH9-PREFILLED-PASS",
                                "HARD_FAIL",
                                ch9_fn,
                                tbl_s9 + r_off9,
                                val9[:30],
                                "方案报审阶段尚未施工，表9.3-2“执行情况/检查结论”列严禁提前伪造“签认合格/检查合格”，应填“施工过程逐项检查签认”！",
                                " | ".join(row9)[:120],
                            )

    # 17h) Geometry receipt & span-width consistency guard (orthogonal projection + convex envelope)
    geom_p = ch_dir.parent / "geometry_receipt.json"
    geom_allowed_spans: list[float] = []
    if args.wave == 1 and not geom_p.is_file():
        add_finding(
            findings,
            "RL-GEOM-RECEIPT-MISSING",
            "HARD_FAIL",
            "geometry_receipt.json",
            1,
            "缺失 geometry_receipt.json",
            "Wave 1 出口门禁要求先运行 verify_plan_calcs.py 校验 geometry_input.json 并生成 geometry_receipt.json（确保跨度 B 来自横断面图且分层闭合）！",
            "",
        )
    elif geom_p.is_file():
        try:
            g_obj = json.loads(geom_p.read_text(encoding="utf-8"))
            g_sec = g_obj.get("geometry") if isinstance(g_obj.get("geometry"), dict) else g_obj
            if not g_sec.get("ok"):
                add_finding(
                    findings,
                    "RL-GEOM-RECEIPT-FAIL",
                    "HARD_FAIL",
                    "geometry_receipt.json",
                    1,
                    "geometry ok!=true",
                    "geometry_receipt.json 未通过几何闭合校验，严禁带病推进！",
                    "",
                )
            else:
                if g_sec.get("span_width_m") not in (None, ""):
                    geom_allowed_spans.append(float(g_sec["span_width_m"]))
                if g_sec.get("alt_legacy_span_width_m") not in (None, ""):
                    geom_allowed_spans.append(float(g_sec["alt_legacy_span_width_m"]))
        except Exception as exc:
            add_finding(findings, "RL-GEOM-RECEIPT-FAIL", "HARD_FAIL", "geometry_receipt.json", 1, str(exc)[:60], f"无法解析 geometry_receipt.json：{exc}", "")

    if geom_allowed_spans and ch4_txt:
        ch4_fn_g = next((k for k in clean_by_file if k.startswith("04")), "04-process.md")
        span_bad_hits: list[tuple[int, str, str]] = []
        sub_ctx_excl = ("平台", "破碎带", "断层", "栏杆", "梯宽", "通道", "排水沟", "沟宽", "门宽", "梁宽", "台车", "支架", "槽宽", "错车", "路面", "道路", "工作面", "带", "缝")
        for lno_g, ln_g in enumerate(clean_by_file[ch4_fn_g].splitlines(), 1):
            for ms_w in re.finditer(r"开挖尺寸为?[^。\n]{0,20}?宽\s*(\d+(?:\.\d+)?)\s*m", ln_g):
                wv = float(ms_w.group(1))
                if not any(abs(wv - aw) <= 0.15 for aw in geom_allowed_spans):
                    span_bad_hits.append((lno_g, ms_w.group(0), f"{wv:g}m"))
            for ms_b in re.finditer(r"(?:洞室(?:开挖)?跨度|跨度(?:\s*B)?|\bB)\s*[为=＝:：]?\s*(\d+(?:\.\d+)?)\s*m(?![m²³])", ln_g):
                prefix_b = ln_g[max(0, ms_b.start() - 10) : ms_b.start()]
                if any(ex in prefix_b for ex in sub_ctx_excl):
                    continue
                wv = float(ms_b.group(1))
                if wv >= 3.0 and not any(abs(wv - aw) <= 0.15 for aw in geom_allowed_spans):
                    span_bad_hits.append((lno_g, ms_b.group(0), f"{wv:g}m"))
        seen_sp_g: set[tuple[int, str]] = set()
        for lno_g, m_g, w_g in span_bad_hits:
            if (lno_g, w_g) in seen_sp_g:
                continue
            seen_sp_g.add((lno_g, w_g))
            add_finding(
                findings,
                "RL-GEOM-SPAN-DESYNC",
                "HARD_FAIL",
                ch4_fn_g,
                lno_g,
                m_g[:50],
                f"正文声明主跨度/宽度 {w_g} 与 geometry_receipt.json 核定跨度 {geom_allowed_spans} 不一致（误差>0.15m），疑似将洞高/纵剖面柱距误作跨度！",
                m_g[:120],
            )

    # 17i) Figure numbering monotonicity check within each (chapter, section) prefix
    for fn_fg, raw_fg in raw_by_file.items():
        max_fig_no: dict[tuple[str, str], int] = {}
        for lno_fg, ln_fg in enumerate(raw_fg.splitlines(), 1):
            for mf in re.finditer(r"!\[图\s*(\d+)\.(\d+)-(\d+)", ln_fg):
                key_fg = (mf.group(1), mf.group(2))
                seq_fg = int(mf.group(3))
                prev_max = max_fig_no.get(key_fg, 0)
                if seq_fg < prev_max:
                    add_finding(
                        findings,
                        "RL-FIG-NUMBER-OUT-OF-ORDER",
                        "HARD_FAIL",
                        fn_fg,
                        lno_fg,
                        mf.group(0)[2:],
                        f"图号顺序倒挂：图{mf.group(1)}.{mf.group(2)}-{seq_fg} 出现在更大编号 图{mf.group(1)}.{mf.group(2)}-{prev_max} 之后，请按正文出现顺序递增重编！",
                        ln_fg.strip()[:120],
                    )
                else:
                    max_fig_no[key_fg] = seq_fg

    # 17j) Unprovided referenced drawing hallucination guard (from ingest/materials_toc_slim.json)
    slim_p = ch_dir.parent / "ingest" / "materials_toc_slim.json"
    if not slim_p.is_file():
        slim_p = ch_dir.parent / "ingest" / "materials_catalog.json"
    if slim_p.is_file():
        with contextlib.suppress(Exception):
            slim_obj = json.loads(slim_p.read_text(encoding="utf-8"))
            unprov_list = slim_obj.get("unprovided_referenced_docs") or []
            disclaimer_rx = re.compile(r"未附|未提供|资料夹缺|待按原图|待核实|未收集|未收录|编制依据所列|引自.{0,16}报告")
            for ur in unprov_list:
                ucode = str(ur.get("code") or "").strip()
                if len(ucode) < 8:
                    continue
                for fn_ur, raw_ur in raw_by_file.items():
                    if ucode not in raw_ur:
                        continue
                    for lno_ur, ln_ur in enumerate(raw_ur.splitlines(), 1):
                        if ucode not in ln_ur:
                            continue
                        # Check enclosing sentence or annotation block
                        hit_safe = False
                        for cm_u in COMMENT_RE.finditer(ln_ur):
                            if ucode in cm_u.group(0) and disclaimer_rx.search(cm_u.group(0)):
                                hit_safe = True
                        if not hit_safe and disclaimer_rx.search(ln_ur):
                            hit_safe = True
                        if not hit_safe:
                            add_finding(
                                findings,
                                "RL-UNPROVIDED-DRAWING-HALLUCINATION",
                                "HARD_FAIL",
                                fn_ur,
                                lno_ur,
                                ucode,
                                f"引用了资料夹未提供原件的图纸/文件（{ucode}《{ur.get('title') or ''}》）却未声明“未附原图/待按原图核实/引自试验报告编制依据”，严禁伪装已读原图脑补细部！",
                                ln_ur.strip()[:120],
                            )
                            break

    # 17k) Ungrounded normative table guard (catches LLM-memorized fake standard tables)
    rag_url_eff = (args.rag_url or __import__("os").environ.get("RAG_V2_BASE_URL") or "http://127.0.0.1:8082").rstrip("/")
    std_code_table_rx = re.compile(r"(?:GB(?:/T)?|DL(?:/T)?|SL(?:/T)?|NB(?:/T)?|JGJ(?:/T)?|JTG(?:/T)?)\s*\d{3,5}\s*[-—]\s*\d{4}")
    proj_src_rx = re.compile(r"技术要求|施工图|计算书|试验|参数表?|Excel|蓝图|技联|联系单|设计通知|附件\d|横道图", re.I)

    def _norm_num_token(tok: str) -> str:
        if "." in tok:
            s = tok.rstrip("0").rstrip(".")
            return s if s else "0"
        return tok

    def _num_in_blob(nt: str, blob: str) -> bool:
        if "." in nt:
            pat_n = rf"(?<![0-9.]){re.escape(nt)}0*(?![0-9])"
        else:
            pat_n = rf"(?<![0-9.]){re.escape(nt)}(?![0-9.])"
        return bool(re.search(pat_n, blob))

    ext_dir_tb = ch_dir.parent / "ingest" / "extracted"
    ext_blob_cache: str | None = None
    rag_libs_cache: list[str] | None = None
    for fn_tb, tbls_tb in tables_by_file.items():
        raw_lines_tb = raw_by_file.get(fn_tb, "").splitlines()
        clean_lines_tb = clean_by_file.get(fn_tb, "").splitlines()
        for tbl_start, t_rows in tbls_tb:
            hdr_tb = t_rows[0]
            # Find table position in raw lines via caption or first header cell
            cap_text = ""
            raw_anchor_idx = max(0, tbl_start - 1)
            for back_k in range(max(0, tbl_start - 5), tbl_start - 1):
                if back_k < len(clean_lines_tb):
                    cand_c = clean_lines_tb[back_k].strip()
                    if cand_c.startswith("表") or "表" in cand_c[:8]:
                        cap_text = cand_c
            hdr_probe = hdr_tb[0][:12] if hdr_tb else ""
            if hdr_probe:
                for ri_r, rl_r in enumerate(raw_lines_tb):
                    if rl_r.strip().startswith("|") and hdr_probe in rl_r:
                        raw_anchor_idx = ri_r
                        break
            raw_end_idx = raw_anchor_idx + len(t_rows) + 1
            win_before = "\n".join(raw_lines_tb[max(0, raw_anchor_idx - 4) : raw_anchor_idx])
            win_after = "\n".join(raw_lines_tb[raw_end_idx : min(len(raw_lines_tb), raw_end_idx + 5)])
            # Prefer the structured '来源：...｜' slot when an annotation follows the table (avoid false bypass from '说明：')
            src_slot_parts = []
            for cm_tb in COMMENT_RE.finditer(win_after):
                cm_body = (cm_tb.group(1) or cm_tb.group(2) or "").strip()
                ms_slot = re.search(r"来源\s*[:：]\s*([^｜|]+)", cm_body)
                if ms_slot:
                    src_slot_parts.append(ms_slot.group(1))
            src_check_text = "\n".join(src_slot_parts) if src_slot_parts else f"{win_before}\n{win_after}"
            std_hits = list(dict.fromkeys(std_code_table_rx.findall(src_check_text)))
            if not std_hits:
                continue
            # Skip tables whose primary source slot cites project primary docs/blueprints/trials
            if proj_src_rx.search(src_check_text):
                continue
            # Extract distinct characteristic numeric tokens / range-pairs from table data rows
            idx_is_seq = (len(hdr_tb) > 0 and "序号" in hdr_tb[0])
            span_mults = set()
            for aw in geom_allowed_spans:
                for km in (1, 2, 5):
                    span_mults.add(_norm_num_token(f"{aw * km:g}"))
            char_pairs: list[tuple[str, str]] = []
            seen_cp: set[tuple[str, str]] = set()
            char_nums: list[str] = []
            seen_cn: set[str] = set()
            # Skip citation/bibliography/index/clause columns and strip standard codes so years & clause IDs
            # are never mistaken for fabricated engineering tolerance numbers.
            skip_col_rx = re.compile(r"(?:标准|规范|依据|条文号|对应章节|落实章节|文件|文号|编号|名称)")
            skip_cols = {ci_h for ci_h, h_txt in enumerate(hdr_tb) if skip_col_rx.search(h_txt)}
            if len(hdr_tb) > 0 and len(skip_cols) >= len(hdr_tb) - 1:
                continue
            for drow in t_rows[1:]:
                row_has_b = bool(re.search(r"\bB\b", " ".join(drow)))
                for ci_d, cell_d in enumerate(drow):
                    if (ci_d == 0 and idx_is_seq) or ci_d in skip_cols:
                        continue
                    cell_clean = std_code_table_rx.sub(" ", cell_d)
                    for mp_rng in re.finditer(r"(\d+(?:\.\d+)?)\s*[～~—–\-]\s*(\d+(?:\.\d+)?)", cell_clean):
                        a_n, b_n = _norm_num_token(mp_rng.group(1)), _norm_num_token(mp_rng.group(2))
                        if (a_n, b_n) not in seen_cp and ("." in a_n or "." in b_n or int(float(b_n)) >= 20):
                            seen_cp.add((a_n, b_n))
                            char_pairs.append((a_n, b_n))
                    for mn in re.finditer(r"(?<![A-Za-z0-9.])(\d+\.\d+|\d{2,4})(?![A-Za-z0-9.])", cell_clean):
                        raw_nt = mn.group(1)
                        if "." not in raw_nt and int(raw_nt) < 20:
                            continue
                        if row_has_b and _norm_num_token(raw_nt) in span_mults:
                            continue
                        nt = _norm_num_token(raw_nt)
                        if nt not in seen_cn:
                            seen_cn.add(nt)
                            char_nums.append(nt)
            use_pairs = len(char_pairs) >= 3
            if not use_pairs and len(char_nums) < 4:
                continue

            def _pair_in_blob(pair: tuple[str, str], blob: str) -> bool:
                a_n, b_n = pair
                pa = rf"{re.escape(a_n)}0*" if "." in a_n else rf"(?<![0-9.]){re.escape(a_n)}(?![0-9.])"
                pb = rf"{re.escape(b_n)}0*" if "." in b_n else rf"(?<![0-9.]){re.escape(b_n)}(?![0-9.])"
                return bool(re.search(rf"{pa}\s*%?\s*[～~—–\-]\s*{pb}\s*%?", blob))

            def _count_hits(blob: str, pairs=char_pairs, nums=char_nums, use_p=use_pairs) -> tuple[int, int]:
                if use_p:
                    return sum(1 for pr in pairs if _pair_in_blob(pr, blob)), len(pairs)
                return sum(1 for nt in nums if _num_in_blob(nt, blob)), len(nums)

            if ext_blob_cache is None:
                if ext_dir_tb.is_dir():
                    ext_blob_cache = "\n".join(
                        p_ex.read_text(encoding="utf-8", errors="ignore")
                        for p_ex in sorted(ext_dir_tb.glob("*.txt"))
                    )
                else:
                    ext_blob_cache = ""
            # Anchor project-file check to local windows matching the table title (never match isolated decimals across 4 MB!)
            cap_core = re.sub(r"^表\s*\d+(?:\.\d+)*-\d+\s*", "", cap_text).strip()
            cap_core = re.sub(r"[（(][^）)]*[）)]", "", cap_core).replace("表", "").strip()
            ext_windows: list[str] = []
            if len(cap_core) >= 4:
                ext_lines_all = ext_blob_cache.splitlines()
                probe_kws = [cap_core]
                if len(cap_core) > 6:
                    probe_kws.append(cap_core[-6:])
                for pkw in probe_kws:
                    for li_e, l_e in enumerate(ext_lines_all):
                        if pkw in l_e:
                            ext_windows.append("\n".join(ext_lines_all[max(0, li_e - 3) : min(len(ext_lines_all), li_e + 18)]))
                    if ext_windows:
                        break
            ext_hits, denom_tb = _count_hits("\n".join(ext_windows)) if ext_windows else (0, len(char_pairs) if use_pairs else len(char_nums))
            if (ext_hits / max(1, denom_tb)) >= 0.50:
                continue
            rag_hits = 0
            rag_checked_tb = False
            if not args.skip_rag:
                try:
                    sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
                    import verify_standards_and_clauses as vsc_tb  # noqa: PLC0415
                    if rag_libs_cache is None:
                        rag_libs_cache = vsc_tb.get_controlled_libraries(rag_url_eff)
                    rag_blobs: list[str] = []
                    for std_q in std_hits[:3]:
                        q_tb = f"{std_q} {re.sub(r'^表[0-9.-]+', '', cap_text).strip()}".strip()
                        res_tb = vsc_tb.http_post_json(
                            f"{rag_url_eff}/api/v1/retriever",
                            {
                                "message": q_tb,
                                "selected_libraries": rag_libs_cache,
                                "search_mode": "hybrid",
                                "enable_rerank": False,
                                "text_top_k": 8,
                            },
                            timeout=12,
                        )
                        for m_tb in (res_tb.get("text_matches") or []):
                            rag_blobs.append(
                                f"{m_tb.get('standard_code') or ''} {m_tb.get('snippet') or ''} {m_tb.get('prev_snippet') or ''} {m_tb.get('next_snippet') or ''}"
                            )
                    rag_blob = "\n".join(rag_blobs)
                    rag_hits, denom_tb = _count_hits(rag_blob)
                    rag_checked_tb = True
                except Exception:
                    pass
            if rag_checked_tb and (rag_hits / max(1, denom_tb)) >= 0.50:
                continue
            best_hits = max(ext_hits, rag_hits)
            best_ratio = best_hits / max(1, denom_tb)
            if best_ratio < 0.50:
                sample_toks = [f"{a}～{b}" for a, b in char_pairs[:8]] if use_pairs else char_nums[:10]
                add_finding(
                    findings,
                    "RL-UNGROUNDED-NORMATIVE-TABLE",
                    "HARD_FAIL",
                    fn_tb,
                    tbl_start,
                    f"{cap_text or std_hits[0]} (命中 {best_hits}/{denom_tb})",
                    f"规范阈值表疑似凭记忆编数：声明依据 {'、'.join(std_hits[:2])}，但表内特征值在项目原件同题窗口仅命中 {ext_hits}/{denom_tb}"
                    + (f"、在 rag-go 知识库仅命中 {rag_hits}/{denom_tb}" if rag_checked_tb else "")
                    + "！知识库未收录附表原文时严禁编造数值表，请改写核实条文定性规定或引项目《施工技术要求》原表。",
                    " | ".join(sample_toks),
                )

    # 14e) Live rag-go standards check-batch, Ch2 four-section house style, Ch2<->Ch4..9 closure & clause authenticity
    rag_verify_summary = None
    if not args.skip_rag and args.wave == 1:
        try:
            sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
            import verify_standards_and_clauses as vsc  # noqa: PLC0415
            sector_w1 = vsc.INDUSTRY_TO_SECTOR.get(args.industry, "")
            eval_day_w1 = args.as_of_date or datetime.date.today().isoformat()
            w1_texts = [clean_by_file[k] for k in sorted(clean_by_file.keys())]
            b_resp = vsc.call_check_batch(rag_url_eff, w1_texts, eval_day_w1, sector=sector_w1, timeout=30)
            for key_b, rid_b, lbl_b in (
                ("abolished_alerts", "RL-STD-ABOLISHED", "引用了已废止或被替代标准"),
                ("prefix_mismatch_alerts", "RL-STD-PREFIX-MISMATCH", "标准代号前缀（/T）错配"),
                ("malformed_code_alerts", "RL-STD-MALFORMED", "标准编号格式残缺或错误"),
                ("old_title_alerts", "RL-STD-OLD-TITLE", "引用了已退休旧标准书名"),
                ("eliminated_process_alerts", "RL-ELIMINATED-PROCESS", "命中国家禁用/淘汰施工工艺"),
            ):
                for al_b in (b_resp.get(key_b) or []):
                    mt_b = str((al_b.get("standard_code") or al_b.get("title") or al_b) if isinstance(al_b, dict) else al_b)[:80]
                    add_finding(findings, rid_b, "HARD_FAIL", md_files[0].name if md_files else "04-process.md", 1, mt_b, f"{lbl_b}（基准日 {eval_day_w1}）：{json.dumps(al_b, ensure_ascii=False)[:220]}", mt_b)
            rag_verify_summary = {
                "rag_available": True,
                "total_active_codes": len(b_resp.get("extracted_codes") or []),
                "mandatory_rows_checked": 0,
                "upcoming_notices": b_resp.get("upcoming_notices") or [],
            }
        except Exception as exc:
            add_finding(findings, "RL-RAG-SCRIPT-WARN", "WARN", "verify_standards_and_clauses.py", 1, str(exc)[:60], f"Wave 1 在线规范核验异常：{exc}", "")
    elif not args.skip_rag:
        try:
            sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
            import verify_standards_and_clauses as vsc  # noqa: PLC0415
            rag_verify_summary = vsc.run_verification(
                chapters_dir=ch_dir,
                rag_url=args.rag_url or None,
                as_of_date=args.as_of_date or None,
                industry=args.industry,
            )
            for vf in rag_verify_summary.get("findings") or []:
                add_finding(findings, vf["ruleId"], vf["severity"], vf["file"], 1, vf["match"], vf["message"], vf["message"])
        except Exception as exc:
            add_finding(findings, "RL-RAG-SCRIPT-WARN", "WARN", "verify_standards_and_clauses.py", 1, str(exc)[:60], f"在线规范核验异常：{exc}", "")

    # 18) Wave 1 第四章来源台账门禁（搬运型小节必须有可逐字核验的原文出处）
    if args.wave == 1 and md_files:
        sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
        import ch4_source_ledger_gate as _csl  # noqa: PLC0415

        def _rag_lookup(q: str) -> str:
            if args.skip_rag:
                return ""
            try:
                import verify_standards_and_clauses as _vsc  # noqa: PLC0415

                libs = _vsc.get_controlled_libraries(rag_url_eff)
                r = _vsc.http_post_json(
                    f"{rag_url_eff}/api/v1/retriever",
                    {"message": q, "selected_libraries": libs, "search_mode": "hybrid", "enable_rerank": False, "text_top_k": 8},
                    timeout=15,
                )
                return "\n".join(
                    f"{m.get('snippet') or ''} {m.get('prev_snippet') or ''} {m.get('next_snippet') or ''}"
                    for m in (r.get("text_matches") or [])
                )
            except Exception:
                return ""

        for fd in _csl.check_ledger(
            md_path=md_files[0],
            ledger_path=ch_dir.parent / "ch4_source_ledger.json",
            roles_path=base / "references" / "ch4_section_roles.json",
            ext_dir=ch_dir.parent / "ingest" / "extracted",
            points_path=base / "references" / "ch4-content-points.md",
            craft_path=ch_dir.parent / "ch4_craft_decision.json",
            rag_lookup=_rag_lookup,
        ):
            add_finding(findings, fd["rule"], fd["severity"], md_files[0].name, 1, f"{fd['section']} {fd['match']}", fd["message"], fd["match"])

    total_comments = sum(comments_by_file.values())
    low_comment_files = [k for k, v in comments_by_file.items() if v < 10]
    hard_fails = [x for x in findings if x["severity"] == "HARD_FAIL"]

    report = {
        "industry": args.industry,
        "files_scanned": [f.name for f in md_files],
        "provenance_comments_total": total_comments,
        "provenance_comments_by_file": comments_by_file,
        "low_comment_warning_files": low_comment_files,
        "redline_findings_count": len(findings),
        "hard_fail_count": len(hard_fails),
        "placeholders_count": len(placeholders),
        "deferred_placeholders_count": len(deferred_placeholders),
        "rag_verification": {
            "rag_available": rag_verify_summary.get("rag_available"),
            "total_active_codes": rag_verify_summary.get("total_active_codes"),
            "mandatory_rows_checked": rag_verify_summary.get("mandatory_rows_checked"),
            "upcoming_notices_count": len(rag_verify_summary.get("upcoming_notices") or []),
        } if rag_verify_summary else None,
        "findings": findings,
        "placeholders": placeholders,
        "deferred_placeholders_sample": deferred_placeholders[:20],
    }
    out_p = pathlib.Path(args.out)
    out_p.parent.mkdir(parents=True, exist_ok=True)
    out_p.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    print(
        f"AUDIT DONE: files={len(md_files)}, comments={total_comments} ({comments_by_file}), "
        f"redlines={len(findings)} (hard_fail={len(hard_fails)}), placeholders={len(placeholders)}, "
        f"deferred_placeholders={len(deferred_placeholders)}, out={out_p}"
    )
    if args.strict and hard_fails:
        sys.exit(2)


if __name__ == "__main__":
    main()
