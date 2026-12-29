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
from typing import Any, Callable, Dict, List, Optional, Set, Tuple

import run_ch4_v11_ab as base_runner
import run_ch4_v13_proto as v13_ch4
import verify_standards_and_clauses as std_verify

CH5_10_FILES: Dict[int, Tuple[str, str]] = {
    5: ("05-guarantee.md", "# 第五章 施工安全保证措施"),
    6: ("06-management.md", "# 第六章 施工管理及作业人员配备和分工"),
    7: ("07-acceptance.md", "# 第七章 验收要求"),
    8: ("08-emergency.md", "# 第八章 应急处置措施"),
    9: ("09-mandatory.md", "# 第九章 强制性条文识别及执行"),
    10: ("10-drawings-calcs.md", "# 第十章 计算书及相关施工图纸"),
}

_FORBIDDEN_PREFILL_RE = re.compile(r"(?:检查合格|签认合格|已合格|验收合格|全部合格|已落实合格)")
_GOV_BUREAU_RE = re.compile(r"(?:应急管理局|安监局|住建局|水利局|交通局|政府办|区政府|县政府|市政府)")
_DEPT_NAME_RE = re.compile(r"(?:项目部|工程部|安全部|质量部|物资部|综合部|办公室|工区|班组|救援队)$")
_HAZWASTE_BAD_RE = re.compile(r"(?:危险废物|危废)[^。\n]{0,24}(?:掩埋|填埋|就地焚烧)")
_CH9_CLAUSE_NO_RE = re.compile(r"^\d+(?:\.\d+){1,4}$")
_CH9_BAD_SEP_RE = re.compile(r"[/、～~,，]")
_CH9_SEC_REF_RE = re.compile(r"\b([4-8]\.\d+(?:\.\d+){0,2})\b")
_CH9_DEFAULT_ELEMENT = "待开工前技术交底明确现场核查要点"
_CH9_DEFAULT_EVIDENCE = "过程检查记录及影像资料"
_CH9_SYNC_CONCLUSION = "施工过程逐项检查签认"
_CH9_HAS_CLAUSE_BODY_RE = re.compile(r"(?<!\d)\d+\.\d+\.\d+\s*[\u4e00-\u9fff]")
_CH9_TBL922_SPLIT_RE = re.compile(r"(?m)^(?:#{2,4}\s+|[-*]\s+|\*\*)?表\s*9\.2-2\b")
_CH9_TBL921_CAP_RE = r"^(?:#{2,4}\s+|[-*]\s+|\*\*)?表\s*9\.2-1[^\n]*"
_CH9_TBL932_CAP_RE = r"^(?:#{2,4}\s+|[-*]\s+|\*\*)?表\s*9\.3-2[^\n]*"
_CH9_TBL911_CAP_RE = r"^(?:#{2,4}\s+|[-*]\s+|\*\*)?表\s*9\.1-1[^\n]*"
_CH9_INDIVIDUAL_ROLE_RE = re.compile(r"(?:项目经理|项目总工|总工程师|安全总监|负责人|队长|专工)$")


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


def _extract_ch4_8_heading_numbers(ch_dir: Path) -> Set[str]:
    nums: Set[str] = set()
    for h in _extract_ch4_8_headings(ch_dir):
        m = re.match(r"^([4-8]\.\d+(?:\.\d+){0,2})\b", h.strip())
        if m:
            nums.add(m.group(1))
    return nums


def _build_ch9_scope_guard(project_profile: Dict[str, Any]) -> str:
    """Build scope guard purely from structured project_profile booleans (zero hardcoding)."""
    guards: List[str] = []
    if not project_profile.get("is_underground"):
        guards.append("当前为地面工程：严禁收入地下洞室围岩变形、喷护面、爆破散烟、掌子面限员等无关条款。")
    if not project_profile.get("has_blasting"):
        guards.append("当前无爆破作业：9.1 与 9.2 严禁写入预裂孔、钻爆、盲炮、爆破振速、雷管或炸药库等无关内容或放样限差。")
    if not project_profile.get("needs_dismantling"):
        guards.append("当前无临建/拌合站拆除复垦工程：不收入无关拆除复垦条款。")
    if not project_profile.get("needs_scaffolding"):
        guards.append("当前无专项脚手架工程：不强塞无关脚手架或载人吊笼条款。")
    if not project_profile.get("needs_lifting"):
        guards.append("当前无起重吊装作业：不强塞无关起重吊装条款。")
    guards.append("严禁收入与本工程无关的料堆起拱、载人吊笼、生活区弃渣场滑塌或群体性食物中毒等跨场景模板条款。")
    return "\n".join(f"- {g}" for g in guards)


_CH9_SINGLE_CLAUSE_WRAP_RE = re.compile(r"^\s*第?\s*(\d+(?:\.\d+){1,4})\s*条?(?:\s*(第\s*\d+\s*款))?\s*$")


def _normalize_ch9_clause_cell(raw: str) -> Tuple[str, str]:
    """Normalize `第2.3.1条` -> (`2.3.1`, ''), `第3.3.4条第4款` -> (`3.3.4`, '第4款').

    Leaves bundled/vague strings (e.g. `3.4.6、3.4.7`, `全文`) untouched so validators still catch them.
    """
    s = str(raw or "").strip()
    if not s or _CH9_BAD_SEP_RE.search(s):
        return s, ""
    m = _CH9_SINGLE_CLAUSE_WRAP_RE.match(s)
    if not m:
        return s, ""
    return m.group(1), (m.group(2) or "").replace(" ", "")


def _extract_table_by_caption(text: str, caption_re: str) -> Tuple[Optional[Tuple[int, int]], List[str], List[List[str]]]:
    """Locate a markdown table immediately following a matching caption line.

    Iterates through all matches so prose sentences starting with `表9.3-2与...` are skipped
    and only a real caption directly followed by a Markdown `|` table is matched.
    """
    for m_cap in re.finditer(caption_re, text, re.MULTILINE):
        nl_pos = text.find("\n", m_cap.end())
        pos = len(text) if nl_pos == -1 else nl_pos + 1
        lines = text[pos:].splitlines(True)
        off = pos
        tbl_start: Optional[int] = None
        tbl_end: Optional[int] = None
        raw_rows: List[str] = []
        matched = True
        for ln in lines:
            st = ln.strip()
            if tbl_start is None:
                if not st:
                    off += len(ln)
                    continue
                if st.startswith("|"):
                    tbl_start = off
                    raw_rows.append(st)
                    off += len(ln)
                    continue
                matched = False
                break
            if st.startswith("|"):
                raw_rows.append(st)
                off += len(ln)
                tbl_end = off
            else:
                break
        if not matched or tbl_start is None or not raw_rows:
            continue
        if tbl_end is None:
            tbl_end = off
        hdr: List[str] = []
        data_rows: List[List[str]] = []
        for r_i, st in enumerate(raw_rows):
            cells = [c.strip() for c in st.strip("|").split("|")]
            if any("-" in c for c in cells) and set("".join(cells)) <= set("-: "):
                continue
            if r_i == 0 or not hdr:
                hdr = cells
            else:
                data_rows.append(cells)
        return (m_cap.start(), tbl_end), hdr, data_rows
    return None, [], []


def _norm_key_pair(std_cell: str, clause_cell: str) -> Tuple[str, str]:
    sc = re.sub(r"\s+", "", str(std_cell or "").upper()).replace("－", "-").replace("—", "-").replace("–", "-")
    m_code = base_runner.STD_CODE_RE.search(str(std_cell or ""))
    if m_code:
        sc = std_verify.norm_code(m_code.group(0))
    return (sc, re.sub(r"\s+", "", str(clause_cell or "")))


def _sanitize_field_cell(val: str, fallback: str) -> str:
    s = re.sub(r"\s+", " ", str(val or "").strip())
    if not s or s == _CH9_SYNC_CONCLUSION or _FORBIDDEN_PREFILL_RE.search(s):
        return fallback
    return s


def _normalize_ch9_official_titles(
    md_text: str,
    rag_url: str,
    as_of_date: str,
    sector: str = "",
    known_titles: Optional[Dict[str, str]] = None,
) -> Tuple[str, int]:
    """Align `《...》` titles in Ch9 markdown tables to authoritative `rag-go` `lifecycle_records`."""
    if not md_text:
        return md_text, 0
    official: Dict[str, str] = {}
    for k, v in (known_titles or {}).items():
        nc = std_verify.norm_code(k)
        nm = str(v or "").strip()
        if nc and nm:
            official[nc] = nm
    try:
        resp = std_verify.call_check_batch(rag_url, [std_verify.strip_comments(md_text)], as_of_date, sector=sector, timeout=25)
        for rec in resp.get("lifecycle_records") or []:
            if not isinstance(rec, dict):
                continue
            nc = std_verify.norm_code(rec.get("standard_code") or "")
            nm = str(rec.get("standard_name") or "").strip()
            if nc and nm:
                official[nc] = nm
    except Exception:
        pass
    if not official:
        return md_text, 0

    replaced = 0
    out_lines: List[str] = []
    for ln in md_text.splitlines():
        st = ln.strip()
        if not st.startswith("|") or "《" not in st or "》" not in st:
            out_lines.append(ln)
            continue
        cells = st.split("|")
        changed = False
        for i in range(1, len(cells) - 1):
            c = cells[i]
            if "《" not in c or "》" not in c:
                continue
            m_code = base_runner.STD_CODE_RE.search(c)
            if not m_code:
                continue
            nc = std_verify.norm_code(m_code.group(0))
            off_name = official.get(nc)
            if not off_name:
                continue
            m_bt = re.search(r"《([^》]+)》", c)
            if not m_bt:
                continue
            cur_name = m_bt.group(1).strip()
            if cur_name != off_name:
                # Only replace the single standard-name book-title adjacent to the code
                cells[i] = c[:m_bt.start(1)] + off_name + c[m_bt.end(1):]
                replaced += 1
                changed = True
        out_lines.append("|".join(cells) if changed else ln)
    return "\n".join(out_lines) + ("\n" if md_text.endswith("\n") else ""), replaced


