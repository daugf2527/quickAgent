#!/usr/bin/env python3
"""V13 Dual-Channel Extension for Chapters 5-10 (Bureau 14 Official 10-Chapter Structure).

Follows `references/14ju-10chapter-authoring-guide.md` and `references/chapter_contract.json`:
  - Wave 2 (after Ch4 + Ch3 + Ch1):
      - Ch5 (`05-guarantee.md`): safety (5.1.1-5.1.6), schedule (5.2.1-5.2.7), civilized (5.3),
        quality (5.4.1-5.4.2), env/water conservation (5.5.1-5.5.8), seasonal (5.6)
      - Ch6 (`06-management.md`): staff/workers (6.1), special certs deduped (6.2), cert mgmt (6.3)
      - Ch7 (`07-acceptance.md`): H/W acceptance tables per Ch4 craft (7.1), GC-led joint acceptance (7.2)
      - Ch8 (`08-emergency.md`): 8.1-8.8 (8.7 hospitals only, 8.3-1 no dept in name col)
  - Wave 3:
      - Ch9 (`09-mandatory.md`): mandatory clauses retrieved live from `rag-go` (9.1-9.3.2),
        deterministic 1:1 `表9.3-2` synced to `表9.2-1` with conclusion fixed to `施工过程逐项检查签认`
      - Ch10 (`10-drawings-calcs.md`): external files `[报审合卷附原件]`, calcs strictly from
        `calcs_receipt.json` / original calc books (honest `待复算`/`待复核` when absent/anomalous)

Zero project/company/standard hardcoding. Python 3.7+ compatible.
"""

from __future__ import annotations

import concurrent.futures
import json
import re
from pathlib import Path
from typing import Any, Callable, Dict, List, Optional, Tuple

import run_ch4_v11_ab as base_runner

CH5_10_FILES: Dict[int, Tuple[str, str]] = {
    5: ("05-guarantee.md", "# 第五章 施工安全保证措施"),
    6: ("06-management.md", "# 第六章 施工管理及作业人员配备和分工"),
    7: ("07-acceptance.md", "# 第七章 验收要求"),
    8: ("08-emergency.md", "# 第八章 应急处置措施"),
    9: ("09-mandatory.md", "# 第九章 强制性条文识别及执行"),
    10: ("10-drawings-calcs.md", "# 第十章 计算书及相关施工图纸"),
}

_FORBIDDEN_PREFILL_RE = re.compile(r"(?:检查合格|签认合格|已合格|验收合格|全部合格)")
_GOV_BUREAU_RE = re.compile(r"(?:应急管理局|安监局|住建局|水利局|交通局|政府办|区政府|县政府|市政府)")
_DEPT_NAME_RE = re.compile(r"(?:项目部|工程部|安全部|质量部|物资部|综合部|办公室|工区|班组|救援队)$")
_HAZWASTE_BAD_RE = re.compile(r"(?:危险废物|危废)[^。\n]{0,24}(?:掩埋|填埋|就地焚烧)")