def _build_contract_brief_from_ch2_ch9(ch_dir: Path) -> str:
    """Extract locked active standards (Ch2) & mandatory clauses (Ch9) as hard input for Ch5-8/Ch10."""
    parts: List[str] = []
    p2 = ch_dir / "02-basis.md"
    if p2.is_file():
        t2 = std_verify.strip_comments(p2.read_text(encoding="utf-8", errors="ignore"))
        codes_lines: List[str] = []
        for rows in std_verify.parse_markdown_tables(t2):
            hdr = "".join(rows[0])
            if "标准" in hdr and ("编号" in hdr or "名称" in hdr):
                for r in rows[1:65]:
                    row_txt = " ".join(c.strip() for c in r[1:] if c.strip())
                    if row_txt:
                        codes_lines.append(f"- {row_txt[:100]}")
        if codes_lines:
            parts.append(
                "### 第2章已锁定现行有效标准白名单（本章只准从此清单及第9章强条中引用标准，严禁自行编造或引用未核验/废止标准！）\n"
                + "\n".join(codes_lines[:55])
            )
    p9 = ch_dir / CH5_10_FILES[9][0]
    if p9.is_file():
        t9 = std_verify.strip_comments(p9.read_text(encoding="utf-8", errors="ignore"))
        parts92 = re.split(r"^##\s+9\.2\b", t9, maxsplit=1, flags=re.MULTILINE)
        seg92 = re.split(r"^##\s+9\.3\b", parts92[1], maxsplit=1, flags=re.MULTILINE)[0] if len(parts92) > 1 else ""
        seg92_stat = _CH9_TBL922_SPLIT_RE.split(seg92, maxsplit=1)[0]
        _, h92, r92 = _extract_table_by_caption(seg92_stat, _CH9_TBL921_CAP_RE)
        if h92 and r92:
            i_std = next((i for i, h in enumerate(h92) if "规范" in h or "标准" in h), 1)
            i_cls = next((i for i, h in enumerate(h92) if "条文号" in h), 2)
            i_txt = next((i for i, h in enumerate(h92) if any(k in h for k in ("内容", "要求", "强条"))), 3)
            items: List[str] = []
            for r in r92[:45]:
                sc = r[i_std].strip() if i_std < len(r) else ""
                cn = r[i_cls].strip() if i_cls < len(r) else ""
                tx = re.sub(r"\s+", " ", r[i_txt].strip())[:95] if i_txt < len(r) else ""
                if sc and cn:
                    items.append(f"- {sc} 第{cn}条：{tx}")
            if items:
                parts.append(
                    "### 第9章已锁定法定强制性条文契约（第5～8章措施/人员/验收/应急必须逐条对应落实）\n"
                    + "\n".join(items)
                )
    return "\n\n".join(parts)


def _backfill_ch9_target_sections(md_text: str, ch_dir: Path) -> Tuple[str, int]:
    """Deterministically backfill `落实章节` in `表9.2-1` against real Ch4-8 headings after Ch5-8 exist."""
    sec_candidates: List[Tuple[str, Set[str]]] = []
    valid_secs: Set[str] = set()
    for cno in (4, 5, 6, 7, 8):
        fn = "04-process.md" if cno == 4 else CH5_10_FILES[cno][0]
        p = ch_dir / fn
        if not p.is_file():
            continue
        txt = p.read_text(encoding="utf-8", errors="ignore")
        cur_num = ""
        cur_buf: List[str] = []
        for ln in txt.splitlines():
            s = ln.strip()
            m_h = re.match(r"^#{2,3}\s+([4-8]\.\d+(?:\.\d+){0,2})\b(.*)$", s)
            if m_h:
                if cur_num:
                    sec_candidates.append((cur_num, std_verify.extract_cjk_bigrams(" ".join(cur_buf)[:1800])))
                cur_num = m_h.group(1)
                valid_secs.add(cur_num)
                cur_buf = [m_h.group(2), m_h.group(2)]
            elif cur_num and len(cur_buf) < 18:
                cur_buf.append(s)
        if cur_num:
            sec_candidates.append((cur_num, std_verify.extract_cjk_bigrams(" ".join(cur_buf)[:1800])))
    if not sec_candidates:
        return md_text, 0

    parts = re.split(r"^##\s+9\.2\b", md_text, maxsplit=1, flags=re.MULTILINE)
    if len(parts) < 2:
        return md_text, 0
    m_92 = re.search(r"^##\s+9\.2\b", md_text, re.MULTILINE)
    if not m_92:
        return md_text, 0
    seg92_stat = _CH9_TBL922_SPLIT_RE.split(re.split(r"^##\s+9\.3\b", parts[1], maxsplit=1, flags=re.MULTILINE)[0], maxsplit=1)[0]
    span_rel, h92, r92 = _extract_table_by_caption(seg92_stat, _CH9_TBL921_CAP_RE)
    if span_rel is None or not h92 or not r92:
        return md_text, 0
    i_txt = next((i for i, h in enumerate(h92) if any(k in h for k in ("内容", "要求", "强条"))), -1)
    i_loc = next((i for i, h in enumerate(h92) if any(k in h for k in ("落实", "章节"))), -1)
    if i_txt < 0 or i_loc < 0:
        return md_text, 0

    fixed = 0
    abs_s = m_92.end() + span_rel[0]
    abs_e = m_92.end() + span_rel[1]
    cap_line = md_text[abs_s:abs_e].splitlines()[0].strip()
    new_lines = [
        cap_line,
        "",
        "| " + " | ".join(h92) + " |",
        "|" + "|".join("---:" if "序号" in h else "---" for h in h92) + "|",
    ]
    for r in r92:
        cells = list(r)
        while len(cells) < len(h92):
            cells.append("")
        loc_val = cells[i_loc].strip()
        refs = [m.group(1) for m in _CH9_SEC_REF_RE.finditer(loc_val)]
        has_valid = bool(refs) and all(rf in valid_secs for rf in refs)
        if not has_valid:
            clause_bg = std_verify.extract_cjk_bigrams(cells[i_txt])
            best_num = sec_candidates[0][0]
            best_score = -1
            for snum, sbg in sec_candidates:
                sc = len(clause_bg & sbg)
                if sc > best_score:
                    best_score = sc
                    best_num = snum
            cells[i_loc] = best_num
            fixed += 1
        new_lines.append("| " + " | ".join(cells[:len(h92)]) + " |")
    updated = md_text[:abs_s] + "\n".join(new_lines) + md_text[abs_e:]
    return updated, fixed


def _build_ch9_deterministic_check_table(md_text: str) -> Tuple[str, int, int]:
    """Deterministically normalize `表9.2-1` clause IDs & sync 8-col `表9.3-2` 1:1.

    - Normalizes `第2.3.1条` -> `2.3.1` (and `第3.3.4条第4款` -> `3.3.4` + `（第4款）` note in text)
      inside BOTH `表9.2-1` and `表9.3-2`, while leaving bundled/vague clause strings untouched.
    - Uses `_extract_table_by_caption()` (skips prose sentences like `表9.3-2与...`) so duplicate
      `表9.3-2` tables cannot occur, and harvests LLM `执行要素` / `检查方法` / `相关资料` from
      either split (`规范名称及编号` + `条文号`) or merged (`条文编号`) headers.
    """
    parts = re.split(r"^##\s+9\.2\b", md_text, maxsplit=1, flags=re.MULTILINE)
    if len(parts) < 2:
        return md_text, 0, 0
    seg92_full = re.split(r"^##\s+9\.3\b", parts[1], maxsplit=1, flags=re.MULTILINE)[0]
    seg92_stat = _CH9_TBL922_SPLIT_RE.split(seg92_full, maxsplit=1)[0]
    t92_span_rel, h92, r92 = _extract_table_by_caption(seg92_stat, _CH9_TBL921_CAP_RE)
    if not h92:
        for _cap, rows in std_verify.parse_markdown_tables_with_caption(seg92_stat):
            hdr_j = "".join(rows[0])
            if "条文号" in hdr_j and ("规范" in hdr_j or "标准" in hdr_j):
                h92, r92 = rows[0], rows[1:]
                break
    if not h92 or not r92:
        return md_text, 0, 0

    i_std = next((i for i, h in enumerate(h92) if "规范" in h or "标准" in h), -1)
    i_code = next((i for i, h in enumerate(h92) if ("编号" in h or "标准号" in h) and i != i_std), -1)
    i_cls = next((i for i, h in enumerate(h92) if "条文号" in h), -1)
    i_txt = next((i for i, h in enumerate(h92) if any(k in h for k in ("内容", "要求", "强条"))), -1)
    i_loc = next((i for i, h in enumerate(h92) if any(k in h for k in ("落实", "章节"))), -1)
    if i_std < 0 or i_cls < 0:
        return md_text, 0, 0

    parsed_rows: List[Tuple[str, str, str, str]] = []
    seen_keys: Set[Tuple[str, str]] = set()
    clause_norm_changed = False
    for cells in r92:
        std_name = cells[i_std].strip() if i_std < len(cells) else ""
        std_code = cells[i_code].strip() if 0 <= i_code < len(cells) else ""
        std = f"{std_name} {std_code}".strip() if std_code and std_code not in std_name else (std_name or std_code)
        raw_clause = cells[i_cls].strip() if i_cls < len(cells) else ""
        clause, sub_item = _normalize_ch9_clause_cell(raw_clause)
        if clause != raw_clause:
            clause_norm_changed = True
        content = cells[i_txt].strip() if 0 <= i_txt < len(cells) else ""
        if sub_item and sub_item not in content:
            content = f"（{sub_item}）{content}"
        loc = cells[i_loc].strip() if (0 <= i_loc < len(cells) and cells[i_loc].strip()) else "待核"
        if not (std or clause or content):
            continue
        key = _norm_key_pair(std, clause)
        if key in seen_keys:
            continue
        seen_keys.add(key)
        parsed_rows.append((std, clause, content, loc))

    if not parsed_rows:
        return md_text, 0, 0

    # Rebuild 表9.2-1 in place if any clause IDs were normalized from 第X.Y.Z条 -> X.Y.Z
    working_md = md_text
    if clause_norm_changed and t92_span_rel is not None:
        m_92 = re.search(r"^##\s+9\.2\b", md_text, re.MULTILINE)
        if m_92:
            abs_s = m_92.end() + t92_span_rel[0]
            abs_e = m_92.end() + t92_span_rel[1]
            cap_line = md_text[abs_s:abs_e].splitlines()[0].strip()
            t92_lines = [
                cap_line,
                "",
                "| 序号 | 规范名称及编号 | 条文号 | 强制性条文内容 | 落实章节 |",
                "|---:|---|---|---|---|",
            ]
            for idx, (std, clause, content, loc) in enumerate(parsed_rows, 1):
                t92_lines.append(f"| {idx} | {std} | {clause} | {content} | {loc} |")
            working_md = md_text[:abs_s] + "\n".join(t92_lines) + "\n" + md_text[abs_e:]

    existing_span, ex_hdr, ex_rows = _extract_table_by_caption(working_md, _CH9_TBL932_CAP_RE)
    extra_map: Dict[Tuple[str, str], Tuple[str, str]] = {}
    if ex_hdr and ex_rows:
        j_std = next((i for i, h in enumerate(ex_hdr) if "规范" in h or "标准" in h), -1)
        j_code = next((i for i, h in enumerate(ex_hdr) if ("编号" in h or "标准号" in h) and i != j_std), -1)
        j_cls = next((i for i, h in enumerate(ex_hdr) if "条文号" in h), -1)
        j_merged = next((i for i, h in enumerate(ex_hdr) if "条文编号" in h), -1)
        j_elem = next((i for i, h in enumerate(ex_hdr) if "执行要素" in h or "核查要点" in h), -1)
        j_meth = next((i for i, h in enumerate(ex_hdr) if "检查方法" in h or "核查方法" in h), -1)
        j_evid = next((i for i, h in enumerate(ex_hdr) if "相关资料" in h or "留痕" in h or "凭证" in h), -1)
        j_dept = next((i for i, h in enumerate(ex_hdr) if "签认部门" in h or "责任部门" in h), -1)
        for r in ex_rows:
            if j_std >= 0 and j_cls >= 0 and max(j_std, j_cls) < len(r):
                sc_raw = r[j_std] + (" " + r[j_code] if 0 <= j_code < len(r) else "")
                c_norm, _ = _normalize_ch9_clause_cell(r[j_cls])
                k = _norm_key_pair(sc_raw, c_norm)
            elif j_merged >= 0 and j_merged < len(r):
                merged = r[j_merged].strip()
                m_c = re.search(r"(\d+(?:\.\d+){1,4})", re.sub(r"(?:GB|DL|NB|JGJ|CJJ|SL|JTG)(?:/T)?\s*[\d./]+-\d{4}", "", merged))
                k = _norm_key_pair(merged, m_c.group(1) if m_c else "")
            else:
                continue
            elem = _sanitize_field_cell(r[j_elem], _CH9_DEFAULT_ELEMENT) if 0 <= j_elem < len(r) else _CH9_DEFAULT_ELEMENT
            if 0 <= j_meth < len(r):
                meth = _sanitize_field_cell(r[j_meth], "")
                if meth and meth not in elem and elem != _CH9_DEFAULT_ELEMENT:
                    elem = f"{elem}（{meth}）"
            evid = _sanitize_field_cell(r[j_evid], _CH9_DEFAULT_EVIDENCE) if 0 <= j_evid < len(r) else _CH9_DEFAULT_EVIDENCE
            if 0 <= j_dept < len(r):
                dept = _sanitize_field_cell(r[j_dept], "")
                if dept and dept not in evid and evid != _CH9_DEFAULT_EVIDENCE:
                    evid = f"{evid}（{dept}）"
            extra_map[k] = (elem, evid)

    new_tbl_lines = [
        "**表9.3-2 强制性条文执行检查表**",
        "",
        "| 序号 | 规范名称及编号 | 条文号 | 强制性条文要求 | 对应章节 | 执行要素 | 执行情况/检查结论 | 相关资料 |",
        "|---:|---|---|---|---|---|---|---|",
    ]
    for idx, (std, clause, content, loc) in enumerate(parsed_rows, 1):
        key = _norm_key_pair(std, clause)
        elem, evid = extra_map.get(key, (_CH9_DEFAULT_ELEMENT, _CH9_DEFAULT_EVIDENCE))
        new_tbl_lines.append(
            f"| {idx} | {std} | {clause} | {content} | {loc} | {elem} | {_CH9_SYNC_CONCLUSION} | {evid} |"
        )
    new_tbl_block = "\n".join(new_tbl_lines) + "\n"

    if existing_span is not None:
        s_idx, e_idx = existing_span
        updated = working_md[:s_idx] + new_tbl_block + "\n" + working_md[e_idx:].lstrip("\n")
        return updated, len(parsed_rows), len(parsed_rows)
    pat = re.compile(
        r"(?:\*\*表\s*9\.3-2[^*\n]*\*\*[^\n]*\n+)?\|[^\n]*强制性条文[^\n]*(?:执行|检查结论)[^\n]*\|\s*\n(?:\|[^\n]*\|\s*\n?)+",
        re.MULTILINE,
    )
    if pat.search(working_md):
        updated = pat.sub(new_tbl_block + "\n", working_md, count=1)
        return updated, len(parsed_rows), len(parsed_rows)
    m_932 = re.search(r"^###\s+9\.3\.2\b", working_md, re.MULTILINE)
    if m_932:
        updated = working_md[: m_932.start()].rstrip() + "\n\n" + new_tbl_block + "\n" + working_md[m_932.start() :]
    else:
        updated = working_md.rstrip() + "\n\n" + new_tbl_block
    return updated, len(parsed_rows), len(parsed_rows)


_INDUSTRY_ALLOWED_PREFIXES: Dict[str, Tuple[str, ...]] = {
    "pumped_storage_power": ("GB", "GBZ", "DL", "NB", "AQ", "XF", "HJ"),
    "hydropower": ("GB", "GBZ", "DL", "NB", "AQ", "XF", "HJ"),
    "water_conservancy": ("GB", "GBZ", "SL", "DL", "NB", "AQ", "XF", "HJ"),
    "transport": ("GB", "GBZ", "JTG", "JT", "AQ", "XF", "HJ"),
    "highway": ("GB", "GBZ", "JTG", "JT", "AQ", "XF", "HJ"),
    "municipal": ("GB", "GBZ", "CJJ", "JGJ", "AQ", "XF", "HJ"),
    "construction": ("GB", "GBZ", "JGJ", "CJJ", "AQ", "XF", "HJ"),
}
_INDUSTRY_OTHER_LIB_TOKENS: Dict[str, Tuple[str, ...]] = {
    "pumped_storage_power": ("公路", "铁路", "桥梁", "机场", "海港"),
    "hydropower": ("公路", "铁路", "桥梁", "机场", "海港"),
    "highway": ("水电", "水利", "核电", "机场"),
    "transport": ("水电", "水利", "核电", "机场"),
}


def _select_ch9_libraries(rag_url: str, active_libs: List[str], industry: str = "") -> List[str]:
    """Keep controlled statutory libraries INCLUDING `红线安全库` (all GB 55xxx live there!).

    Non-standard docs (enterprise redlines, regulatory notices) are filtered at chunk level via
    `standard_category in ("national", "industry")`, NOT by blacklisting library names.
    """
    controlled = std_verify.get_controlled_libraries(rag_url)
    base_libs = [lb for lb in active_libs if lb in controlled] if active_libs else list(controlled)
    if not base_libs:
        base_libs = controlled or list(active_libs)
    bad_tokens = _INDUSTRY_OTHER_LIB_TOKENS.get((industry or "").strip().lower(), ())
    stat_libs = [
        lb for lb in base_libs
        if ("工法" not in lb and "图纸" not in lb and "模板" not in lb and not any(tok in lb for tok in bad_tokens))
    ]
    return stat_libs or base_libs