def _build_ch5_blueprint(project_profile: Dict[str, Any]) -> List[Dict[str, str]]:
    is_ug = bool(project_profile.get("is_underground"))
    ug_note = "包含地下洞室通风、支护与爆破警戒专项安全控制。" if is_ug else "当前为地面工程，严禁套用地下洞室掌子面/爆破警戒无关条款。"
    return [
        {
            "id": "01-5_1_a-safety-org",
            "heading": "## 5.1 安全保障措施",
            "instruction": (
                "本节输出 `## 5.1 安全保障措施` 并依次精写五个三级节："
                "`### 5.1.1 安全管理组织机构`、`### 5.1.2 安全管理职责`、"
                "`### 5.1.3 安全生产管理体系`、`### 5.1.4 安全生产管理制度`、`### 5.1.5 安全检查、控制程序制度`。"
                "依据项目已收组织文件设置岗位与层级；无实名文件处填“待项目部进场核定”，禁编假姓名。"
            ),
        },
        {
          "id": "02-5_1_6-safety-tech",
          "heading": "### 5.1.6 安全保证措施",
          "instruction": (
              "详写现场通用+专项安全技术防线（无字数上限）：必须专设“劳动保护与个体防护”（统一采购发放合格劳保用品、严禁自购），"
              "并完整覆盖 TN-S 施工用电（一机一闸一漏一箱、末级≤30mA/≤0.1s）、"
              "电气防火与消防（严禁卤代烷，配 ABC 干粉/CO2 灭火器，临建 A 级阻燃）、照明安全（区分局部照明≤36V/24V/12V 与动力 380V/220V）、"
              "车辆运输、特种设备与起重安全、氧气乙炔（瓶距≥5m、明火≥10m、回火防止器）、有害气体监测及通风降尘（禁用“有限空间/受限空间”术语）、"
              "施工排水与防汛、高处作业与脚手架（附现行规范风速停工阈值）、作业票、机械安全、应急消防物品、人机料法环验证、危大旁站与停复工双控条件。"
              + ug_note
          ),
        },
        {
            "id": "03-5_2-schedule-guarantee",
            "heading": "## 5.2 工期保证措施",
            "instruction": (
                "固定设 7 个三级节：`### 5.2.1 施工准备措施`、`### 5.2.2 组织保证措施`、"
                "`### 5.2.3 管理保证措施`、`### 5.2.4 技术保证措施`、`### 5.2.5 设备保证措施`、"
                "`### 5.2.6 物资保证措施`、`### 5.2.7 后勤保障措施`。起止日期与总工期严格锁定第三章表 3.1-1，无实据不编假节点。"
            ),
        },
        {
            "id": "04-5_3-civilized-site",
            "heading": "## 5.3 文明施工保证措施",
            "instruction": "依据项目安全文明要求与现行安全标志标准，写明检查考评、洗车槽、定置摆放、危大公告牌、警示标志与人机分流。",
        },
        {
            "id": "05-5_4-quality-guarantee",
            "heading": "## 5.4 质量保障措施",
            "instruction": (
                "固定设 `### 5.4.1 质量保障体系` 与 `### 5.4.2 质量保证措施`（三检制、样板引路、试验复试、质量追溯、"
                "并紧扣第四章实际工序写出质量通病预防措施，严禁照抄第四章已无的无关工艺）。"
            ),
        },
        {
            "id": "06-5_5-env-water-conservation",
            "heading": "## 5.5 环境保护和水土保持控制措施",
            "instruction": (
                "固定设 8 个三级节：`### 5.5.1 大气污染的防治措施`、`### 5.5.2 噪声污染的防治措施`、"
                "`### 5.5.3 固体废物的防治措施`、`### 5.5.4 危险废物处置措施`（按现行危废贮存标准防渗暂存、贴标识、台账、持证联单转移，严禁掩埋/填埋/就地焚烧）、"
                "`### 5.5.5 林木、植被保护措施`、`### 5.5.6 生活污废水处理措施`、`### 5.5.7 生产废水处理措施`（达标循环回用、严禁外排）、`### 5.5.8 水土保持措施`。"
            ),
        },
        {
            "id": "07-5_6-seasonal",
            "heading": "## 5.6 季节性施工措施",
            "instruction": (
                "严格对照第三章进度起止月份及第一章气象条件精准部署（如旱季防火大风、雨季防洪排涝、高温防暑或冬季防冻）；"
                "进度未跨冬季时不得套用大体积混凝土冬期保温措施，进度待定时按全年主要季节条件简述启动触发条件。"
            ),
        },
    ]


def _build_ch6_blueprint(project_profile: Dict[str, Any]) -> List[Dict[str, str]]:
    ug_rule = "单条隧洞/单个掌子面同时作业人员严禁超过 9 人（按 6～9 人管控）。" if project_profile.get("is_underground") else "当前为地面工程，严禁套用地下单掌子面限员 9 人条款。"
    return [
        {
            "id": "01-6_1-staff",
            "heading": "## 6.1 施工管理及作业人员",
            "instruction": (
                "输出 `**表6.1-1 施工管理人员配置及职责分工表**`（序号|岗位职务|姓名|人数|主要管理职责分工|备注）和 "
                "`**表6.1-2 作业人员配置及分工表**`（序号|工种|人数|主要作业内容及分工|备注）；人数汇总须与第三章 3.4 节严格相等。"
                "原件无实名花名册时姓名填“待项目部进场核定”，严禁编造假姓名。" + ug_rule
            ),
        },
        {
            "id": "02-6_2-special-certs",
            "heading": "## 6.2 专职安全管理人员及特种作业人员配置计划",
            "instruction": (
                "覆盖第四章实际涉及的全部特种工种，输出 `**表6.2-1 专职安全管理人员及特种作业人员配置表**`"
                "（序号|岗位/特种工种类别|配置人数|持证要求|姓名/操作证编号|备注；合计行去重闭合）和 "
                "`**表6.2-2 对应工种安全职责**`（序号|工种|职责）。无证书原件时证号与到期日写“待进场报验核查原件”，严禁编造假证号。"
            ),
        },
        {
            "id": "03-6_3-cert-mgmt",
            "heading": "## 6.3 特种作业人员管理要求",
            "instruction": "按国家特种作业人员管理规定写 4～6 条可执行的持证进场、审证复核、定期复审、违章退出与岗前安全交底管理要求。",
        },
    ]


def _build_ch7_blueprint(ch4_h2_list: List[str]) -> List[Dict[str, str]]:
    crafts = "、".join(ch4_h2_list[:8]) if ch4_h2_list else "第四章实际分部分项"
    return [
        {
            "id": "01-7_1-acceptance-stds",
            "heading": "## 7.1 验收标准",
            "instruction": (
                f"按第四章实际专业分部（{crafts}）聚合设 `### 7.1.1～7.1.K` 小节；每节给出 1 张量化验收表，"
                "表头含 `项类（主控/一般）| 检验项目 | 质量标准及允许偏差 | 检验方法 | 检验数量/频次 | 依据标准及条号/技术要求文号`；"
                "明确 H/W 停检点属性，只引本次检索核实且现行有效的标准，未给原文数值处标“待设计确认”并入 issues，严禁凭记忆编数。"
            ),
        },
        {
            "id": "02-7_2-acceptance-proc",
            "heading": "## 7.2 验收人员及程序",
            "instruction": (
                "明确三检制、监理验收与危大工程完工联合验收程序；依据现行危大工程安全管理规定，"
                "**必须由施工总承包单位组织**建设、勘察、设计、监理、监测等相关单位负责人联合验收（**严禁写由建设单位组织验收**）。"
                "附参与验收人员表、流程步骤、现场验收合格牌挂牌要求及归档资料清单。"
            ),
        },
    ]


def _build_ch8_blueprint(project_profile: Dict[str, Any]) -> List[Dict[str, str]]:
    gas_rule = "严禁出现“有限空间/受限空间”术语，缺氧与中毒按有害气体监测与通风处置。"
    top_risk = "按地下开挖塌方/爆破/突水风险置顶" if project_profile.get("is_underground") else "按本项目高处坠落/起重吊装/触电/基坑边坡/有害气体/环境泄漏风险置顶"
    return [
        {
            "id": "01-8_1_3-org-duties",
            "heading": "## 8.1 目的",
            "instruction": (
                "依次写出 `## 8.1 目的`、`## 8.2 应急救援组织机构`（按项目实际层级设应急办公室与各工作组）和 "
                "`## 8.3 应急组织机构的职责`（含组长/副组长/各工作组职责 + `**表8.3-1 应急组织内部通讯录**`："
                "应急机构/分组|应急职务|岗位职务|姓名|联系电话|备注；**姓名列严禁填部门名**，未知填“待进场核定”/“/”）。"
            ),
        },
        {
            "id": "02-8_4-scenarios",
            "heading": "## 8.4 应急事件及应急措施",
            "instruction": (
                f"输出 `## 8.4 应急事件及应急措施`，{top_risk}，分 `### 8.4.1～8.4.N`，"
                "每项写清主要环节、先期控制、处置流程与严禁盲目施救要求。" + gas_rule
            ),
        },
        {
            "id": "03-8_5_8-hosp-supplies",
            "heading": "## 8.5 生产安全事故的紧急处置措施",
            "instruction": (
                "依次写出：`## 8.5 生产安全事故的紧急处置措施`（现场保护、法定上报程序 + `**表8.5-1 外部应急联络电话表**`："
                "序号|单位（部门）名称|应急联系电话|备注）、`## 8.6 现场救治`（CPR、止血固定搬运）、"
                "`## 8.7 救援医院信息`（**仅列定点救治医院/卫生院名称、电话、行车路线，严禁填政府局办**，无真实电话标`/`）、"
                "`## 8.8 应急物资`（日常检查维护要求 + `**表8.8-1 应急物资配置表**`：序号|物资类别/应急物资及装备名称|规格型号|单位|配备数量|存放地点|责任部门/保管人）。"
            ),
        },
    ]


def _extract_ch4_h2s(ch_dir: Path) -> List[str]:
    p4 = ch_dir / "04-process.md"
    if not p4.is_file():
        return []
    out = []
    for ln in p4.read_text(encoding="utf-8", errors="ignore").splitlines():
        s = ln.strip()
        if s.startswith("## "):
            out.append(re.sub(r"^##\s+", "", s))
    return out


def _extract_ch4_8_headings(ch_dir: Path) -> List[str]:
    out: List[str] = []
    for cno in (4, 5, 6, 7, 8):
        fn = "04-process.md" if cno == 4 else CH5_10_FILES[cno][0]
        p = ch_dir / fn
        if not p.is_file():
            continue
        for ln in p.read_text(encoding="utf-8", errors="ignore").splitlines():
            s = ln.strip()
            if s.startswith(("## ", "### ")):
                out.append(re.sub(r"^#{2,3}\s+", "", s)[:50])
    return out