def _is_industry_allowed_std(
    std_code: str,
    industry: str,
    blocked_res: List[re.Pattern],
) -> bool:
    """Strictly enforce SSOT blockedPatterns and industry prefixes (no cited_codes backdoor)."""
    if not std_code:
        return False
    for rx in blocked_res:
        if rx.search(std_code):
            return False
    nc = std_verify.norm_code(std_code)
    allowed = _INDUSTRY_ALLOWED_PREFIXES.get((industry or "").strip().lower())
    if not allowed:
        return True
    m_pref = re.match(r"^([A-Z]+)", nc)
    pref = m_pref.group(1) if m_pref else ""
    return pref in allowed


def _std_priority_tier(
    nc: str,
    meta: Dict[str, Any],
    cited_in_core: Set[str],
    partially_repealed_ncs: Set[str],
    industry: str,
) -> Tuple[int, str]:
    """Rank purely by rag-go structured metadata (zero hardcoded standard codes)."""
    bf = str(meta.get("binding_force") or "").strip().lower()
    auth = str(meta.get("authority_tier") or "").strip().upper()
    if bf == "mandatory_full" or auth == "L0_REDLINE":
        return (0, nc)
    if nc in partially_repealed_ncs:
        return (3, nc)
    cat = str(meta.get("standard_category") or "").strip().lower()
    m_pref = re.match(r"^([A-Z]+)", nc)
    pref = m_pref.group(1) if m_pref else ""
    ind_prefs = set(_INDUSTRY_ALLOWED_PREFIXES.get((industry or "").strip().lower(), ())) - {"GB", "GBZ", "AQ", "XF", "HJ"}
    if cat == "industry" and pref in ind_prefs:
        return (1, nc)
    if nc in cited_in_core:
        return (1, nc)
    return (2, nc)


def _rag_keyword_search(
    rag_url: str,
    query: str,
    libs: List[str],
    top_k: int = 8,
    timeout: int = 20,
) -> List[Dict[str, Any]]:
    try:
        res = std_verify.http_post_json(
            f"{rag_url.rstrip('/')}/api/v1/retriever",
            {
                "message": query,
                "selected_libraries": libs,
                "search_mode": "keyword",
                "enable_rerank": False,
                "text_top_k": top_k,
            },
            timeout=timeout,
        )
        return list(res.get("text_matches") or [])
    except Exception as exc:
        print(f"[CH9_RAG_QUERY_ERR] q={query[:32]} err={type(exc).__name__}: {exc}", flush=True)
        return []


def _format_ch9_snippet_line(m: Dict[str, Any], tag: str, warn_prefix: str = "", max_len: int = 620) -> str:
    sc = str(m.get("standard_code") or "").strip()
    lib = str(m.get("library_name") or "").strip()
    pg_raw = m.get("page_start")
    if not pg_raw:
        pref = m.get("page_ref")
        pg_raw = pref.get("page") if isinstance(pref, dict) else pref
    fl = str(m.get("binding_force_label") or m.get("binding_force") or "").strip()
    sec_p = str(m.get("section_path") or "").strip()
    snip = re.sub(r"\s+", " ", str(m.get("snippet") or "").strip())
    meta = " | ".join(x for x in (tag, sc, fl, lib, f"p.{pg_raw}" if pg_raw else "", sec_p[:40]) if x)
    return f"- [{meta}]{warn_prefix} {snip[:max_len]}"