def _build_ch9_deterministic_check_table(md_text: str) -> Tuple[str, int, int]:
    """Deterministically build/sync `表9.3-2 强制性条文执行检查表` 1:1 from `表9.2-1` (strictly inside `## 9.2`)."""
    parts = re.split(r"^##\s+9\.2\b", md_text, maxsplit=1, flags=re.MULTILINE)
    if len(parts) < 2:
        return md_text, 0, 0
    seg92_full = re.split(r"^##\s+9\.3\b", parts[1], maxsplit=1, flags=re.MULTILINE)[0]
    parsed_rows: List[Tuple[str, str, str, str, str]] = []
    in_tbl = False
    for ln in seg92_full.splitlines():
        st = ln.strip()
        if not st.startswith("|"):
            if in_tbl and parsed_rows:
                break
            in_tbl = False
            continue
        cells = [c.strip() for c in st.strip("|").split("|")]
        if not in_tbl:
            hdr = "".join(cells)
            if "条文号" in hdr and ("规范" in hdr or "标准" in hdr) and len(cells) >= 4:
                in_tbl = True
            continue
        if set("".join(cells)) <= set("-: "):
            continue
        if len(cells) >= 4:
            seq = cells[0]
            std = cells[1]
            clause = cells[2]
            content = cells[3]
            loc = cells[4] if len(cells) >= 5 else "待核"
            parsed_rows.append((seq, std, clause, content, loc))

    if not parsed_rows:
        return md_text, 0, 0

    new_tbl_lines = [
        "**表9.3-2 强制性条文执行检查表**",
        "",
        "| 序号 | 规范名称及编号 | 条文号 | 强制性条文要求 | 对应章节 | 执行情况/检查结论 |",
        "|---:|---|---|---|---|---|",
    ]
    for idx, (_seq, std, clause, content, loc) in enumerate(parsed_rows, 1):
        new_tbl_lines.append(f"| {idx} | {std} | {clause} | {content} | {loc} | 施工过程逐项检查签认 |")
    new_tbl_block = "\n".join(new_tbl_lines)

    # Replace any existing 表9.3-2 block cleanly so it is ALWAYS 1:1 synced and never pre-filled 合格
    pat = re.compile(
        r"(?:\*\*表\s*9\.3-2[^*\n]*\*\*\s*\n+)?\|[^\n]*强制性条文[^\n]*执行[^\n]*\|\s*\n(?:\|[^\n]*\|\s*\n)+",
        re.MULTILINE,
    )
    if pat.search(md_text):
        updated = pat.sub(new_tbl_block + "\n", md_text, count=1)
        return updated, len(parsed_rows), len(parsed_rows)
    # Insert before ### 9.3.2 if present, otherwise append at end
    m_932 = re.search(r"^###\s+9\.3\.2\b", md_text, re.MULTILINE)
    if m_932:
        updated = md_text[: m_932.start()].rstrip() + "\n\n" + new_tbl_block + "\n\n" + md_text[m_932.start() :]
    else:
        updated = md_text.rstrip() + "\n\n" + new_tbl_block + "\n"
    return updated, len(parsed_rows), len(parsed_rows)


def _fetch_mandatory_rag_clauses(
    ch_dir: Path,
    rag_url: str,
    as_of_date: str,
    active_libs: List[str],
    ch4_h2_list: List[str],
) -> Tuple[str, List[str]]:
    """Query live `rag-go` for mandatory clauses relevant to active cited standards & Ch4 crafts."""
    cited: set = set()
    for fn in ("01-overview.md", "03-construction-plan.md", "04-process.md", "05-guarantee.md", "07-acceptance.md"):
        p = ch_dir / fn
        if p.is_file():
            for m in base_runner.STD_CODE_RE.finditer(p.read_text(encoding="utf-8", errors="ignore")):
                cited.add(re.sub(r"\s+", " ", m.group(0)).strip())
    queries = ["强制性条文 施工安全 脚手架 起重 临时用电", "GB 55 通用规范 强制性工程建设规范"]
    for h2 in ch4_h2_list[:4]:
        clean = re.sub(r"^\d+\.\d+\s*", "", h2)
        if clean:
            queries.append(f"{clean} 强制性条文 强条")
    # Also fetch mandatory text for GB 55xxx codes explicitly cited in Ch1-Ch8
    for c in sorted(cited):
        if re.match(r"^GB\s*55\d{3}", c):
            queries.append(f"{c} 强制性条文")
    rag_txt, r_codes = base_runner.format_rag_snippets(queries[:8], rag_url, as_of_date, active_libs)
    return rag_txt, sorted(cited | set(r_codes))


def _build_ch10_attachment_inventory(
    catalog: Dict[str, Any],
    run_dir: Path,
    schedule_json: Optional[Path],
) -> str:
    """Build honest `[报审合卷附原件]` inventory without leaking internal hash filenames or `.json` names."""
    embedded_caps: List[str] = []
    for fn in ("01-overview.md", "03-construction-plan.md", "04-process.md"):
        mp = run_dir / "chapters" / fn
        if not mp.is_file():
            continue
        for m in re.finditer(r"^!\[(图[^\]]+)\]\(", mp.read_text(encoding="utf-8", errors="ignore"), re.MULTILINE):
            embedded_caps.append(m.group(1).strip())
    design_docs = []
    for f in catalog.get("files") or []:
        if f.get("superseded_by"):
            continue
        rel = str(f.get("rel") or "")
        if any(rel.lower().endswith(ext) for ext in (".dwg", ".dxf", ".pdf", ".xlsx", ".docx")):
            design_docs.append(Path(rel).name[:80])
    payload = {
        "embedded_figures_in_word": embedded_caps,
        "external_files_requiring_bundle_attachment": design_docs[:45],
        "has_schedule_source_file": bool(schedule_json and schedule_json.is_file()),
        "note": "严禁在正文中写入任何内部文件名、英文下划线变量名或哈希编号（例如图片文件名或 JSON 文件名）；引用进度来源请用中文“项目施工进度计划”，引用嵌图只写图号与图名。",
    }
    return json.dumps(payload, ensure_ascii=False, indent=2)


def validate_ch5_10(ch_dir: Path) -> Dict[str, Any]:
    """Deterministic Bureau 14 compliance checks for Chapters 5-10 (zero hardcoding)."""
    issues: List[Dict[str, str]] = []
    stats: Dict[str, Any] = {}

    for cno, (fn, _) in CH5_10_FILES.items():
        p = ch_dir / fn
        if not p.is_file():
            issues.append({"chapter": str(cno), "severity": "HARD", "code": "MISSING_FILE", "detail": fn})
            continue
        txt = p.read_text(encoding="utf-8", errors="ignore")
        if "卤代烷" in txt and "严禁" not in txt and "禁止" not in txt and "不得" not in txt:
            issues.append({"chapter": str(cno), "severity": "HARD", "code": "HALON_EXTINGUISHER", "detail": fn})
        if cno == 5 and _HAZWASTE_BAD_RE.search(txt):
            issues.append({"chapter": "5", "severity": "HARD", "code": "HAZWASTE_LANDFILL_OR_BURN", "detail": "危废出现掩埋/填埋/就地焚烧表述"})
        if cno == 7 and re.search(r"由?\s*建设单位\s*组织[^。\n]{0,12}(?:危大|联合|完工)?验收", txt):
            issues.append({"chapter": "7", "severity": "HARD", "code": "OWNER_ORGANIZES_ACCEPTANCE", "detail": "危大联合验收不得写由建设单位组织"})
        if cno == 8:
            if "有限空间" in txt or "受限空间" in txt:
                issues.append({"chapter": "8", "severity": "HARD", "code": "CONFINED_SPACE_TERM", "detail": "电力/水电工程禁用“有限空间/受限空间”术语"})
            # Check 8.7 hospital section does not list government bureaus
            m_87 = re.search(r"##\s+8\.7\b(.*?)(?=\n##\s+8\.8\b|\Z)", txt, re.S)
            if m_87 and _GOV_BUREAU_RE.search(m_87.group(1)):
                issues.append({"chapter": "8", "severity": "HARD", "code": "GOV_BUREAU_IN_HOSPITALS", "detail": "8.7 救援医院信息混入了政府局办"})
            # Check 表8.3-1 name column does not contain department names
            in_83 = False
            name_col = -1
            for ln in txt.splitlines():
                st = ln.strip()
                if not st.startswith("|"):
                    in_83 = False
                    continue
                cells = [c.strip() for c in st.strip("|").split("|")]
                if not in_83 and "应急职务" in st and "姓名" in st:
                    in_83 = True
                    name_col = next((i for i, c in enumerate(cells) if "姓名" in c), -1)
                    continue
                if in_83 and set("".join(cells)) <= set("-: "):
                    continue
                if in_83 and 0 <= name_col < len(cells) and _DEPT_NAME_RE.search(cells[name_col]):
                    issues.append({"chapter": "8", "severity": "WARN", "code": "DEPT_IN_NAME_COL", "detail": f"表8.3-1 姓名列疑似填部门名: {cells[name_col]}"})
        if cno == 9:
            parts92 = re.split(r"^##\s+9\.2\b", txt, maxsplit=1, flags=re.MULTILINE)
            seg92_raw = parts92[1] if len(parts92) > 1 else ""
            parts93 = re.split(r"^##\s+9\.3\b", seg92_raw, maxsplit=1, flags=re.MULTILINE)
            seg92 = parts93[0]
            seg93 = parts93[1] if len(parts93) > 1 else ""
            c92 = len(re.findall(r"^\|\s*\d+\s*\|", seg92, re.MULTILINE))
            m_932 = re.search(r"\*\*表\s*9\.3-2[^\n]*\*\*(.*?)(?=\n###\s+9\.3\.2|\Z)", seg93, re.S)
            blk932 = m_932.group(1) if m_932 else ""
            c932 = len(re.findall(r"^\|\s*\d+\s*\|", blk932, re.MULTILINE))
            stats["ch9_rows_92_vs_932"] = [c92, c932]
            if c92 != c932:
                issues.append({"chapter": "9", "severity": "HARD", "code": "CH9_ROW_MISMATCH", "detail": f"表9.2-1({c92}) 与 表9.3-2({c932}) 行数不一致"})
            if blk932 and _FORBIDDEN_PREFILL_RE.search(blk932):
                issues.append({"chapter": "9", "severity": "HARD", "code": "CH9_PREFILLED_PASS", "detail": "表9.3-2 存在提前预填“合格”"})
        if cno == 10:
            for ln in txt.splitlines():
                if "[已附]" in ln and re.search(r"\.(?:pdf|dwg|dxf|xlsx|docx)\b", ln, re.I):
                    issues.append({"chapter": "10", "severity": "HARD", "code": "FAKE_ATTACHED_FLAG", "detail": ln.strip()[:80]})
    return {"ok": not any(x["severity"] == "HARD" for x in issues), "issues": issues, "stats": stats}