def _fetch_mandatory_rag_clauses(
    ch_dir: Path,
    rag_url: str,
    as_of_date: str,
    active_libs: List[str],
    ch4_h2_list: List[str],
    project_profile: Optional[Dict[str, Any]] = None,
    industry: str = "",
) -> Dict[str, Any]:
    """Build balanced, live `rag-go`-verified mandatory & industry-control clause packets (zero hardcoding)."""
    prof = project_profile or {}
    sector = std_verify.INDUSTRY_TO_SECTOR.get((industry or "").strip().lower(), "")
    libs = _select_ch9_libraries(rag_url, active_libs, industry=industry)
    blocked_res = [
        re.compile(bp["pattern"], re.IGNORECASE)
        for bp in v13_ch4.load_industry_blocked_patterns(industry or "pumped_storage_power")
    ]

    ch_texts: List[str] = []
    core_texts: List[str] = []
    for fn in (
        "01-overview.md",
        "03-construction-plan.md",
        "04-process.md",
        "05-guarantee.md",
        "06-management.md",
        "07-acceptance.md",
        "08-emergency.md",
        "10-drawings-calcs.md",
    ):
        p = ch_dir / fn
        if p.is_file():
            clean = std_verify.strip_comments(p.read_text(encoding="utf-8", errors="ignore"))
            ch_texts.append(clean)
            if fn in ("04-process.md", "05-guarantee.md", "07-acceptance.md"):
                core_texts.append(clean)

    mandatory_stds: Dict[str, Dict[str, Any]] = {}
    recommended_stds: Dict[str, Dict[str, Any]] = {}
    repealed_map: Dict[str, Set[str]] = {}
    fully_overridden_codes: Set[str] = set()
    blocked_codes: Set[str] = set()
    abolished_subrefs: List[str] = []
    cited_codes: Set[str] = set()
    cited_in_core: Set[str] = set()
    override_targets: Set[str] = set()
    batch_resp: Dict[str, Any] = {}

    if ch_texts:
        try:
            batch_resp = std_verify.call_check_batch(rag_url, ch_texts, as_of_date, sector=sector, timeout=35)
            cited_codes = {std_verify.norm_code(x) for x in (batch_resp.get("extracted_codes") or []) if str(x).strip()}
        except Exception as exc:
            print(f"[CH9_CHECK_BATCH_WARN] {exc}", flush=True)
    if core_texts:
        try:
            core_resp = std_verify.call_check_batch(rag_url, core_texts, as_of_date, sector=sector, timeout=25)
            cited_in_core = {std_verify.norm_code(x) for x in (core_resp.get("extracted_codes") or []) if str(x).strip()}
        except Exception:
            cited_in_core = set(cited_codes)

    for key in ("abolished_alerts", "scope_mismatch_alerts"):
        for al in batch_resp.get(key) or []:
            if isinstance(al, dict):
                ac = std_verify.norm_code(al.get("standard_code") or al.get("code") or "")
                if ac:
                    blocked_codes.add(ac)
                msg = str(al.get("alert") or al.get("message") or "").strip()
                if key == "abolished_alerts" and msg and msg not in abolished_subrefs:
                    abolished_subrefs.append(msg[:180])

    for ov in batch_resp.get("redline_override_notices") or []:
        if not isinstance(ov, dict):
            continue
        rc_kind = str(ov.get("risk_class") or "")
        onc = std_verify.norm_code(ov.get("standard_code") or "")
        if rc_kind == "C3_AGING_ACTIVE_REDLINE_OVERRIDE":
            if onc:
                fully_overridden_codes.add(onc)
            for tc in ov.get("override_redline_codes") or []:
                tnc = std_verify.norm_code(tc)
                if tnc:
                    override_targets.add(tnc)
        elif rc_kind == "SIGNED_CLAUSE_REPEAL":
            rcs: Set[str] = set()
            for x in ov.get("repealed_clauses") or []:
                bx = std_verify.normalize_base_clause_no(x)
                if bx:
                    rcs.add(bx)
            if onc and rcs:
                repealed_map.setdefault(onc, set()).update(rcs)
            for mp_txt in ov.get("candidate_clause_mappings") or []:
                for gm in re.findall(r"GB\s*55\d{3}-\d{4}", str(mp_txt)):
                    override_targets.add(std_verify.norm_code(gm))

    for rec in batch_resp.get("lifecycle_records") or []:
        if not isinstance(rec, dict):
            continue
        code = str(rec.get("standard_code") or "").strip()
        nc = std_verify.norm_code(code)
        if not nc or nc in blocked_codes or nc in fully_overridden_codes:
            continue
        if (nc not in cited_codes) and (nc not in override_targets):
            continue
        if not _is_industry_allowed_std(code, industry, blocked_res):
            continue
        if str(rec.get("norm_status") or "").strip().lower() != "active":
            continue
        if str(rec.get("superseded_by") or "").strip():
            continue
        bforce = str(rec.get("binding_force") or "").strip().lower()
        name = str(rec.get("standard_name") or "").strip()
        meta = {
            "code": code,
            "name": name,
            "binding_force": bforce,
            "authority_tier": str(rec.get("authority_tier") or ("L0_REDLINE" if bforce == "mandatory_full" else "")),
            "standard_category": str(rec.get("standard_category") or ""),
        }
        if bforce in ("mandatory", "mandatory_full") and not std_verify.is_recommended_code(code):
            mandatory_stds.setdefault(nc, meta)
        elif bforce == "recommended" and not std_verify.is_full_mandatory_gb55(code):
            recommended_stds.setdefault(nc, meta)

    for tnc in sorted(override_targets):
        if tnc in blocked_codes or tnc in mandatory_stds:
            continue
        m_fmt = re.match(r"^(GB)(\d{5}-\d{4})$", tnc)
        disp = f"{m_fmt.group(1)} {m_fmt.group(2)}" if m_fmt else tnc
        if std_verify.is_full_mandatory_gb55(disp):
            mandatory_stds[tnc] = {
                "code": disp,
                "name": "",
                "binding_force": "mandatory_full",
                "authority_tier": "L0_REDLINE",
                "standard_category": "national",
            }

    disc_queries: List[str] = ["施工现场 供用电 保护导体 严禁 必须", "安全防护 警示标志 临边 严禁 必须"]
    if prof.get("needs_scaffolding"):
        disc_queries.append("脚手架 地基 搭设 拆除 承载力")
    if prof.get("needs_lifting"):
        disc_queries.append("吊装作业 起重机械 风速 临时固定")
    if prof.get("has_excavation"):
        disc_queries.append("基坑开挖 边坡 支护 回填 监测")
    if prof.get("needs_equipment_install") or prof.get("has_grounding"):
        disc_queries.append("接地 保护导体 潮湿 行灯 严禁")
    for h2 in ch4_h2_list[:4]:
        clean = re.sub(r"^\d+\.\d+\s*", "", h2).strip()
        if clean:
            disc_queries.append(f"{clean} 严禁 必须 应")

    seen_chunk_ids: Set[str] = set()
    mand_by_std: Dict[str, List[str]] = {}
    rec_by_std: Dict[str, List[str]] = {}
    partially_repealed_ncs: Set[str] = set(repealed_map.keys())

    def _keep_match(m: Dict[str, Any], target_bucket: str) -> None:
        cid = str(m.get("chunk_id") or "")
        if cid and cid in seen_chunk_ids:
            return
        cat = str(m.get("standard_category") or "").strip().lower()
        if cat not in ("national", "industry"):
            return
        sc = str(m.get("standard_code") or "").strip()
        nc = std_verify.norm_code(sc)
        if not nc or nc in blocked_codes or nc in fully_overridden_codes:
            return
        if not _is_industry_allowed_std(sc, industry, blocked_res):
            return
        if str(m.get("norm_status") or "").strip().lower() != "active":
            return
        if str(m.get("superseded_by") or "").strip():
            return
        snip = str(m.get("snippet") or "")
        if std_verify.is_commentary_chunk(snip, str(m.get("section_path") or ""), str(m.get("text_role") or "")):
            return
        if not _CH9_HAS_CLAUSE_BODY_RE.search(snip):
            return
        r_set = repealed_map.get(nc)
        warn_pfx = ""
        if r_set:
            hit_repealed = sorted({rc for rc in r_set if std_verify.clause_number_regex(rc).search(snip)})
            found_nums = {x for x in re.findall(r"(?<!\d)\d+\.\d+\.\d+(?!\d)", snip)}
            if hit_repealed:
                if not found_nums or found_nums <= set(hit_repealed):
                    return
                warn_pfx = f" [警告：本段内第 {'/'.join(hit_repealed[:5])} 条已废止严禁选用]"
        bforce = str(m.get("binding_force") or "").strip().lower()
        if target_bucket == "mandatory":
            if bforce not in ("mandatory", "mandatory_full") or std_verify.is_recommended_code(sc):
                return
            mandatory_stds.setdefault(
                nc,
                {
                    "code": sc,
                    "name": str(m.get("filename") or "").rsplit(".", 1)[0],
                    "binding_force": bforce,
                    "authority_tier": str(m.get("authority_tier") or ""),
                    "standard_category": cat,
                },
            )
            bucket = mand_by_std.setdefault(nc, [])
            is_core_active = (
                bforce == "mandatory_full"
                or str(m.get("authority_tier") or "").strip().upper() == "L0_REDLINE"
                or nc in cited_in_core
            )
            if len(bucket) >= (6 if is_core_active else 4):
                return
            if r_set and not warn_pfx:
                warn_pfx = " [注：本标部分原强条已废止，须确认选用条文仍属现行强条或改选上位GB 55xxx]"
            bucket.append(_format_ch9_snippet_line(m, "法定强条", warn_prefix=warn_pfx))
        else:
            if bforce != "recommended" or std_verify.is_full_mandatory_gb55(sc):
                return
            bucket = rec_by_std.setdefault(nc, [])
            if len(bucket) >= 3:
                return
            bucket.append(_format_ch9_snippet_line(m, "非强条·内控参照"))
        if cid:
            seen_chunk_ids.add(cid)

    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as ex:
        disc_futs = [ex.submit(_rag_keyword_search, rag_url, q, libs, 10) for q in disc_queries[:10]]
        # Phase 1b: ensure sector-specific industry standards (DL/NB mandatory & recommended) aren't crowded out by GB 55xxx in 红线安全库
        non_l0_libs = [lb for lb in libs if "红线" not in lb]
        if non_l0_libs and len(non_l0_libs) < len(libs):
            for sq in disc_queries[:2]:
                disc_futs.append(ex.submit(_rag_keyword_search, rag_url, sq, non_l0_libs, 8))
        for rnc in sorted(k for k, v in recommended_stds.items() if v.get("standard_category") == "industry")[:4]:
            rcode = recommended_stds[rnc]["code"]
            disc_futs.append(ex.submit(_rag_keyword_search, rag_url, f"{rcode} 严禁 必须 安全", non_l0_libs or libs, 4))
        for fut in concurrent.futures.as_completed(disc_futs):
            for m in fut.result():
                bf = str(m.get("binding_force") or "").strip().lower()
                if bf in ("mandatory", "mandatory_full"):
                    _keep_match(m, "mandatory")
                elif bf == "recommended":
                    _keep_match(m, "recommended")

    ranked_ncs = sorted(
        mandatory_stds.keys(),
        key=lambda k: _std_priority_tier(k, mandatory_stds[k], cited_in_core, partially_repealed_ncs, industry),
    )
    phase2_tasks: List[Tuple[str, str]] = []
    for nc in ranked_ncs[:24]:
        st_m = mandatory_stds[nc]
        tier = _std_priority_tier(nc, st_m, cited_in_core, partially_repealed_ncs, industry)[0]
        target_min = 5 if tier <= 1 else 3
        if len(mand_by_std.get(nc) or []) >= target_min:
            continue
        code = st_m["code"]
        if st_m.get("binding_force") == "mandatory_full":
            phase2_tasks.append((nc, f"{code} 严禁 必须 不得 应"))
            phase2_tasks.append((nc, f"{code} 施工 验收 防护 监测 承载力"))
            if prof.get("needs_scaffolding"):
                phase2_tasks.append((nc, f"{code} 搭设 拆除 地基 荷载 护栏"))
        elif tier == 1:
            phase2_tasks.append((nc, f"{code} 严禁 必须 不得"))
            phase2_tasks.append((nc, f"{code} 保护导体 照明 潮湿 防护 检修"))
        elif tier == 2:
            phase2_tasks.append((nc, f"{code} 严禁 必须 不得"))

    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as ex:
        fut_map = {ex.submit(_rag_keyword_search, rag_url, q, libs, 8): nc for nc, q in phase2_tasks}
        for fut in concurrent.futures.as_completed(fut_map):
            nc = fut_map[fut]
            for m in fut.result():
                if std_verify.norm_code(m.get("standard_code") or "") == nc:
                    _keep_match(m, "mandatory")

    kept_blob = "\n".join(ln for ls in mand_by_std.values() for ln in ls)
    if kept_blob:
        try:
            sub_resp = std_verify.call_check_batch(rag_url, [kept_blob], as_of_date, sector=sector, timeout=25)
            for al in sub_resp.get("abolished_alerts") or []:
                if isinstance(al, dict):
                    msg = str(al.get("alert") or al.get("message") or "").strip()
                    if msg and msg[:180] not in abolished_subrefs:
                        abolished_subrefs.append(msg[:180])
        except Exception:
            pass

    # Resolve authoritative standard_name from rag-go lifecycle_records for all discovered mandatory & recommended codes
    official_titles: Dict[str, str] = {}
    for nc, meta in mandatory_stds.items():
        if meta.get("name"):
            official_titles[nc] = str(meta["name"]).strip()
    for nc, meta in recommended_stds.items():
        if meta.get("name"):
            official_titles[nc] = str(meta["name"]).strip()

    all_rec_ncs = sorted(rec_by_std.keys())
    all_mand_ncs = list(mand_by_std.keys())
    codes_needing_title: List[str] = []
    for nc in all_mand_ncs:
        if not official_titles.get(nc):
            codes_needing_title.append(str(mandatory_stds.get(nc, {}).get("code") or nc))
    for nc in all_rec_ncs:
        if not official_titles.get(nc):
            codes_needing_title.append(str(recommended_stds.get(nc, {}).get("code") or nc))
    if codes_needing_title:
        try:
            title_resp = std_verify.call_check_batch(rag_url, ["\n".join(codes_needing_title)], as_of_date, sector=sector, timeout=25)
            for rec in title_resp.get("lifecycle_records") or []:
                if not isinstance(rec, dict):
                    continue
                rnc = std_verify.norm_code(rec.get("standard_code") or "")
                rnm = str(rec.get("standard_name") or "").strip()
                if rnc and rnm:
                    official_titles[rnc] = rnm
                    if rnc in mandatory_stds and not mandatory_stds[rnc].get("name"):
                        mandatory_stds[rnc]["name"] = rnm
                    if rnc in recommended_stds and not recommended_stds[rnc].get("name"):
                        recommended_stds[rnc]["name"] = rnm
        except Exception:
            pass

    def _std_hdr_with_title(code_disp: str, nc_key: str, label: str) -> str:
        nm = official_titles.get(nc_key, "").strip()
        if nm:
            return f"### {code_disp}《{nm}》（{label}）"
        return f"### {code_disp}（{label}）"

    ranked_with_hits = sorted(
        mand_by_std.keys(),
        key=lambda k: _std_priority_tier(k, mandatory_stds.get(k, {}), cited_in_core, partially_repealed_ncs, industry),
    )
    packed_by_std: Dict[str, List[str]] = {}
    used = 0
    budget = 34000
    for nc in ranked_with_hits:
        st = mandatory_stds.get(nc) or {}
        tier = _std_priority_tier(nc, st, cited_in_core, partially_repealed_ncs, industry)[0]
        if tier >= 3 and len(packed_by_std) >= 12:
            continue
        quota = 3 if tier <= 1 else 1
        pick = mand_by_std[nc][:quota]
        hdr_line = _std_hdr_with_title(str(st.get("code", nc)), nc, str(st.get("binding_force", "mandatory")))
        add_len = len(hdr_line) + 1 + sum(len(x) + 1 for x in pick)
        if used + add_len > budget and packed_by_std:
            continue
        packed_by_std[nc] = list(pick)
        used += add_len
    for nc in ranked_with_hits:
        if nc not in packed_by_std:
            continue
        st = mandatory_stds.get(nc) or {}
        tier = _std_priority_tier(nc, st, cited_in_core, partially_repealed_ncs, industry)[0]
        if tier > 1:
            continue
        for extra in mand_by_std[nc][len(packed_by_std[nc]):]:
            if used + len(extra) + 1 > budget:
                break
            packed_by_std[nc].append(extra)
            used += len(extra) + 1

    mand_lines: List[str] = []
    for nc in ranked_with_hits:
        if nc not in packed_by_std:
            continue
        st = mandatory_stds.get(nc) or {}
        hdr_line = _std_hdr_with_title(str(st.get("code", nc)), nc, str(st.get("binding_force", "mandatory")))
        mand_lines.append("\n".join([hdr_line] + packed_by_std[nc]))

    rec_lines: List[str] = []
    used_r = 0
    for nc in all_rec_ncs:
        if nc not in recommended_stds and len(rec_lines) >= 6:
            continue
        disp_code = str(recommended_stds.get(nc, {}).get("code") or nc)
        hdr_line = _std_hdr_with_title(disp_code, nc, "推荐性·非强条·内控参照")
        block = "\n".join([hdr_line] + rec_by_std[nc][:2])
        if used_r + len(block) > 4500 and rec_lines:
            break
        rec_lines.append(block)
        used_r += len(block) + 1

    cited_gb55_codes = sorted(
        mandatory_stds[k]["code"]
        for k in packed_by_std
        if k in cited_codes and std_verify.is_full_mandatory_gb55(mandatory_stds[k]["code"])
    )
    repealed_summary = [
        f"- {k}: 禁止列入已废止条号 {', '.join(sorted(v))}" for k, v in sorted(repealed_map.items())
    ]
    if fully_overridden_codes:
        repealed_summary.append(f"- 以下标准原强条已被上位规范全数替代，已移出候选：{', '.join(sorted(fully_overridden_codes))}")
    return {
        "libraries_used": libs,
        "mandatory_codes": sorted(mandatory_stds[k]["code"] for k in packed_by_std),
        "cited_gb55_codes": cited_gb55_codes,
        "official_titles": official_titles,
        "all_discovered_mandatory_codes": sorted(mandatory_stds[k]["code"] for k in mandatory_stds),
        "fully_overridden_excluded": sorted(fully_overridden_codes),
        "mandatory_packet": "\n\n".join(mand_lines) or "（实时检索未返回现行法定强制性条文正文，请如实记入 issues，严禁凭记忆编造！）",
        "industry_control_packet": "\n\n".join(rec_lines),
        "repealed_summary": "\n".join(repealed_summary) or "（无 SIGNED_CLAUSE_REPEAL 记录）",
        "abolished_subrefs": "\n".join(f"- {x}" for x in abolished_subrefs[:15]) or "（无）",
        "recommended_codes": sorted(recommended_stds[k]["code"] for k in recommended_stds)[:20],
    }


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
            seg92_stat = _CH9_TBL922_SPLIT_RE.split(parts93[0], maxsplit=1)[0]
            seg93 = parts93[1] if len(parts93) > 1 else ""
            _, h92, rows92 = _extract_table_by_caption(seg92_stat, _CH9_TBL921_CAP_RE)
            _, h932, rows932 = _extract_table_by_caption(seg93, _CH9_TBL932_CAP_RE)
            c92 = len(rows92)
            c932 = len(rows932)
            stats["ch9_rows_92_vs_932"] = [c92, c932]
            if c92 == 0:
                issues.append({"chapter": "9", "severity": "HARD", "code": "CH9_EMPTY_TABLE", "detail": "表9.2-1 强制性条文识别表为空或表题缺失"})
            if c92 != c932:
                issues.append({"chapter": "9", "severity": "HARD", "code": "CH9_ROW_MISMATCH", "detail": f"表9.2-1({c92}) 与 表9.3-2({c932}) 行数不一致"})
            if rows932:
                if not (any("执行要素" in h for h in h932) and any("相关资料" in h for h in h932)):
                    issues.append({"chapter": "9", "severity": "WARN", "code": "CH9_MISSING_CHECK_ELEMENTS", "detail": "表9.3-2 建议补齐“执行要素”和“相关资料”现场留痕栏"})
                ic_res = next((i for i, h in enumerate(h932) if "执行情况" in h or "检查结论" in h), -1)
                ic_elem = next((i for i, h in enumerate(h932) if "执行要素" in h), -1)
                default_elem_cnt = 0
                for r in rows932:
                    if not any(c.strip() for c in r):
                        issues.append({"chapter": "9", "severity": "HARD", "code": "CH9_BLANK_ROW", "detail": "表9.3-2 存在空白行"})
                    elif ic_res >= 0 and ic_res < len(r) and _FORBIDDEN_PREFILL_RE.search(r[ic_res]):
                        issues.append({"chapter": "9", "severity": "HARD", "code": "CH9_PREFILLED_PASS", "detail": f"表9.3-2 提前预填合格: {r[ic_res][:30]}"})
                    if ic_elem >= 0 and ic_elem < len(r) and r[ic_elem].strip() == _CH9_DEFAULT_ELEMENT:
                        default_elem_cnt += 1
                if default_elem_cnt:
                    issues.append({"chapter": "9", "severity": "WARN", "code": "CH9_DEFAULT_CHECK_ELEMENT", "detail": f"表9.3-2 有 {default_elem_cnt} 行执行要素退化为默认占位词"})
            valid_secs = _extract_ch4_8_heading_numbers(ch_dir)
            if h92 and rows92:
                i_cls = next((i for i, h in enumerate(h92) if "条文号" in h), -1)
                i_txt = next((i for i, h in enumerate(h92) if "内容" in h or "要求" in h), -1)
                i_loc = next((i for i, h in enumerate(h92) if "落实" in h or "章节" in h), -1)
                seen_92: Set[Tuple[str, str]] = set()
                for r in rows92:
                    if not any(c.strip() for c in r):
                        issues.append({"chapter": "9", "severity": "HARD", "code": "CH9_BLANK_ROW", "detail": "表9.2-1 存在空白行"})
                        continue
                    cno_val = r[i_cls].strip() if 0 <= i_cls < len(r) else ""
                    if not cno_val or not _CH9_CLAUSE_NO_RE.match(cno_val) or _CH9_BAD_SEP_RE.search(cno_val):
                        issues.append({"chapter": "9", "severity": "HARD", "code": "CH9_VAGUE_CLAUSE_NO", "detail": f"表9.2-1 条文号非单条数字格式: {cno_val}"})
                    std_val = r[1].strip() if len(r) > 1 else ""
                    dup_k = _norm_key_pair(std_val, cno_val)
                    if dup_k in seen_92:
                        issues.append({"chapter": "9", "severity": "HARD", "code": "CH9_DUP_CLAUSE_ROW", "detail": f"表9.2-1 存在重复条文行: {dup_k[0]} {dup_k[1]}"})
                    seen_92.add(dup_k)
                    if 0 <= i_txt < len(r) and std_verify.is_commentary_chunk(r[i_txt]):
                        issues.append({"chapter": "9", "severity": "WARN", "code": "CH9_COMMENTARY_LEAK", "detail": f"表9.2-1 疑似误录条文说明: {cno_val}"})
                    if valid_secs and 0 <= i_loc < len(r):
                        loc_txt = r[i_loc].strip()
                        sec_refs = [m_sr.group(1) for m_sr in _CH9_SEC_REF_RE.finditer(loc_txt)]
                        if not sec_refs:
                            issues.append({"chapter": "9", "severity": "HARD", "code": "CH9_BAD_TARGET_SECTION", "detail": f"落实章节缺少第4～8章精确小节号: {loc_txt}"})
                        else:
                            for sr in sec_refs:
                                if sr not in valid_secs:
                                    issues.append({"chapter": "9", "severity": "HARD", "code": "CH9_BAD_TARGET_SECTION", "detail": f"落实章节 {sr} 未在第4～8章标题中出现"})
            roster_tables = 0
            for _, t_rows in std_verify.parse_markdown_tables_with_caption(txt):
                hdr_join = "".join(t_rows[0])
                if ("姓名" in hdr_join or "人员" in hdr_join) and ("电话" in hdr_join or "联系方式" in hdr_join):
                    roster_tables += 1
            if roster_tables == 0:
                issues.append({"chapter": "9", "severity": "HARD", "code": "CH9_MISSING_PERSONNEL_TABLE", "detail": "第9章缺少唯一的强条检查人员表（表9.3-1）"})
            elif roster_tables > 1 or re.search(r"\*\*表\s*9\.1-2[^*\n]*(?:人员|电话)", txt):
                issues.append({"chapter": "9", "severity": "HARD", "code": "CH9_DUP_PERSONNEL_TABLE", "detail": f"第9章检出 {roster_tables} 张检查人员/联系方式表，仅允许保留唯一的表9.3-1"})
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
    industry: str = "",
    run_ch2_basis_fn: Optional[Callable[[List[int]], Dict[str, Any]]] = None,
) -> Dict[str, Any]:
    """Contract-first V13 pipeline: Ch9 + Ch2 lock standards BEFORE Ch5-8/Ch10 execution, then backfill."""
    ch_dir = run_dir / "chapters"
    ch4_digest = extract_digest_fn(ch_dir / "04-process.md", max_chars=4800)
    ch3_digest = extract_digest_fn(ch_dir / "03-construction-plan.md", max_chars=3600)
    ch1_digest = extract_digest_fn(ch_dir / "01-overview.md", max_chars=3000)
    ch4_h2_list = _extract_ch4_h2s(ch_dir)

    out_summary: Dict[str, Any] = {}
    base_ctx = f"### 第一章摘要\n{ch1_digest[:2200]}\n\n### 第三章进度与资源摘要\n{ch3_digest[:2400]}\n\n### 第四章施工工艺摘要\n{ch4_digest[:3200]}"
    sector = std_verify.INDUSTRY_TO_SECTOR.get((industry or "").strip().lower(), "")

    # ---- Wave A (Contract First): Ch9 (mandatory redlines) -> Ch2 (active standards whitelist) BEFORE Ch5-8/Ch10 ----
    ch9_out = run_dir / "ch9"
    ch9_out.mkdir(parents=True, exist_ok=True)
    mand_pkt_p = ch9_out / "mand_packet.json"
    if resume and mand_pkt_p.is_file():
        mand_pkt = json.loads(mand_pkt_p.read_text(encoding="utf-8"))
    else:
        mand_pkt = _fetch_mandatory_rag_clauses(
            ch_dir, rag_url, as_of_date, active_libs, ch4_h2_list,
            project_profile=project_profile, industry=industry,
        )
        mand_pkt_p.write_text(json.dumps(mand_pkt, ensure_ascii=False, indent=2), encoding="utf-8")
    real_secs_list = _extract_ch4_8_headings(ch_dir)
    scope_guard_txt = _build_ch9_scope_guard(project_profile)
    proj_depts: List[str] = []
    for dept_fn in ("05-guarantee.md", "06-management.md"):
        dp = ch_dir / dept_fn
        if dp.is_file():
            for dm in re.findall(r"(?:综合管理部|工程技术部|质量管理部|安全环保部|质量安全部|技术部|工程部|质量部|安全部|物资部|测量队|办公室|机电部|保障部)", dp.read_text(encoding="utf-8", errors="ignore")):
                if dm not in proj_depts:
                    proj_depts.append(dm)
    ch56_dept_hint = "、".join(proj_depts[:10]) if proj_depts else "（按项目部实际组织机构设定）"
    mand_codes_line = "、".join(mand_pkt["mandatory_codes"]) if mand_pkt["mandatory_codes"] else "（按实时检索核实结果收录）"
    cited_gb55_list = mand_pkt.get("cited_gb55_codes") or []
    cited_gb55_note = (
        f"\n\n### 前序章节已引用的全文强制性通用规范（表9.2-1 必须至少各选 1 条覆盖，严禁漏选！）\n{'、'.join(cited_gb55_list)}"
        if cited_gb55_list
        else ""
    )
    ind_ctrl_note = ""
    if mand_pkt["industry_control_packet"]:
        ind_ctrl_note = (
            "\n\n### 行业现行推荐性安全控制参照条文（非强条·严禁混入表9.2-1！仅可单列为表9.2-2）\n"
            + mand_pkt["industry_control_packet"][:4500]
        )
    sec_hint_block = (
        "### 当前已有第 4 章小节号清单（第 5～8 章尚待按本章强条编写；落实章节先标对应 `4.x.y` 或暂标对应专业章号 `5.1`/`6.2`/`7.1`/`8.4`，第 5～8 章写完后程序将自动确定性回填精确小节号）\n"
        + "\n".join(f"- {h}" for h in real_secs_list[:80])
    )
    ch9_duties_ctx = (
        f"### 本工程范围红线（严禁串入无关场景参数）\n{scope_guard_txt}\n\n"
        f"### 职能部门参考口径（表9.1-1 应优先沿用）\n{ch56_dept_hint}"
    )
    ch9_ctx = (
        f"### 本工程范围红线（严禁串入无关场景条款或参数）\n{scope_guard_txt}\n\n"
        f"### 本次强条正文包已核实覆盖的现行法定强制性标准清单（表9.2-1 须严格从此下方正文逐条选取，严禁超出正文编造条号！书名须逐字照抄标题中的《官方书名》）\n{mand_codes_line}"
        f"{cited_gb55_note}\n\n"
        f"### 已废止原强条及上位替代拦截清单（禁止列入表9.2-1）\n{mand_pkt['repealed_summary']}\n\n"
        f"### 强条原文中若出现下列旧标准内引，必须保留原文逐字内容，并在同一单元格句末加正式括号注记 `（注：条内引用的原 XXX 已被现行 YYY 替代，现场按 YYY 执行）`（禁止只写气泡批注！）\n{mand_pkt['abolished_subrefs']}\n\n"
        f"{sec_hint_block}"
        f"\n\n### 实时 rag-go 核验法定强制性条文正文（已过滤条文说明/目次/公告/废止清单页；严禁编造条号、改写含义或收入推荐性/废止条文）\n{mand_pkt['mandatory_packet'][:34000]}"
        + ind_ctrl_note
    )
    ch9_bp = [
        {
            "id": "01-9_1-duties",
            "heading": "## 9.1 职责分工",
            "instruction": (
                "输出 `## 9.1 职责分工`（按决策层/技术层/管理层/作业层写明项目经理、项目总工程师、各职能部门及作业队在强条识别、标准现行性核验、宣贯交底、检查签认与整改闭环中的职责）"
                "及唯一一张职责表 `**表9.1-1 强制性条文执行职责分工表**`（层级|岗位/部门|主要职责|形成记录）。"
                "**铁律：① 9.1 严禁建立任何检查人员姓名/联系电话表（禁止生成表9.1-2！人员名单统一归口 9.3.1 的表9.3-1）；"
                "② 9.1 严禁照搬施工放样限差、爆破预裂孔或工艺参数，只写强条治理职责！**"
            ),
        },
        {
            "id": "02-9_2_3-mandatory-table",
            "heading": "## 9.2 强制性条文识别",
            "instruction": (
                "输出：\n"
                "1) `## 9.2 强制性条文识别`：1～2 句导语 + `**表9.2-1 强制性条文识别表**`（5 列：`序号|规范名称及编号|条文号|强制性条文内容|落实章节`）。"
                "**硬约束：① 一条具体数字条文独立一行（如 `3.4.6`），严禁写“全文”、严禁打包多条、严禁留空白行或重复条文；"
                "② 仅收上方检索正文已核实且现行有效的法定强制性规范（不含 `/T` 推荐性、不含已废止条文、不含 `[警告：...已废止]` 条号、不含条文说明）；"
                "③ 条文内容须忠实于检索正文，不得凭记忆编造或改写括注；若某条正文内部仍引旧标准号，保留原文并在单元格句末加正式括号注记 `（注：条内引用的原 XXX 已被现行 YYY 替代，现场按 YYY 执行）`；"
                "④ `落实章节` 填写精确小节号（如 `4.3.1`、`5.1`、`7.1`），第 5～8 章写完后程序将做确定性回填！**\n"
                "2) 如上方提供了行业现行推荐性安全控制参照条文，则另起 `**表9.2-2 行业安全控制参照条文表（非强条·内控参照）**`（5 列：`序号|规范名称及编号|条款号|控制要求|落实章节`，明确写明属行业推荐性内控参照而非国家法定强条；无则省略）。\n"
                "3) `## 9.3 工程施工强制性条文执行`：\n"
                "   - `### 9.3.1 强制性条文检查`：写清检查频次与转序要求（**若列出了表9.2-2，须明示：表9.3-2 专用于表9.2-1 法定强条 1:1 备案签认，表9.2-2 行业内控参照条文纳入日常班前交底与第七章工序三检制核查！**）"
                "+ 全章**唯一**的人员表 `**表9.3-1 强制性条文执行检查人员表**`（`部门|姓名|岗位|联系电话|备注`；部门名称须与表9.1-1 一致；已附人员名册原件时如实填写姓名与电话，缺原件才写“待进场任命核定”，禁编假名假号）"
                "+ `**表9.3-2 强制性条文执行检查表**`（8 列：`序号|规范名称及编号|条文号|强制性条文要求|对应章节|执行要素|执行情况/检查结论|相关资料`；每行填写具体可核查的 `执行要素` 与留痕凭证 `相关资料`，`执行情况/检查结论` 统一填 `施工过程逐项检查签认`，严禁预填合格！程序随后将按表9.2-1 做确定性 1:1 同步）。\n"
                "   - `### 9.3.2 不符合强条的处置措施`：按发现停工→整改通知（区分立即/定期/停工整改）→复验销项→返工加固→应急上报→月度汇总写清闭环流程。"
            ),
        },
    ]
    ch9_spec_p = ch9_out / "ch9_spec.json"
    if resume and ch9_spec_p.is_file():
        ch9_secs = json.loads(ch9_spec_p.read_text(encoding="utf-8"))
    else:
        ch9_secs = pick_sources_fn(
            9, "第九章 强制性条文识别及执行", title, as_of_date,
            file_prompt_rows, file_map, shared_facts_brief,
            ch9_duties_ctx + "\n提示：请务必为 02-9_2_3-mandatory-table 匹配项目人员构成/通讯录/任命文件原件，避免表9.3-1 漏填实名！",
            ch9_bp, base_url, api_key, model,
        )
        for s_item in ch9_secs:
            if s_item["id"].startswith("02-"):
                s_item["rag_queries"] = []
        ch9_spec_p.write_text(json.dumps(ch9_secs, ensure_ascii=False, indent=2), encoding="utf-8")
    duties_dept_hint = ""
    ch9_libs = mand_pkt.get("libraries_used") or active_libs
    for sec in ch9_secs:
        if sec["id"].startswith("01-"):
            sec_ctx = ch9_duties_ctx
            sec_budget = 9000
        else:
            sec_ctx = (
                (f"### 表9.1-1 已确立职能部门名称（表9.3-1 部门列须保持一致，勿填个人岗位名）\n{duties_dept_hint}\n\n" if duties_dept_hint else "")
                + ch9_ctx
            )
            sec_budget = 44000
        try:
            res9 = run_dual_section_fn(
                sec, "第九章 强制性条文识别及执行", title, as_of_date,
                shared_facts_brief, vc_brief, sec_ctx,
                ch9_libs, rag_url, base_url, api_key, model, ch9_out, resume,
                extra_context_budget=sec_budget,
            )
        except TypeError:
            res9 = run_dual_section_fn(
                sec, "第九章 强制性条文识别及执行", title, as_of_date,
                shared_facts_brief, vc_brief, sec_ctx,
                ch9_libs, rag_url, base_url, api_key, model, ch9_out, resume,
            )
        print("[CH9]", json.dumps(res9, ensure_ascii=False), flush=True)
        if sec["id"].startswith("01-"):
            p91 = ch9_out / f"{sec['id']}_formal.md"
            if p91.is_file():
                _, h91, r91 = _extract_table_by_caption(p91.read_text(encoding="utf-8", errors="ignore"), _CH9_TBL911_CAP_RE)
                i_dep = next((i for i, h in enumerate(h91) if "岗位" in h or "部门" in h), -1)
                if i_dep >= 0:
                    depts = [
                        r[i_dep].strip()
                        for r in r91
                        if i_dep < len(r) and r[i_dep].strip() and not _CH9_INDIVIDUAL_ROLE_RE.search(r[i_dep].strip())
                    ]
                    if depts:
                        duties_dept_hint = "、".join(dict.fromkeys(depts))
    out_summary["9"] = assemble_chapter_fn(9, ch9_secs, ch9_out, run_dir, rag_url, as_of_date)
    for base_d in (ch_dir, run_dir / "chapters_review"):
        p9 = base_d / CH5_10_FILES[9][0]
        if p9.is_file():
            titled_md, title_fixes = _normalize_ch9_official_titles(
                p9.read_text(encoding="utf-8"), rag_url, as_of_date,
                sector=sector, known_titles=mand_pkt.get("official_titles"),
            )
            synced, c92, c932 = _build_ch9_deterministic_check_table(titled_md)
            p9.write_text(synced, encoding="utf-8")
            if base_d == ch_dir:
                out_summary["9"]["sync_932"] = {"rows_92": c92, "rows_932": c932, "title_fixes": title_fixes}
    print("[CH9_ASSEMBLED]", json.dumps(out_summary["9"], ensure_ascii=False), flush=True)

    if run_ch2_basis_fn is not None:
        out_summary["2"] = run_ch2_basis_fn([1, 3, 4, 9])
        print("[CH2_CONTRACT_LOCKED]", json.dumps(out_summary["2"], ensure_ascii=False), flush=True)

    # ---- Wave B (Grounded Execution): Ch5, Ch6, Ch7, Ch8, Ch10 strictly following Ch2 + Ch9 contract ----
    contract_brief = _build_contract_brief_from_ch2_ch9(ch_dir)
    grounded_ctx = base_ctx + (f"\n\n{contract_brief}" if contract_brief else "")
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
                grounded_ctx[:3000], wave2_specs[cno], base_url, api_key, model,
            )
            spec_p.write_text(json.dumps(secs, ensure_ascii=False, indent=2), encoding="utf-8")
        with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, min(concurrency, len(secs)))) as ex:
            def _run_grounded(sec_item: Dict[str, Any], _ch_title: str = ch_title, _ch_out: Path = ch_out) -> Dict[str, Any]:
                try:
                    return run_dual_section_fn(
                        sec_item, _ch_title, title, as_of_date,
                        shared_facts_brief, vc_brief, grounded_ctx,
                        active_libs, rag_url, base_url, api_key, model, _ch_out, resume,
                        extra_context_budget=18000,
                    )
                except TypeError:
                    return run_dual_section_fn(
                        sec_item, _ch_title, title, as_of_date,
                        shared_facts_brief, vc_brief, grounded_ctx,
                        active_libs, rag_url, base_url, api_key, model, _ch_out, resume,
                    )
            futs = [ex.submit(_run_grounded, sec) for sec in secs]
            for f in concurrent.futures.as_completed(futs):
                print(f"[CH{cno}]", json.dumps(f.result(), ensure_ascii=False), flush=True)
        out_summary[str(cno)] = assemble_chapter_fn(cno, secs, ch_out, run_dir, rag_url, as_of_date)
        print(f"[CH{cno}_ASSEMBLED]", json.dumps(out_summary[str(cno)], ensure_ascii=False), flush=True)

    ch10_out = run_dir / "ch10"
    ch10_out.mkdir(parents=True, exist_ok=True)
    calcs_txt = "（未提供 calcs_receipt.json：相关风水电/结构/吊装计算书若无原件验算依据，须如实写“待复算/待复核”并记入 issues，严禁编造计算数值或写“满足要求”。）"
    c_rcp = calcs_receipt_path if (calcs_receipt_path and calcs_receipt_path.is_file()) else (run_dir / "calcs_receipt.json")
    if c_rcp.is_file():
        calcs_txt = c_rcp.read_text(encoding="utf-8", errors="ignore")[:6000]
    inv_txt = _build_ch10_attachment_inventory(catalog, run_dir, schedule_json)
    ch10_ctx = f"{base_ctx[:2200]}\n\n{contract_brief[:6000]}\n\n### 附件与已嵌图真实盘点\n{inv_txt}\n\n### 计算回执 calcs_receipt\n{calcs_txt}"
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
        ch10_ctx[:2800], ch10_bp, base_url, api_key, model,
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

    # ---- Wave C (Deterministic Backfill): update Ch9 `落实章节` + 1:1 sync `表9.3-2` without rewriting Ch9 ----
    for base_d in (ch_dir, run_dir / "chapters_review"):
        p9 = base_d / CH5_10_FILES[9][0]
        if p9.is_file():
            filled_md, sec_fixes = _backfill_ch9_target_sections(p9.read_text(encoding="utf-8"), ch_dir)
            synced, c92, c932 = _build_ch9_deterministic_check_table(filled_md)
            p9.write_text(synced, encoding="utf-8")
            if base_d == ch_dir:
                out_summary["9"]["backfill_sections"] = sec_fixes
                out_summary["9"]["sync_932"] = {"rows_92": c92, "rows_932": c932}
                print(f"[CH9_SECTION_BACKFILL] fixed={sec_fixes} rows_92={c92} rows_932={c932}", flush=True)

    val_rep = validate_ch5_10(ch_dir)
    (run_dir / "ch5_10_validation.json").write_text(json.dumps(val_rep, ensure_ascii=False, indent=2), encoding="utf-8")
    return {"chapters": out_summary, "validation": val_rep}


__all__ = [
    "CH5_10_FILES",
    "validate_ch5_10",
    "run_chapters_5_to_10",
    "_build_ch9_deterministic_check_table",
    "_backfill_ch9_target_sections",
    "_build_contract_brief_from_ch2_ch9",
    "_normalize_ch9_official_titles",
    "_fetch_mandatory_rag_clauses",
    "_build_ch9_scope_guard",
]