def run_chapters_5_to_10(
    title: str,
    as_of_date: str,
    project_profile: Dict[str, Any],
    catalog: Dict[str, Any],
    file_prompt_rows: List[Dict[str, Any]],
    file_map: Dict[str, Dict[str, Any]],
    shared_facts_brief: str,
    vc_brief: str,
    run_dir: Path,
    rag_url: str,
    active_libs: List[str],
    base_url: str,
    api_key: str,
    model: str,
    concurrency: int,
    resume: bool,
    pick_sources_fn: Callable[..., List[Dict[str, Any]]],
    run_dual_section_fn: Callable[..., Dict[str, Any]],
    assemble_chapter_fn: Callable[..., Dict[str, Any]],
    extract_digest_fn: Callable[..., str],
    schedule_json: Optional[Path] = None,
    calcs_receipt_path: Optional[Path] = None,
) -> Dict[str, Any]:
    """Generate Chapters 5-10 using the V13 dual-channel pipeline (call BEFORE final Ch2 closure!)."""
    ch_dir = run_dir / "chapters"
    ch4_digest = extract_digest_fn(ch_dir / "04-process.md", max_chars=4800)
    ch3_digest = extract_digest_fn(ch_dir / "03-construction-plan.md", max_chars=3600)
    ch1_digest = extract_digest_fn(ch_dir / "01-overview.md", max_chars=3000)
    ch4_h2_list = _extract_ch4_h2s(ch_dir)

    out_summary: Dict[str, Any] = {}
    base_ctx = f"### 第一章摘要\n{ch1_digest[:2200]}\n\n### 第三章进度与资源摘要\n{ch3_digest[:2400]}\n\n### 第四章施工工艺摘要\n{ch4_digest[:3200]}"

    # Wave 2: Ch5, Ch6, Ch7, Ch8
    wave2_specs: Dict[int, List[Dict[str, str]]] = {
        5: _build_ch5_blueprint(project_profile),
        6: _build_ch6_blueprint(project_profile),
        7: _build_ch7_blueprint(ch4_h2_list),
        8: _build_ch8_blueprint(project_profile),
    }

    for cno in (5, 6, 7, 8):
        _, h1_title = CH5_10_FILES[cno]
        ch_title = h1_title.lstrip("# ").strip()
        ch_out = run_dir / f"ch{cno}"
        ch_out.mkdir(parents=True, exist_ok=True)
        spec_p = ch_out / f"ch{cno}_spec.json"
        if resume and spec_p.is_file():
            secs = json.loads(spec_p.read_text(encoding="utf-8"))
        else:
            secs = pick_sources_fn(
                cno, ch_title, title, as_of_date,
                file_prompt_rows, file_map, shared_facts_brief,
                base_ctx[:2600], wave2_specs[cno], base_url, api_key, model,
            )
            spec_p.write_text(json.dumps(secs, ensure_ascii=False, indent=2), encoding="utf-8")
        with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, min(concurrency, len(secs)))) as ex:
            futs = [
                ex.submit(
                    run_dual_section_fn, sec, ch_title, title, as_of_date,
                    shared_facts_brief, vc_brief, base_ctx,
                    active_libs, rag_url, base_url, api_key, model, ch_out, resume,
                )
                for sec in secs
            ]
            for f in concurrent.futures.as_completed(futs):
                print(f"[CH{cno}]", json.dumps(f.result(), ensure_ascii=False), flush=True)
        out_summary[str(cno)] = assemble_chapter_fn(cno, secs, ch_out, run_dir, rag_url, as_of_date)
        print(f"[CH{cno}_ASSEMBLED]", json.dumps(out_summary[str(cno)], ensure_ascii=False), flush=True)

    # Wave 3: Ch9 (live mandatory clauses + deterministic 1:1 表9.3-2 sync)
    ch9_out = run_dir / "ch9"
    ch9_out.mkdir(parents=True, exist_ok=True)
    mand_rag_txt, _all_codes = _fetch_mandatory_rag_clauses(ch_dir, rag_url, as_of_date, active_libs, ch4_h2_list)
    real_secs_list = _extract_ch4_8_headings(ch_dir)
    cited_gb55 = sorted(
        {
            re.sub(r"\s+", " ", m.group(0)).strip()
            for fn in ("01-overview.md", "03-construction-plan.md", "04-process.md", "05-guarantee.md", "07-acceptance.md", "08-emergency.md")
            if (ch_dir / fn).is_file()
            for m in re.finditer(r"GB\s*55\d{3}-\d{4}", (ch_dir / fn).read_text(encoding="utf-8", errors="ignore"))
        }
    )
    gb55_line = "、".join(cited_gb55) if cited_gb55 else "（按实际检索结果收录）"
    ch9_ctx = (
        f"### 前序章节已引全文强制通用规范（表9.2-1 必须逐部覆盖至少一条具体条文号，严禁写“全文”！）\n{gb55_line}\n\n"
        "### 第 4～8 章真实小节号清单（表9.2-1 落实章节必须从此选取）\n"
        + "\n".join(f"- {h}" for h in real_secs_list[:60])
        + f"\n\n### 实时 rag-go 强制性条文检索原文（严禁编造条号或收入废止/推荐性条文）\n{mand_rag_txt[:6500]}"
    )
    ch9_bp = [
        {
            "id": "01-9_1-duties",
            "heading": "## 9.1 职责分工",
            "instruction": "明确项目经理、总工、质量/安全部门及作业队在强条宣贯、实施与检查中的责任。",
        },
        {
            "id": "02-9_2_3-mandatory-table",
            "heading": "## 9.2 强制性条文识别",
            "instruction": (
                "输出 `## 9.2 强制性条文识别`（1～2 句导语 + `**表9.2-1 强制性条文识别表**`："
                "序号|规范名称及编号|条文号|强制性条文内容|落实章节，**一条具体条文独立一行，条文号必须是数字条号如 3.4.6，严禁写“全文”或打包多条！** 仅收上方检索原文已核实且现行有效的真强条，并逐部覆盖前序章节已引的 GB 55xxx 通用规范）"
                "和 `## 9.3 工程施工强制性条文执行`（含 `### 9.3.1 强制性条文检查` + `**表9.3-1 强制性条文执行检查人员表**`："
                "部门|姓名|岗位|联系电话|备注，以及 `### 9.3.2 不符合强条的处置措施`；表9.3-2 会由程序与表9.2-1 确定性 1:1 同步生成且结论固定填 `施工过程逐项检查签认`）。"
            ),
        },
    ]
    ch9_secs = pick_sources_fn(
        9, "第九章 强制性条文识别及执行", title, as_of_date,
        file_prompt_rows, file_map, shared_facts_brief,
        ch9_ctx[:2500], ch9_bp, base_url, api_key, model,
    )
    (ch9_out / "ch9_spec.json").write_text(json.dumps(ch9_secs, ensure_ascii=False, indent=2), encoding="utf-8")
    for sec in ch9_secs:
        print("[CH9]", json.dumps(
            run_dual_section_fn(
                sec, "第九章 强制性条文识别及执行", title, as_of_date,
                shared_facts_brief, vc_brief, ch9_ctx,
                active_libs, rag_url, base_url, api_key, model, ch9_out, resume,
            ),
            ensure_ascii=False,
        ), flush=True)
    out_summary["9"] = assemble_chapter_fn(9, ch9_secs, ch9_out, run_dir, rag_url, as_of_date)
    # Deterministic 1:1 sync of 表9.3-2 on BOTH formal & review files
    for base_d in (ch_dir, run_dir / "chapters_review"):
        p9 = base_d / CH5_10_FILES[9][0]
        if p9.is_file():
            synced, c92, c932 = _build_ch9_deterministic_check_table(p9.read_text(encoding="utf-8"))
            p9.write_text(synced, encoding="utf-8")
            if base_d == ch_dir:
                out_summary["9"]["sync_932"] = {"rows_92": c92, "rows_932": c932}
    print("[CH9_ASSEMBLED]", json.dumps(out_summary["9"], ensure_ascii=False), flush=True)

    # Wave 3: Ch10 (honest [报审合卷附原件] + calcs_receipt.json grounding)
    ch10_out = run_dir / "ch10"
    ch10_out.mkdir(parents=True, exist_ok=True)
    calcs_txt = "（未提供 calcs_receipt.json：相关风水电/结构/吊装计算书若无原件验算依据，须如实写“待复算/待复核”并记入 issues，严禁编造计算数值或写“满足要求”。）"
    c_rcp = calcs_receipt_path if (calcs_receipt_path and calcs_receipt_path.is_file()) else (run_dir / "calcs_receipt.json")
    if c_rcp.is_file():
        calcs_txt = c_rcp.read_text(encoding="utf-8", errors="ignore")[:6000]
    inv_txt = _build_ch10_attachment_inventory(catalog, run_dir, schedule_json)
    ch10_ctx = f"{base_ctx[:2200]}\n\n### 附件与已嵌图真实盘点\n{inv_txt}\n\n### 计算回执 calcs_receipt\n{calcs_txt}"
    ch10_bp = [
        {
            "id": "01-10_1-drawings-list",
            "heading": "## 10.1 相关施工图纸及附件清单",
            "instruction": (
                "列出设计蓝图清单、本方案已嵌图清单、进度横道图、证书核验附件与计算书索引。表格单元格严禁填写“同上”！"
                "外部 PDF/DWG/XLSX/DOCX 原件未物理嵌入 Word 正文时**统一标注 `[报审合卷附原件]`，严禁虚标 `[已附]`**；仅已嵌进正文 `figures/` 的图片可标 `[正文已嵌图]`。"
            ),
        },
        {
            "id": "02-10_2-utility-calcs",
            "heading": "## 10.2 施工供风、供水、供电、通风及排水计算书",
            "instruction": (
                "仅按本项目实际需要的临时公用系统编写（地面无爆破工程不强写供风与地下通风计算）；"
                "若有 calcs_receipt 计算结果则完整照录公式、参数与判据；缺少实测计算输入时诚实写“待复算”并记入 issues，严禁编造数字。"
            ),
        },
        {
            "id": "03-10_3-struct-lifting-calcs",
            "heading": "## 10.3 临时结构受力及起重吊装安全计算书",
            "instruction": (
                "针对本项目涉及的脚手架/支模/钢构/起重吊装工况给出荷载与复核表；"
                "无原件计算书或原件计算存在异常时一律标“待复核”并记入 issues，严禁无据写“满足要求”或压低吊车吨位。"
            ),
        },
    ]
    ch10_secs = pick_sources_fn(
        10, "第十章 计算书及相关施工图纸", title, as_of_date,
        file_prompt_rows, file_map, shared_facts_brief,
        ch10_ctx[:2500], ch10_bp, base_url, api_key, model,
    )
    (ch10_out / "ch10_spec.json").write_text(json.dumps(ch10_secs, ensure_ascii=False, indent=2), encoding="utf-8")
    for sec in ch10_secs:
        print("[CH10]", json.dumps(
            run_dual_section_fn(
                sec, "第十章 计算书及相关施工图纸", title, as_of_date,
                shared_facts_brief, vc_brief, ch10_ctx,
                active_libs, rag_url, base_url, api_key, model, ch10_out, resume,
            ),
            ensure_ascii=False,
        ), flush=True)
    out_summary["10"] = assemble_chapter_fn(10, ch10_secs, ch10_out, run_dir, rag_url, as_of_date)
    print("[CH10_ASSEMBLED]", json.dumps(out_summary["10"], ensure_ascii=False), flush=True)

    val_rep = validate_ch5_10(ch_dir)
    (run_dir / "ch5_10_validation.json").write_text(json.dumps(val_rep, ensure_ascii=False, indent=2), encoding="utf-8")
    return {"chapters": out_summary, "validation": val_rep}


__all__ = [
    "CH5_10_FILES",
    "validate_ch5_10",
    "run_chapters_5_to_10",
    "_build_ch9_deterministic_check_table",
]
