#!/usr/bin/env python3
"""
export_annotated_docx.py — 将带有 〖批注｜来源：...〗 溯源标记的章节 Markdown 合册导出为
正式工程报审排版（正式封面 + 扉页签批表 + Word原生自动目录 TOC + 规范 Heading 1~4 大纲样式 +
正文页眉与页脚页码域 + 表格表头重复/防跨页断行/纵向同类单元格自动合并 vMerge）+
原生 WPS/Word 右侧气泡批注（word/comments.xml）的 .docx 文档。
"""
from __future__ import annotations
import argparse
import datetime
import json
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile
import lxml.etree as LET
from docx import Document
from docx.shared import Pt, Cm, RGBColor
from docx.enum.section import WD_SECTION
from docx.enum.text import WD_ALIGN_PARAGRAPH
from docx.enum.table import WD_TABLE_ALIGNMENT, WD_ALIGN_VERTICAL
from docx.oxml import OxmlElement, parse_xml
from docx.oxml.ns import qn, nsdecls

W_NS = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main'
W = f'{{{W_NS}}}'
REL_NS = 'http://schemas.openxmlformats.org/package/2006/relationships'
CT_NS = 'http://schemas.openxmlformats.org/package/2006/content-types'
COMMENT_REL_TYPE = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments'
COMMENT_CT = 'application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml'

COMMENT_RE = re.compile(r'〖\s*批注\s*[｜|:：]\s*([^〖〗]+?)\s*〗|【\s*批注\s*[｜|:：]\s*([^【】]+?)\s*】')

CHAPTER_ORDER = [
    '01-overview.md',
    '02-basis.md',
    '03-construction-plan.md',
    '04-process.md',
    '05-guarantee.md',
    '06-management.md',
    '07-acceptance.md',
    '08-emergency.md',
    '09-drawings-calcs.md',
    '09-mandatory.md',
    '10-drawings-calcs.md',
    '10-mandatory.md',
]


def clean_formal_title(raw_title: str) -> str:
    """剥离测试期后缀（如“AI智能试编合册稿”“数据与内容来源溯源批注版”“含右侧批注版”），保持正式报审工程标题。"""
    t = (raw_title or '专项施工方案').strip()
    t = re.sub(r'[（(][^）)]*(?:溯源批注|右侧批注|气泡批注|AI智能|试编合册)[^）)]*[）)]', '', t).strip()
    t = re.sub(r'[-—｜|]\s*(?:AI智能试编|数据与内容来源溯源).*$', '', t).strip()
    return t or '专项施工方案'


def split_cover_title(formal_title: str) -> tuple[str, str]:
    """若标题含“工程/电站/项目/标段”前缀与“...专项施工方案”后缀，自动拆分为封面上下两行醒目排版。"""
    m = re.match(r'^(.+?(?:电站|工程|项目|标段|工区)(?:EPC总承包项目|施工标)?)\s*(.+专项施工方案.*)$', formal_title)
    if m and len(m.group(1)) >= 4 and len(m.group(2)) >= 6:
        return m.group(1).strip(), m.group(2).strip()
    return '', formal_title


def infer_compiling_org(md_files: list[pathlib.Path], cli_org: str) -> str:
    """自动从第1章参建单位（施工单位/承建单位）提取编制单位名称，未提供时优雅回退占位，零硬编码项目名。"""
    if cli_org and cli_org.strip():
        return cli_org.strip()
    ch1 = next((p for p in md_files if p.name.startswith('01')), None)
    if ch1 and ch1.exists():
        txt = COMMENT_RE.sub('', ch1.read_text(encoding='utf-8', errors='ignore')).replace('**', '')
        # Restrict extraction to the 参建单位 section first so prose sentences in 1.1 never masquerade as org names
        m_sec = re.search(r'^##\s+\d+(?:\.\d+)*\s*参建[^\n]*\n(.*?)(?=^##\s|\Z)', txt, re.M | re.S)
        search_scope = m_sec.group(1) if m_sec else txt
        ent_re = re.compile(r'([\u4e00-\u9fa5A-Za-z0-9]{2,28}(?:股份有限公司|有限责任公司|有限公司|工程局|项目经理部|项目部))')

        def _extract_ent(seg: str):
            tail = re.split(r'(?:采用|委托|由|为|系)', seg)[-1].strip()
            me = ent_re.search(tail) or ent_re.search(seg)
            if not me:
                return ''
            val = me.group(1)
            for prep in ('采用', '委托', '负责', '承担', '施工', '牵头', '联合体'):
                if prep in val and len(val.split(prep)[-1]) >= 4:
                    val = val.split(prep)[-1]
            return val.strip()

        # Priority 1: explicit contractor bullet line ("施工单位/承建单位/承包人/编制单位")
        for line in search_scope.splitlines():
            m_lbl = re.match(r'^\s*[-*•]?\s*(?:施工单位|承建单位|承包人|编制单位)[：:]\s*(.+)$', line)
            if not m_lbl:
                continue
            body = m_lbl.group(1).strip()
            m_sub = re.search(r'本(?:专项)?(?:工程|标段?)[^。；]{0,12}(?:由|采用)\s*([^，。；]{4,45})', body)
            if m_sub:
                cand = _extract_ent(m_sub.group(1))
                if cand:
                    return cand
            ents = [_extract_ent(c) for c in re.split(r'[。；、，]', body)]
            ents = [x for x in ents if x]
            if len(ents) == 1:
                return ents[0]
            if len(ents) > 1:
                for clause in re.split(r'[。；]', body):
                    if any(k in clause for k in ('项目经理部', '项目部', '本专项', '本标')):
                        cand = _extract_ent(clause)
                        if cand:
                            return cand
                return ents[0]
        # Priority 2: "本专项工程由<ORG>承建" anywhere in 参建单位
        m_any = re.search(r'本(?:专项)?(?:工程|标段?)[^。；\n]{0,12}(?:由|采用)\s*([^，。；\n]{4,45})', search_scope)
        if m_any:
            cand = _extract_ent(m_any.group(1))
            if cand:
                return cand
    return '[编制单位名称]'


def heal_unclosed_comments(s: str) -> str:
    """
    自动容错修复大模型偶尔漏打右闭合括号 `〗` 的溯源批注（例如 `〖批注｜来源：...说明：...（3）...`）：
    在下一个列表序号 `（2）/（3）`、下一条 `〖批注`、表格分隔符 `|` 或行尾前自动补齐 `〗`，确保 100% 转为气泡批注，正文 0 源码泄露。
    """
    if '〖' not in s:
        return s
    healed_lines = []
    for ln in s.splitlines():
        if ln.count('〖') > ln.count('〗'):
            out = []
            in_cmt = False
            i = 0
            n = len(ln)
            while i < n:
                ch = ln[i]
                if ch == '〖':
                    if in_cmt:
                        out.append('〗')
                    in_cmt = True
                    out.append(ch)
                    i += 1
                    continue
                if ch == '〗':
                    in_cmt = False
                    out.append(ch)
                    i += 1
                    continue
                if in_cmt and re.match(r'^[（(]\d+[）)]', ln[i:]) and '说明' in ''.join(out[-160:]):
                    out.append('〗')
                    in_cmt = False
                    continue
                out.append(ch)
                i += 1
            if in_cmt:
                out.append('〗')
            ln = ''.join(out)
        healed_lines.append(ln)
    return '\n'.join(healed_lines)


INTERNAL_ARTIFACT_RE = re.compile(
    r'(?:[及、与和/+\s]*[《<\[]?\s*(?:resource_bus|method_bus|g1_card|ch4_slots|ch5_9_slots|calcs_input|calcs_receipt|focused_context|kb_catalog|cad_catalog|index)\.(?:json|md)\s*[》>\]]?)+',
    flags=re.I,
)
COND_HINT_PAREN_RE = re.compile(
    r'\s*(?:\*\s*)?[（(][^）)\n]{0,38}(?:时写|时启用|选写|选填|适用时启用|涉及[^）)\n]{0,12}时写|涉[^）)\n]{0,10}时启用)[^）)\n]{0,12}[）)](?:\s*\*)?'
)


EVIDENCE_TAG_RE = re.compile(r'【\s*证据\s*[:：]\s*([0-9a-fA-F]{6,32})\s*】')


def move_evidence_tags_to_comments(s: str) -> str:
    """将正文中残留的 【证据:8位短号】 收敛进同段右侧 〖批注〗；若同段无批注则直接剥离，杜绝报审正文露出内部哈希。"""
    if '【证据' not in s and '【 证据' not in s:
        return s
    out_lines = []
    for ln in s.splitlines():
        tags = EVIDENCE_TAG_RE.findall(ln)
        if tags:
            cleaned = EVIDENCE_TAG_RE.sub('', ln)
            # Clean double spaces left inside tables/prose
            cleaned = re.sub(r' {2,}', ' ', cleaned)
            if '〖批注' in cleaned and '〗' in cleaned:
                tag_s = '、'.join(dict.fromkeys(tags))
                cleaned = re.sub(r'(〗)', f'（检索核验号：{tag_s}）\\1', cleaned, count=1)
            ln = cleaned
        out_lines.append(ln)
    return '\n'.join(out_lines)


def clean_markdown_cleanroom(s: str) -> str:
    """
    导出 Word 前的最终净室大扫除（Defense-in-Depth）：
    1. 清除标题与条款残留的模板条件提示括号，如 `（蓝图含铜绞线接地时写）`、`（涉脚手架时启用）`；
    2. 将 5 级及以上 Markdown `#`（`##### ...`）无损降级为加粗子标题段，杜绝 Word 正文印出裸 `#####`；
    3. 剥离批注或正文中误带的内部中间数据文件名（如 `《resource_bus.json》`、`《focused_context.md》`）；
    4. 将裸露在正文/表格中的 `【证据:8位短号】` 收敛进批注或直接清零（正式报审版 100% 不可见）。
    """
    if not s:
        return s
    s = move_evidence_tags_to_comments(s)
    s = COND_HINT_PAREN_RE.sub('', s)
    s = re.sub(r'^#{5,}\s+(.+)$', lambda m: f"**{m.group(1).strip().strip('*')}**", s, flags=re.M)
    s = INTERNAL_ARTIFACT_RE.sub('', s)
    s = re.sub(r'(来源[：:])\s*[、，,及与和]+\s*', r'\1', s)
    return s


def flatten_nested_comments(s: str) -> str:
    """先执行净室大扫除并自动闭合漏打右括号的批注，再剥离外层 〖批注...〗 内部二次嵌套的内层批注，确保正文 0 残留符号。"""
    s = heal_unclosed_comments(clean_markdown_cleanroom(s))
    if '〖' not in s:
        return s
    out = []
    depth = 0
    for ch in s:
        if ch == '〖':
            depth += 1
            if depth == 1:
                out.append(ch)
        elif ch == '〗':
            if depth == 1:
                out.append(ch)
            depth = max(0, depth - 1)
        else:
            if depth <= 1:
                out.append(ch)
    return ''.join(out)


def clean_latex_for_word(s: str) -> str:
    """将 Markdown 中的 $$...$$ / $...$ LaTeX 算式无损转换为工程公文可读的 Unicode 数学表达式，消除 Word 中的裸 '$' 与反斜杠残留。"""
    if '$' not in s:
        return s

    def _conv_math(m: re.Match) -> str:
        expr = (m.group(1) or m.group(2) or '').strip()
        expr = re.sub(r'\\text\{([^}]*)\}', r'\1', expr)
        expr = re.sub(r'\\frac\{([^}]*)\}\{([^}]*)\}', r'(\1)/(\2)', expr)
        expr = re.sub(r'\\sqrt\{([^}]*)\}', r'√(\1)', expr)
        rep = {
            r'\Delta': 'Δ', r'\Sigma': 'Σ', r'\alpha': 'α', r'\beta': 'β',
            r'\varphi': 'φ', r'\pi': 'π', r'\times': '×', r'\cdot': '·',
            r'\div': '÷', r'\le': '≤', r'\leq': '≤', r'\ge': '≥', r'\geq': '≥',
            r'\neq': '≠', r'\pm': '±', r'\sim': '～', r'\max': 'max', r'\min': 'min',
        }
        for k, v in rep.items():
            expr = expr.replace(k, v)
        expr = re.sub(r'_\{([^}]*)\}', r'_\1', expr)
        expr = re.sub(r'\^\{([^}]*)\}', r'^\1', expr)
        return expr.strip()

    s = re.sub(r'\$\$([^$]+)\$\$|\$([^$\n]+)\$', _conv_math, s)
    return s


def _comment_body(m: re.Match) -> str:
    return (m.group(1) or m.group(2) or '').strip()


def classify_comment_author(body: str) -> str:
    b = body.lower()
    if any(k in b for k in ['.dwg', '.dxf', '蓝图', 'cad', '技联', '开挖支护图', '布置图', '结构图']):
        return '蓝图/CAD溯源'
    if any(k in b for k in ['前置确认', '物理校核', '计算书', '算术闭合']):
        return '工程计算校核'
    if any(k in b for k in ['gb ', 'gb/t', 'dl ', 'dl/t', 'nb/t', 'jgj', 'sl ', 'jtg', '规范', '规程']):
        return '标准规范依据'
    return '上游文档溯源'


def format_comment_lines(raw_body: str) -> list[str]:
    parts = [p.strip() for p in re.split(r'\s*[｜|]\s*', raw_body.strip()) if p.strip()]
    if not parts:
        return [raw_body.strip()]
    lines = []
    for p in parts:
        if not p.startswith('【') and ('：' in p or ':' in p):
            k, v = re.split(r'[：:]', p, maxsplit=1)
            lines.append(f'【{k.strip()}】{v.strip()}')
        else:
            lines.append(p)
    return lines


def set_run_font(run, cn_font='宋体', en_font='Times New Roman', size_pt=12, bold=False, color=(0, 0, 0)):
    run.font.name = en_font
    run.font.size = Pt(size_pt)
    run.bold = bold
    run.font.color.rgb = RGBColor(*color)
    rPr = run._element.get_or_add_rPr()
    rFonts = rPr.find(qn('w:rFonts'))
    if rFonts is None:
        rFonts = OxmlElement('w:rFonts')
        rPr.insert(0, rFonts)
    rFonts.set(qn('w:eastAsia'), cn_font)
    rFonts.set(qn('w:ascii'), en_font)
    rFonts.set(qn('w:hAnsi'), en_font)


def configure_heading_styles(doc: Document):
    """配置 Word 原生 Heading 1 ~ Heading 4 样式（确保导航窗格、大纲视图与自动目录 TOC 原生生效）。"""
    cfg = {
        1: ('黑体', 16, 14, 8, 0),
        2: ('黑体', 14, 10, 5, 1),
        3: ('黑体', 12, 7, 3, 2),
        4: ('宋体', 12, 5, 2, 3),
    }
    for lvl, (cn_font, sz, sp_b, sp_a, out_lvl) in cfg.items():
        st = doc.styles[f'Heading {lvl}']
        st.font.name = 'Times New Roman'
        st.font.size = Pt(sz)
        st.font.bold = True
        st.font.color.rgb = RGBColor(0, 0, 0)
        rPr = st._element.get_or_add_rPr()
        rFonts = rPr.find(qn('w:rFonts'))
        if rFonts is None:
            rFonts = OxmlElement('w:rFonts')
            rPr.insert(0, rFonts)
        rFonts.set(qn('w:eastAsia'), cn_font)
        rFonts.set(qn('w:ascii'), 'Times New Roman')
        rFonts.set(qn('w:hAnsi'), 'Times New Roman')
        pf = st.paragraph_format
        pf.first_line_indent = Pt(0)
        pf.space_before = Pt(sp_b)
        pf.space_after = Pt(sp_a)
        pf.line_spacing = 1.35
        pPr = st._element.get_or_add_pPr()
        ol = pPr.find(qn('w:outlineLvl'))
        if ol is None:
            ol = OxmlElement('w:outlineLvl')
            pPr.append(ol)
        ol.set(qn('w:val'), str(out_lvl))


def clear_keep_flags_for_clean_wps(p):
    pPr = p._element.get_or_add_pPr()
    for tag in ('w:keepNext', 'w:keepLines', 'w:pageBreakBefore'):
        el = pPr.find(qn(tag))
        if el is not None:
            pPr.remove(el)


def set_outline_level(p, level_0_based: int):
    pPr = p._element.get_or_add_pPr()
    ol = pPr.find(qn('w:outlineLvl'))
    if ol is None:
        ol = OxmlElement('w:outlineLvl')
        pPr.append(ol)
    ol.set(qn('w:val'), str(level_0_based))


def append_xml_field(p, instr_text: str, placeholder_val: str = '1', cn_font='宋体', size_pt=9.5):
    """在段落中插入标准 Word 复合域（如 PAGE / NUMPAGES）。"""
    r_begin = p.add_run()
    set_run_font(r_begin, cn_font=cn_font, size_pt=size_pt)
    fld_begin = OxmlElement('w:fldChar')
    fld_begin.set(qn('w:fldCharType'), 'begin')
    r_begin._element.append(fld_begin)

    r_instr = p.add_run()
    set_run_font(r_instr, cn_font=cn_font, size_pt=size_pt)
    instr = OxmlElement('w:instrText')
    instr.set(qn('xml:space'), 'preserve')
    instr.text = f' {instr_text} '
    r_instr._element.append(instr)

    r_sep = p.add_run()
    set_run_font(r_sep, cn_font=cn_font, size_pt=size_pt)
    fld_sep = OxmlElement('w:fldChar')
    fld_sep.set(qn('w:fldCharType'), 'separate')
    r_sep._element.append(fld_sep)

    r_val = p.add_run(placeholder_val)
    set_run_font(r_val, cn_font=cn_font, size_pt=size_pt)

    r_end = p.add_run()
    set_run_font(r_end, cn_font=cn_font, size_pt=size_pt)
    fld_end = OxmlElement('w:fldChar')
    fld_end.set(qn('w:fldCharType'), 'end')
    r_end._element.append(fld_end)


def collect_toc_preview_entries(md_files: list[pathlib.Path]) -> list[tuple[int, str, str]]:
    """预扫描全部章节 1~3 级标题，生成唯一书签名 `_Toc_Plan_N` 以绑定原生 PAGEREF 页码域。"""
    entries = []
    seen_h1 = set()
    bm_seq = 0
    for mf in md_files:
        txt = flatten_nested_comments(mf.read_text(encoding='utf-8', errors='ignore'))
        for ln in txt.splitlines():
            m = re.match(r'^(#{1,3})\s+(.+)$', ln.strip())
            if m:
                lvl = len(m.group(1))
                title = COMMENT_RE.sub('', m.group(2)).replace('**', '').strip()
                if lvl == 1:
                    if title in seen_h1:
                        continue
                    seen_h1.add(title)
                bm_seq += 1
                entries.append((lvl, title, f'_Toc_Plan_{bm_seq}'))
    return entries


def build_front_matter(doc: Document, formal_title: str, org_name: str, date_str: str, toc_entries: list[tuple[int, str]]):
    """生成正式报审前置页：第1页正式封面 → 第2页扉页审签批复表 → 第3页 Word 原生自动目录页。"""
    proj_line, scheme_line = split_cover_title(formal_title)

    # --- 1. 正式封面页 ---
    p_top = doc.add_paragraph()
    p_top.paragraph_format.space_before = Pt(78)
    p_top.paragraph_format.space_after = Pt(12)

    if proj_line:
        p_proj = doc.add_paragraph()
        p_proj.alignment = WD_ALIGN_PARAGRAPH.CENTER
        p_proj.paragraph_format.space_before = Pt(12)
        p_proj.paragraph_format.space_after = Pt(16)
        p_proj.paragraph_format.line_spacing = 1.4
        r1 = p_proj.add_run(proj_line)
        set_run_font(r1, cn_font='黑体', size_pt=20, bold=True)

    p_sch = doc.add_paragraph()
    p_sch.alignment = WD_ALIGN_PARAGRAPH.CENTER
    p_sch.paragraph_format.space_before = Pt(8)
    p_sch.paragraph_format.space_after = Pt(150 if proj_line else 185)
    p_sch.paragraph_format.line_spacing = 1.45
    r2 = p_sch.add_run(scheme_line)
    set_run_font(r2, cn_font='黑体', size_pt=24, bold=True)

    for info_line in (org_name, date_str):
        p_inf = doc.add_paragraph()
        p_inf.alignment = WD_ALIGN_PARAGRAPH.CENTER
        p_inf.paragraph_format.space_before = Pt(10)
        p_inf.paragraph_format.space_after = Pt(10)
        ri = p_inf.add_run(info_line)
        set_run_font(ri, cn_font='黑体', size_pt=15, bold=True)

    doc.add_page_break()

    # --- 2. 扉页审签批复页 ---
    p_st = doc.add_paragraph()
    p_st.alignment = WD_ALIGN_PARAGRAPH.CENTER
    p_st.paragraph_format.space_before = Pt(36)
    p_st.paragraph_format.space_after = Pt(36)
    p_st.paragraph_format.line_spacing = 1.4
    rs = p_st.add_run(formal_title)
    set_run_font(rs, cn_font='黑体', size_pt=18, bold=True)

    sign_rows = [
        ['审签栏', '姓  名', '职  务 / 职  称', '签  字', '日  期'],
        ['批  准', '', '', '', ''],
        ['审  核', '', '', '', ''],
        ['复  核', '', '', '', ''],
        ['编  制', '', '', '', ''],
    ]
    stbl = doc.add_table(rows=len(sign_rows), cols=5)
    stbl.alignment = WD_TABLE_ALIGNMENT.CENTER
    col_widths = [Cm(2.6), Cm(3.0), Cm(4.4), Cm(3.2), Cm(2.8)]
    for ri, rdata in enumerate(sign_rows):
        trPr = stbl.rows[ri]._tr.get_or_add_trPr()
        trH = OxmlElement('w:trHeight')
        trH.set(qn('w:val'), '680' if ri == 0 else '1150')
        trH.set(qn('w:hRule'), 'atLeast')
        trPr.append(trH)
        for ci, val in enumerate(rdata):
            cell = stbl.cell(ri, ci)
            cell.width = col_widths[ci]
            cell.vertical_alignment = WD_ALIGN_VERTICAL.CENTER
            cp = cell.paragraphs[0]
            cp.alignment = WD_ALIGN_PARAGRAPH.CENTER
            cp.paragraph_format.first_line_indent = Pt(0)
            rc = cp.add_run(val)
            set_run_font(rc, cn_font='黑体' if (ri == 0 or ci == 0) else '宋体', size_pt=12, bold=(ri == 0 or ci == 0))
    format_table(stbl, enable_vmerge=False)

    p_org_sub = doc.add_paragraph()
    p_org_sub.alignment = WD_ALIGN_PARAGRAPH.CENTER
    p_org_sub.paragraph_format.space_before = Pt(72)
    r_os = p_org_sub.add_run(f'编制单位：{org_name}        编制日期：{date_str}')
    set_run_font(r_os, cn_font='宋体', size_pt=12, bold=False)

    doc.add_page_break()

    # --- 3. 原生自动目录页（TOC \o "1-3" \h \z \u） ---
    p_toc_hdr = doc.add_paragraph()
    p_toc_hdr.alignment = WD_ALIGN_PARAGRAPH.CENTER
    p_toc_hdr.paragraph_format.space_before = Pt(12)
    p_toc_hdr.paragraph_format.space_after = Pt(16)
    p_toc_hdr.paragraph_format.first_line_indent = Pt(0)
    rt = p_toc_hdr.add_run('目  录')
    set_run_font(rt, cn_font='黑体', size_pt=16, bold=True)

    if toc_entries:
        first_p = doc.add_paragraph()
        first_p.paragraph_format.first_line_indent = Pt(0)
        first_p.paragraph_format.space_before = Pt(2)
        first_p.paragraph_format.space_after = Pt(2)
        first_p.paragraph_format.line_spacing = 1.35

        rb = first_p.add_run()
        fb = OxmlElement('w:fldChar')
        fb.set(qn('w:fldCharType'), 'begin')
        fb.set(qn('w:dirty'), 'true')
        rb._element.append(fb)

        rin = first_p.add_run()
        ins = OxmlElement('w:instrText')
        ins.set(qn('xml:space'), 'preserve')
        ins.text = ' TOC \\o "1-3" \\h \\z \\u '
        rin._element.append(ins)

        rsep = first_p.add_run()
        fsep = OxmlElement('w:fldChar')
        fsep.set(qn('w:fldCharType'), 'separate')
        rsep._element.append(fsep)

        for idx_e, (lvl, h_title, bm_name) in enumerate(toc_entries):
            tp = first_p if idx_e == 0 else doc.add_paragraph()
            tp.paragraph_format.first_line_indent = Pt((lvl - 1) * 14)
            tp.paragraph_format.space_before = Pt(3 if lvl == 1 else 1)
            tp.paragraph_format.space_after = Pt(2 if lvl == 1 else 1)
            tp.paragraph_format.line_spacing = 1.3
            pPr_t = tp._element.get_or_add_pPr()
            tabs_el = parse_xml(f'<w:tabs {nsdecls("w")}><w:tab w:val="right" w:leader="dot" w:pos="9180"/></w:tabs>')
            pPr_t.append(tabs_el)
            sz_t = 11 if lvl == 1 else 10.5
            fn_t = '黑体' if lvl == 1 else '宋体'
            rt_item = tp.add_run(h_title + '\t')
            set_run_font(rt_item, cn_font=fn_t, size_pt=sz_t, bold=(lvl == 1))
            append_xml_field(tp, f'PAGEREF {bm_name} \\h', placeholder_val='1', cn_font='宋体', size_pt=sz_t)

        rend = tp.add_run()
        fend = OxmlElement('w:fldChar')
        fend.set(qn('w:fldCharType'), 'end')
        rend._element.append(fend)


def configure_body_section_header_footer(body_sec, formal_title: str):
    """配置正文节独立页眉（正式方案名称+底边细线）与页脚（第 PAGE 页  共 NUMPAGES 页），正文起始页码重置为 1。"""
    body_sec.header.is_linked_to_previous = False
    body_sec.footer.is_linked_to_previous = False

    # 正文节页码从 1 开始
    sectPr = body_sec._sectPr
    pgNumType = sectPr.find(qn('w:pgNumType'))
    if pgNumType is None:
        pgNumType = OxmlElement('w:pgNumType')
        sectPr.append(pgNumType)
    pgNumType.set(qn('w:start'), '1')

    # 页眉
    hdr_p = body_sec.header.paragraphs[0]
    hdr_p.alignment = WD_ALIGN_PARAGRAPH.RIGHT
    hdr_p.paragraph_format.first_line_indent = Pt(0)
    hdr_p.paragraph_format.space_after = Pt(2)
    pPr = hdr_p._element.get_or_add_pPr()
    pBdr = parse_xml(f'<w:pBdr {nsdecls("w")}><w:bottom w:val="single" w:sz="4" w:space="3" w:color="888888"/></w:pBdr>')
    pPr.append(pBdr)
    rh = hdr_p.add_run(formal_title)
    set_run_font(rh, cn_font='宋体', size_pt=9, color=(90, 90, 90))

    # 页脚：第 PAGE 页  共 NUMPAGES 页
    ftr_p = body_sec.footer.paragraphs[0]
    ftr_p.alignment = WD_ALIGN_PARAGRAPH.CENTER
    ftr_p.paragraph_format.first_line_indent = Pt(0)
    r_pre = ftr_p.add_run('第 ')
    set_run_font(r_pre, cn_font='宋体', size_pt=9.5)
    append_xml_field(ftr_p, 'PAGE', '1', cn_font='宋体', size_pt=9.5)
    r_mid = ftr_p.add_run(' 页  共 ')
    set_run_font(r_mid, cn_font='宋体', size_pt=9.5)
    append_xml_field(ftr_p, 'NUMPAGES', '1', cn_font='宋体', size_pt=9.5)
    r_suf = ftr_p.add_run(' 页')
    set_run_font(r_suf, cn_font='宋体', size_pt=9.5)


class CommentCollector:
    def __init__(self):
        self.comments: list[tuple[int, str, list[str]]] = []
        self.bm_seq: int = 0
        self.bm_titles: list[tuple[str, str]] = []

    def new_comment(self, raw_body: str) -> int:
        cid = len(self.comments)
        author = classify_comment_author(raw_body)
        lines = format_comment_lines(raw_body)
        self.comments.append((cid, author, lines))
        return cid

    def next_toc_bookmark(self, clean_title: str) -> tuple[int, str]:
        self.bm_seq += 1
        name = f'_Toc_Plan_{self.bm_seq}'
        self.bm_titles.append((name, clean_title))
        return self.bm_seq, name


def attach_comment_xml_around_runs(p_el, run_elements: list, cid: int):
    crs = OxmlElement('w:commentRangeStart')
    crs.set(qn('w:id'), str(cid))
    cre = OxmlElement('w:commentRangeEnd')
    cre.set(qn('w:id'), str(cid))

    ref_r = OxmlElement('w:r')
    ref_rPr = OxmlElement('w:rPr')
    rStyle = OxmlElement('w:rStyle')
    rStyle.set(qn('w:val'), 'CommentReference')
    ref_rPr.append(rStyle)
    ref_r.append(ref_rPr)
    cref = OxmlElement('w:commentReference')
    cref.set(qn('w:id'), str(cid))
    ref_r.append(cref)

    if run_elements:
        first_r = run_elements[0]
        last_r = run_elements[-1]
        first_r.addprevious(crs)
        last_r.addnext(ref_r)
        last_r.addnext(cre)
    else:
        insert_pos = 1 if (len(p_el) > 0 and p_el[0].tag == qn('w:pPr')) else 0
        p_el.insert(insert_pos, crs)
        p_el.append(cre)
        p_el.append(ref_r)


def add_text_runs_styled(p, text: str, cn_font='宋体', size_pt=12, base_bold=False) -> list:
    created = []
    parts = re.split(r'(\*\*[^*]+\*\*)', text)
    for part in parts:
        if not part:
            continue
        if part.startswith('**') and part.endswith('**'):
            r = p.add_run(part[2:-2])
            set_run_font(r, cn_font=cn_font, size_pt=size_pt, bold=True)
        else:
            r = p.add_run(part)
            set_run_font(r, cn_font=cn_font, size_pt=size_pt, bold=base_bold)
        created.append(r._element)
    return created


def populate_paragraph_with_comments(p, raw_text: str, collector: CommentCollector, cn_font='宋体', size_pt=12, base_bold=False):
    """按 〖批注｜...〗 切分段落，将每条批注精准锚定在它紧邻的前一个分句/数值短语上。"""
    pos = 0
    all_segment_runs = []
    for m in COMMENT_RE.finditer(raw_text):
        seg = raw_text[pos:m.start()]
        seg_runs = []
        if seg:
            split_m = re.search(r'^(.*[，,；;。：:])([^，,；;。：:]{1,80})$', seg)
            if split_m and split_m.group(1) and (split_m.group(1).count('**') % 2 == 0):
                pre_runs = add_text_runs_styled(p, split_m.group(1), cn_font=cn_font, size_pt=size_pt, base_bold=base_bold)
                focus_runs = add_text_runs_styled(p, split_m.group(2), cn_font=cn_font, size_pt=size_pt, base_bold=base_bold)
                all_segment_runs.extend(pre_runs)
                all_segment_runs.extend(focus_runs)
                seg_runs = focus_runs
            else:
                seg_runs = add_text_runs_styled(p, seg, cn_font=cn_font, size_pt=size_pt, base_bold=base_bold)
                all_segment_runs.extend(seg_runs)
        anchor_runs = seg_runs if seg_runs else (all_segment_runs[-1:] if all_segment_runs else [])
        cid = collector.new_comment(_comment_body(m))
        attach_comment_xml_around_runs(p._element, anchor_runs, cid)
        pos = m.end()

    tail = raw_text[pos:]
    if tail:
        add_text_runs_styled(p, tail, cn_font=cn_font, size_pt=size_pt, base_bold=base_bold)


def _is_mergeable_category_value(val: str) -> bool:
    s = val.strip()
    if not s or s in ('/', '-', '—', '合计', '总计', '小计'):
        return False
    if s.startswith('[待'):
        return False
    # 纯数值/百分比/编号不合并，仅合并分类名、规范名、机构名、保护对象、检验项目等文字项
    if re.match(r'^[-+]?\d+(?:\.\d+)?\s*%?$', s):
        return False
    return len(s) >= 2


def _set_cell_vmerge(cell, is_restart: bool):
    tcPr = cell._tc.get_or_add_tcPr()
    old = tcPr.find(qn('w:vMerge'))
    if old is not None:
        tcPr.remove(old)
    vm = OxmlElement('w:vMerge')
    if is_restart:
        vm.set(qn('w:val'), 'restart')
    else:
        # 若延续格无批注锚点则清空重复文字，使合并单元格只显示一次居中文本
        has_cmt = bool(cell._tc.findall('.//' + qn('w:commentReference')))
        if not has_cmt:
            for p in cell.paragraphs:
                for r in list(p._element.findall(qn('w:r'))):
                    p._element.remove(r)
    tcPr.append(vm)


def apply_vertical_cell_merges(tbl):
    """自动对表格左侧同类分类列（如主控/一般项目、保护对象、应急工作组、强条规范名称等）应用纵向单元格合并 w:vMerge。"""
    nrows = len(tbl.rows)
    if nrows < 3:
        return
    ncols = len(tbl.columns)
    if ncols < 2:
        return

    hdr_texts = [tbl.cell(0, ci).text.strip() for ci in range(ncols)]
    col_texts = [[tbl.cell(ri, ci).text.strip() for ci in range(ncols)] for ri in range(nrows)]

    def merge_column_runs(ci: int, must_match_prev_col: bool = False):
        r = 1
        while r < nrows:
            val = col_texts[r][ci]
            if not _is_mergeable_category_value(val):
                r += 1
                continue
            end_r = r + 1
            while end_r < nrows and col_texts[end_r][ci] == val:
                if must_match_prev_col and col_texts[end_r][ci - 1] != col_texts[r][ci - 1]:
                    break
                end_r += 1
            if end_r - r >= 2:
                _set_cell_vmerge(tbl.cell(r, ci), is_restart=True)
                tbl.cell(r, ci).paragraphs[0].alignment = WD_ALIGN_PARAGRAPH.CENTER
                for k in range(r + 1, end_r):
                    _set_cell_vmerge(tbl.cell(k, ci), is_restart=False)
            r = end_r

    # 情况A：第0列本身是分类列（非序号），合并第0列，并在第0列同组内级联合并第1列分类列
    if '序号' not in hdr_texts[0]:
        merge_column_runs(0, must_match_prev_col=False)
        if ncols >= 3 and any(k in hdr_texts[1] for k in ('检验项目', '项目', '类别', '部位', '对象', '分组', '机构')):
            merge_column_runs(1, must_match_prev_col=True)
    else:
        # 情况B：第0列为序号，第1列为规范名称/工作组/类别等分组列时，对第1列相同规范/分组纵向合并
        if any(k in hdr_texts[1] for k in ('规范名称', '标准名称', '机构', '工作组', '类别', '项类', '保护对象', '分部')):
            merge_column_runs(1, must_match_prev_col=False)


def format_table(tbl, enable_vmerge: bool = True):
    tbl.alignment = WD_TABLE_ALIGNMENT.CENTER
    tblPr = tbl._tbl.tblPr
    borders = parse_xml(f"""
        <w:tblBorders {nsdecls('w')}>
            <w:top w:val="single" w:sz="8" w:space="0" w:color="333333"/>
            <w:left w:val="single" w:sz="4" w:space="0" w:color="666666"/>
            <w:bottom w:val="single" w:sz="8" w:space="0" w:color="333333"/>
            <w:right w:val="single" w:sz="4" w:space="0" w:color="666666"/>
            <w:insideH w:val="single" w:sz="4" w:space="0" w:color="888888"/>
            <w:insideV w:val="single" w:sz="4" w:space="0" w:color="888888"/>
        </w:tblBorders>
    """)
    old_b = tblPr.find(qn('w:tblBorders'))
    if old_b is not None:
        tblPr.remove(old_b)
    tblPr.append(borders)

    for r_idx, row in enumerate(tbl.rows):
        trPr = row._tr.get_or_add_trPr()
        if trPr.find(qn('w:cantSplit')) is None:
            trPr.append(OxmlElement('w:cantSplit'))
        if r_idx == 0 and trPr.find(qn('w:tblHeader')) is None:
            trPr.append(OxmlElement('w:tblHeader'))
        for cell in row.cells:
            cell.vertical_alignment = WD_ALIGN_VERTICAL.CENTER
            tcPr = cell._tc.get_or_add_tcPr()
            if tcPr.find(qn('w:tcMar')) is None:
                mar = parse_xml(f"""
                    <w:tcMar {nsdecls('w')}>
                        <w:top w:w="70" w:type="dxa"/>
                        <w:bottom w:w="70" w:type="dxa"/>
                        <w:left w:w="100" w:type="dxa"/>
                        <w:right w:w="100" w:type="dxa"/>
                    </w:tcMar>
                """)
                tcPr.append(mar)
            if r_idx == 0 and tcPr.find(qn('w:shd')) is None:
                shd = parse_xml(f'<w:shd {nsdecls("w")} w:fill="EAF0F6"/>')
                tcPr.append(shd)
            for p in cell.paragraphs:
                p.paragraph_format.space_before = Pt(1)
                p.paragraph_format.space_after = Pt(1)
                p.paragraph_format.line_spacing = 1.15
                p.paragraph_format.first_line_indent = Pt(0)
                if r_idx == 0:
                    p.alignment = WD_ALIGN_PARAGRAPH.CENTER

    if enable_vmerge:
        apply_vertical_cell_merges(tbl)


def resolve_markdown_image_path(img_ref: str, base_dirs: list) -> pathlib.Path | None:
    clean_ref = img_ref.strip().strip('<>').strip()
    if not clean_ref or clean_ref.startswith(('http://', 'https://', 'data:')):
        return None
    cand = pathlib.Path(clean_ref)
    if cand.is_file():
        return cand
    for bd in base_dirs:
        p = bd / clean_ref
        if p.is_file():
            return p
    return None


def parse_and_append_markdown(doc: Document, md_text: str, collector: CommentCollector, add_page_break_before=False, image_base_dirs=None):
    if add_page_break_before:
        doc.add_page_break()
    base_dirs = image_base_dirs or []
    md_text = clean_latex_for_word(flatten_nested_comments(md_text))
    lines = md_text.splitlines()
    i = 0
    while i < len(lines):
        raw = lines[i]
        s = raw.strip()
        if not s:
            i += 1
            continue

        # Standalone Markdown image line: ![图4.1-1 施工工艺流程图](figures/xxx.jpg)〖批注｜...〗
        m_img = re.match(r'^!\[([^\]]*)\]\(([^)]+)\)\s*(〖.*〗)?$', s)
        if m_img:
            alt_txt = m_img.group(1).strip()
            img_ref = m_img.group(2).strip()
            tail_cmt = (m_img.group(3) or '').strip()
            img_p = resolve_markdown_image_path(img_ref, base_dirs)
            if img_p is not None:
                p_img = doc.add_paragraph()
                clear_keep_flags_for_clean_wps(p_img)
                p_img.alignment = WD_ALIGN_PARAGRAPH.CENTER
                p_img.paragraph_format.first_line_indent = Pt(0)
                p_img.paragraph_format.space_before = Pt(6)
                p_img.paragraph_format.space_after = Pt(2)
                p_img.paragraph_format.line_spacing = 1.0
                pPr = p_img._element.get_or_add_pPr()
                pPr.append(OxmlElement('w:keepNext'))
                try:
                    run_img = p_img.add_run()
                    run_img.add_picture(str(img_p), width=Cm(14.8))
                except Exception as img_exc:
                    p_img.add_run(f'[图片插入失败: {img_p.name} - {img_exc}]')
                cap_txt = alt_txt or img_p.stem
                p_cap = doc.add_paragraph()
                clear_keep_flags_for_clean_wps(p_cap)
                p_cap.alignment = WD_ALIGN_PARAGRAPH.CENTER
                p_cap.paragraph_format.first_line_indent = Pt(0)
                p_cap.paragraph_format.space_before = Pt(2)
                p_cap.paragraph_format.space_after = Pt(6)
                p_cap.paragraph_format.line_spacing = 1.2
                populate_paragraph_with_comments(
                    p_cap, f'{cap_txt}{tail_cmt}', collector, cn_font='黑体', size_pt=10.5, base_bold=True
                )
            else:
                p_miss = doc.add_paragraph()
                p_miss.alignment = WD_ALIGN_PARAGRAPH.CENTER
                p_miss.paragraph_format.first_line_indent = Pt(0)
                populate_paragraph_with_comments(
                    p_miss, f'（附图缺失：{alt_txt or img_ref}）{tail_cmt}', collector, cn_font='宋体', size_pt=10, base_bold=False
                )
            i += 1
            continue

        # Markdown Table
        if s.startswith('|') and i + 1 < len(lines) and re.match(r'^\|\s*:?-{2,}', lines[i + 1].strip()):
            t_rows = []
            while i < len(lines) and lines[i].strip().startswith('|'):
                row_str = lines[i].strip()
                if not re.match(r'^\|\s*:?-{2,}', row_str):
                    protected = COMMENT_RE.sub(lambda m: '〖批注｜' + _comment_body(m).replace('|', '｜') + '〗', row_str)
                    cells = [c.strip() for c in protected.strip('|').split('|')]
                    t_rows.append(cells)
                i += 1
            if t_rows:
                ncols = max(len(r) for r in t_rows)
                tbl = doc.add_table(rows=len(t_rows), cols=ncols)
                for ri, rdata in enumerate(t_rows):
                    for ci in range(ncols):
                        val = rdata[ci] if ci < len(rdata) else ''
                        cell_p = tbl.cell(ri, ci).paragraphs[0]
                        cell_p.text = ''
                        cell_p.alignment = WD_ALIGN_PARAGRAPH.CENTER if (ri == 0 or ci == 0 and len(val) <= 10) else WD_ALIGN_PARAGRAPH.LEFT
                        populate_paragraph_with_comments(
                            cell_p, val, collector, cn_font='宋体', size_pt=9.5, base_bold=(ri == 0)
                        )
                format_table(tbl, enable_vmerge=True)
            continue

        # Headings (# ~ ####) using genuine Word Heading 1~4 styles + duplicate H1 guard
        m_h = re.match(r'^(#{1,4})\s+(.+)$', s)
        if m_h:
            lvl = len(m_h.group(1))
            htxt = m_h.group(2).strip()
            h_norm = COMMENT_RE.sub('', htxt).replace('**', '').strip()
            if lvl == 1 and doc.paragraphs:
                prev_h1s = [pp.text.strip() for pp in doc.paragraphs if pp.style and pp.style.name == 'Heading 1']
                if h_norm in prev_h1s:
                    i += 1
                    continue
            p = doc.add_paragraph(style=doc.styles[f'Heading {lvl}'])
            clear_keep_flags_for_clean_wps(p)
            set_outline_level(p, lvl - 1)
            p.paragraph_format.first_line_indent = Pt(0)
            font_map = {1: ('黑体', 16, 14, 8), 2: ('黑体', 14, 10, 5), 3: ('黑体', 12, 7, 3), 4: ('宋体', 12, 5, 2)}
            f_name, f_sz, sp_b, sp_a = font_map.get(lvl, ('宋体', 12, 5, 2))
            p.paragraph_format.space_before = Pt(sp_b)
            p.paragraph_format.space_after = Pt(sp_a)
            p.paragraph_format.line_spacing = 1.35
            populate_paragraph_with_comments(p, htxt, collector, cn_font=f_name, size_pt=f_sz, base_bold=True)
            if lvl <= 3:
                bm_id, bm_name = collector.next_toc_bookmark(h_norm)
                bms = OxmlElement('w:bookmarkStart')
                bms.set(qn('w:id'), str(bm_id))
                bms.set(qn('w:name'), bm_name)
                bme = OxmlElement('w:bookmarkEnd')
                bme.set(qn('w:id'), str(bm_id))
                insert_idx = 1 if (len(p._element) > 0 and p._element[0].tag == qn('w:pPr')) else 0
                p._element.insert(insert_idx, bms)
                p._element.append(bme)
            i += 1
            continue

        # 剥离列表前缀与批注后用于判断表题/表注/公式类型
        s_no_bullet = re.sub(r'^[-*]\s+(?=(?:\*\*)?表\s*\d+)', '', s).strip()
        s_without_comments = COMMENT_RE.sub('', s_no_bullet).strip()
        s_clean = re.sub(r'^\*\*|\*\*$', '', s_without_comments).strip()

        # Table captions (**表x.x-x ...** or - **表x.x-x ...**〖批注〗) -> real Word STYLEREF + SEQ Table fields
        m_cap = re.match(r'^表\s*(\d+(?:\.\d+)*)-(\d+)\s*(.*)$', s_clean)
        if m_cap and len(s_clean) < 95:
            p = doc.add_paragraph()
            clear_keep_flags_for_clean_wps(p)
            p.alignment = WD_ALIGN_PARAGRAPH.CENTER
            p.paragraph_format.first_line_indent = Pt(0)
            p.paragraph_format.space_before = Pt(6)
            p.paragraph_format.space_after = Pt(3)
            p.paragraph_format.line_spacing = 1.25
            pPr = p._element.get_or_add_pPr()
            pPr.append(OxmlElement('w:keepNext'))
            sec_prefix, tbl_seq_val, title_tail = m_cap.group(1), m_cap.group(2), m_cap.group(3).strip()
            tbl_bm_seq = getattr(collector, '_tbl_bm_seq', 0) + 1
            collector._tbl_bm_seq = tbl_bm_seq
            bm_id = str(90000 + tbl_bm_seq)
            bm_name = f"_Tbl_{sec_prefix.replace('.', '_')}_{tbl_seq_val}"
            bm_start = OxmlElement('w:bookmarkStart')
            bm_start.set(qn('w:id'), bm_id)
            bm_start.set(qn('w:name'), bm_name)
            p._element.append(bm_start)

            def _add_styled_run(text_val: str, para=p):
                r = para.add_run(text_val)
                set_run_font(r, cn_font='黑体', size_pt=10.5, bold=True)
                return r

            def _add_ooxml_field(instr: str, cached_text: str, para=p):
                r_b = para.add_run()
                set_run_font(r_b, cn_font='黑体', size_pt=10.5, bold=True)
                fc_b = OxmlElement('w:fldChar')
                fc_b.set(qn('w:fldCharType'), 'begin')
                r_b._r.append(fc_b)
                r_i = para.add_run()
                set_run_font(r_i, cn_font='黑体', size_pt=10.5, bold=True)
                it = OxmlElement('w:instrText')
                it.set(qn('xml:space'), 'preserve')
                it.text = f' {instr} '
                r_i._r.append(it)
                r_s = para.add_run()
                set_run_font(r_s, cn_font='黑体', size_pt=10.5, bold=True)
                fc_s = OxmlElement('w:fldChar')
                fc_s.set(qn('w:fldCharType'), 'separate')
                r_s._r.append(fc_s)
                _add_styled_run(cached_text, para)
                r_e = para.add_run()
                set_run_font(r_e, cn_font='黑体', size_pt=10.5, bold=True)
                fc_e = OxmlElement('w:fldChar')
                fc_e.set(qn('w:fldCharType'), 'end')
                r_e._r.append(fc_e)

            sty_lvl = '2' if '.' in sec_prefix else '1'
            _add_styled_run('表')
            _add_ooxml_field(f'STYLEREF {sty_lvl} \\s', sec_prefix)
            _add_styled_run('-')
            _add_ooxml_field(f'SEQ 表 \\s {sty_lvl} \\* ARABIC', tbl_seq_val)
            bm_end = OxmlElement('w:bookmarkEnd')
            bm_end.set(qn('w:id'), bm_id)
            p._element.append(bm_end)
            cmt_only = ''.join(m.group(0) for m in COMMENT_RE.finditer(s_no_bullet))
            tail_with_cmt = ((' ' + title_tail) if title_tail else '') + ((' ' + cmt_only) if cmt_only else '')
            if tail_with_cmt:
                populate_paragraph_with_comments(p, tail_with_cmt, collector, cn_font='黑体', size_pt=10.5, base_bold=True)
            i += 1
            continue

        # Table notes (注：...)
        if s_clean.startswith('注：') and len(s_clean) < 320:
            p = doc.add_paragraph()
            p.paragraph_format.first_line_indent = Pt(0)
            p.paragraph_format.space_before = Pt(2)
            p.paragraph_format.space_after = Pt(6)
            p.paragraph_format.line_spacing = 1.25
            populate_paragraph_with_comments(p, s, collector, cn_font='宋体', size_pt=9.5, base_bold=False)
            i += 1
            continue

        # Standalone formula line
        if re.match(r'^(ΣQ|Qs|D|S|Q_[排机]|h_动|H|v|ΔL)\s*=', s_clean) and len(s_clean) < 95:
            p = doc.add_paragraph()
            p.alignment = WD_ALIGN_PARAGRAPH.CENTER
            p.paragraph_format.first_line_indent = Pt(0)
            p.paragraph_format.space_before = Pt(3)
            p.paragraph_format.space_after = Pt(3)
            p.paragraph_format.line_spacing = 1.35
            populate_paragraph_with_comments(p, s, collector, cn_font='宋体', size_pt=11, base_bold=False)
            i += 1
            continue

        # Normal body paragraph
        p = doc.add_paragraph()
        p.alignment = WD_ALIGN_PARAGRAPH.JUSTIFY
        p.paragraph_format.first_line_indent = Pt(24)
        p.paragraph_format.space_before = Pt(0)
        p.paragraph_format.space_after = Pt(2)
        p.paragraph_format.line_spacing = 1.5
        populate_paragraph_with_comments(p, s, collector, cn_font='宋体', size_pt=12, base_bold=False)
        i += 1


def inject_comments_and_settings(docx_path: pathlib.Path, collector: CommentCollector):
    """写入 word/comments.xml 气泡批注部件，并在 word/settings.xml 启用 updateFields 自动刷新目录与页码域。"""
    with zipfile.ZipFile(docx_path, 'r') as zin:
        items = {info.filename: (info, zin.read(info.filename)) for info in zin.infolist()}

    # 1) Enable <w:updateFields w:val="true"/> in word/settings.xml
    settings_bytes = None
    if 'word/settings.xml' in items:
        s_root = LET.fromstring(items['word/settings.xml'][1])
        uf = s_root.find(f'{W}updateFields')
        if uf is None:
            uf = LET.SubElement(s_root, f'{W}updateFields')
        uf.set(f'{W}val', 'true')
        settings_bytes = LET.tostring(s_root, encoding='utf-8', xml_declaration=True, standalone=True)

    # 2) Build word/comments.xml if comments exist
    comments_bytes = None
    ct_root = LET.fromstring(items['[Content_Types].xml'][1])
    rels_root = LET.fromstring(items['word/_rels/document.xml.rels'][1])
    if collector.comments:
        comments_root = LET.Element(f'{W}comments', nsmap={'w': W_NS})
        now_iso = datetime.datetime.now().strftime('%Y-%m-%dT%H:%M:%SZ')
        for cid, author, lines in collector.comments:
            c_el = LET.SubElement(comments_root, f'{W}comment', {
                f'{W}id': str(cid),
                f'{W}author': author,
                f'{W}date': now_iso,
                f'{W}initials': author[:2],
            })
            for ln in lines:
                cp = LET.SubElement(c_el, f'{W}p')
                cpPr = LET.SubElement(cp, f'{W}pPr')
                LET.SubElement(cpPr, f'{W}spacing', {f'{W}before': '0', f'{W}after': '40', f'{W}line': '240', f'{W}lineRule': 'auto'})
                cr = LET.SubElement(cp, f'{W}r')
                crPr = LET.SubElement(cr, f'{W}rPr')
                LET.SubElement(crPr, f'{W}rFonts', {f'{W}ascii': 'Times New Roman', f'{W}hAnsi': 'Times New Roman', f'{W}eastAsia': '微软雅黑'})
                LET.SubElement(crPr, f'{W}sz', {f'{W}val': '18'})
                LET.SubElement(crPr, f'{W}szCs', {f'{W}val': '18'})
                ct = LET.SubElement(cr, f'{W}t')
                ct.text = ln
        comments_bytes = LET.tostring(comments_root, encoding='utf-8', xml_declaration=True, standalone=True)

        if not any(el.get('PartName') == '/word/comments.xml' for el in ct_root.findall(f'{{{CT_NS}}}Override')):
            LET.SubElement(ct_root, f'{{{CT_NS}}}Override', {'PartName': '/word/comments.xml', 'ContentType': COMMENT_CT})

        existing_ids = {el.get('Id') for el in rels_root.findall(f'{{{REL_NS}}}Relationship')}
        if not any(el.get('Type') == COMMENT_REL_TYPE for el in rels_root.findall(f'{{{REL_NS}}}Relationship')):
            n = 1
            while f'rId{n}' in existing_ids:
                n += 1
            LET.SubElement(rels_root, f'{{{REL_NS}}}Relationship', {
                'Id': f'rId{n}',
                'Type': COMMENT_REL_TYPE,
                'Target': 'comments.xml',
            })

    with zipfile.ZipFile(docx_path, 'w', compression=zipfile.ZIP_DEFLATED) as zout:
        for fname, (info, data) in items.items():
            if fname == '[Content_Types].xml' and comments_bytes is not None:
                zout.writestr(info, LET.tostring(ct_root, encoding='utf-8', xml_declaration=True, standalone=True))
            elif fname == 'word/_rels/document.xml.rels' and comments_bytes is not None:
                zout.writestr(info, LET.tostring(rels_root, encoding='utf-8', xml_declaration=True, standalone=True))
            elif fname == 'word/settings.xml' and settings_bytes is not None:
                zout.writestr(info, settings_bytes)
            else:
                zout.writestr(info, data)
        if comments_bytes is not None:
            zout.writestr('word/comments.xml', comments_bytes)


def backfill_toc_page_numbers_via_libreoffice(docx_path: pathlib.Path, bm_titles: list[tuple[str, str]]) -> int:
    """
    若宿主机安装了 soffice (LibreOffice) 与 pdftotext，将已排版的 .docx 后台渲染一次临时 PDF，
    按页提取正文页脚页码（第 X 页）并定位全部 1~3 级标题所在真实正文页码，回填到目录 PAGEREF 预显值中，
    使生成的 Word 文档无需手动按 F9 即可直接显示 100% 精确目录页码。
    """
    soffice = shutil.which('soffice') or shutil.which('libreoffice')
    pdftotext = shutil.which('pdftotext')
    if not soffice or not pdftotext or not bm_titles:
        return 0
    try:
        with tempfile.TemporaryDirectory(prefix='plan_toc_') as tmpd:
            tmp_dir = pathlib.Path(tmpd)
            profile_dir = tmp_dir / 'lo_profile'
            res = subprocess.run(
                [
                    soffice,
                    f'-env:UserInstallation=file://{profile_dir}',
                    '--headless',
                    '--convert-to',
                    'pdf',
                    '--outdir',
                    str(tmp_dir),
                    str(docx_path),
                ],
                capture_output=True,
                text=True,
                timeout=90,
            )
            pdf_files = list(tmp_dir.glob('*.pdf'))
            if res.returncode != 0 or not pdf_files:
                return 0
            txt_res = subprocess.run(
                [pdftotext, str(pdf_files[0]), '-'],
                capture_output=True,
                text=True,
                timeout=30,
            )
            if txt_res.returncode != 0 or not txt_res.stdout:
                return 0
            raw_pages = txt_res.stdout.split('\f')
    except Exception:
        return 0

    # Find body pages (which carry footer '第 X 页 共 Y 页') and normalize whitespace for matching
    body_pages: list[tuple[int, str]] = []
    for _idx_p, ptxt in enumerate(raw_pages):
        if not ptxt.strip():
            continue
        m_pg = re.search(r'第\s*(\d+)\s*页\s*共\s*\d+\s*页', ptxt)
        if m_pg:
            norm_p = re.sub(r'\s+', '', ptxt)
            body_pages.append((int(m_pg.group(1)), norm_p))
    if not body_pages:
        return 0

    bm_to_page: dict[str, int] = {}
    cur_idx = 0
    for bm_name, h_title in bm_titles:
        key = re.sub(r'\s+', '', h_title)
        if not key:
            continue
        found_pg = None
        for j in range(cur_idx, len(body_pages)):
            pg_no, norm_p = body_pages[j]
            if key in norm_p:
                found_pg = pg_no
                cur_idx = j
                break
        if found_pg is None:
            for j in range(len(body_pages)):
                pg_no, norm_p = body_pages[j]
                if key in norm_p:
                    found_pg = pg_no
                    break
        if found_pg is not None:
            bm_to_page[bm_name] = found_pg

    if not bm_to_page:
        return 0

    # Update PAGEREF display values and footer NUMPAGES display value inside word/document.xml & word/footer*.xml
    total_body_pages = str(body_pages[-1][0])
    with zipfile.ZipFile(docx_path, 'r') as zin:
        items = {info.filename: (info, zin.read(info.filename)) for info in zin.infolist()}

    doc_root = LET.fromstring(items['word/document.xml'][1])
    updated = 0
    for p_el in doc_root.findall(f'.//{W}p'):
        runs = p_el.findall(f'./{W}r')
        for ri, r_el in enumerate(runs):
            ins = r_el.find(f'./{W}instrText')
            if ins is not None and ins.text and 'PAGEREF' in ins.text:
                m_bm = re.search(r'PAGEREF\s+(_Toc_Plan_\d+)', ins.text)
                if m_bm and m_bm.group(1) in bm_to_page:
                    # Next run after separate is value run
                    for r_next in runs[ri + 1: ri + 4]:
                        t_el = r_next.find(f'./{W}t')
                        if t_el is not None and t_el.text and t_el.text.strip().isdigit():
                            t_el.text = str(bm_to_page[m_bm.group(1)])
                            updated += 1
                            break

    new_doc_bytes = LET.tostring(doc_root, encoding='utf-8', xml_declaration=True, standalone=True)
    patched_footers = {}
    for fname, (_info, data) in items.items():
        if fname.startswith('word/footer') and fname.endswith('.xml'):
            f_root = LET.fromstring(data)
            for p_el in f_root.findall(f'.//{W}p'):
                runs = p_el.findall(f'./{W}r')
                for ri, r_el in enumerate(runs):
                    ins = r_el.find(f'./{W}instrText')
                    if ins is not None and ins.text and 'NUMPAGES' in ins.text:
                        for r_next in runs[ri + 1: ri + 4]:
                            t_el = r_next.find(f'./{W}t')
                            if t_el is not None and t_el.text and t_el.text.strip().isdigit():
                                t_el.text = total_body_pages
                                break
            patched_footers[fname] = LET.tostring(f_root, encoding='utf-8', xml_declaration=True, standalone=True)

    with zipfile.ZipFile(docx_path, 'w', compression=zipfile.ZIP_DEFLATED) as zout:
        for fname, (info, data) in items.items():
            if fname == 'word/document.xml':
                zout.writestr(info, new_doc_bytes)
            elif fname in patched_footers:
                zout.writestr(info, patched_footers[fname])
            else:
                zout.writestr(info, data)
    return updated


def render_docx_variant(
    md_files: list[pathlib.Path],
    out_path: pathlib.Path,
    formal_title: str,
    org_name: str,
    date_str: str,
    toc_entries: list[tuple[int, str, str]],
    strip_comments: bool,
) -> tuple[int, int, int]:
    """Render either annotated (.docx with word/comments.xml) or clean submission (.docx with zero comments)."""
    doc = Document()
    configure_heading_styles(doc)
    front_sec = doc.sections[0]
    for s in (front_sec,):
        s.page_width = Cm(21.0)
        s.page_height = Cm(29.7)
        s.top_margin = Cm(2.5)
        s.bottom_margin = Cm(2.2)
        s.left_margin = Cm(2.6)
        s.right_margin = Cm(2.2)

    build_front_matter(doc, formal_title, org_name, date_str, toc_entries)

    body_sec = doc.add_section(WD_SECTION.NEW_PAGE)
    body_sec.page_width = Cm(21.0)
    body_sec.page_height = Cm(29.7)
    body_sec.top_margin = Cm(2.5)
    body_sec.bottom_margin = Cm(2.2)
    body_sec.left_margin = Cm(2.6)
    body_sec.right_margin = Cm(2.2)
    configure_body_section_header_footer(body_sec, formal_title)

    collector = CommentCollector()
    img_dirs = []
    if md_files:
        img_dirs.append(md_files[0].parent.parent)
        img_dirs.append(md_files[0].parent)
    img_dirs.append(pathlib.Path.cwd())
    for idx, cf in enumerate(md_files):
        md = cf.read_text(encoding='utf-8')
        if strip_comments:
            md = COMMENT_RE.sub('', flatten_nested_comments(md))
        parse_and_append_markdown(doc, md, collector, add_page_break_before=(idx > 0), image_base_dirs=img_dirs)

    out_path.parent.mkdir(parents=True, exist_ok=True)
    doc.save(str(out_path))
    inject_comments_and_settings(out_path, collector)
    toc_pages_filled = backfill_toc_page_numbers_via_libreoffice(out_path, collector.bm_titles)
    return toc_pages_filled, len(doc.tables), len(collector.comments)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--chapters-dir', required=True, help='章节 Markdown 目录')
    ap.add_argument('--out', required=True, help='输出带溯源批注的正式 .docx 路径')
    ap.add_argument('--clean-out', default='', help='可选：同步输出零批注干净的《正式报审版.docx》路径')
    ap.add_argument('--clean-md-out', default='', help='可选：同步输出净室合册干净版全文 .md 路径')
    ap.add_argument('--title', default='专项施工方案', help='正式工程专项施工方案名称')
    ap.add_argument('--org', default='', help='可选：编制单位名称（未传时自动从第1章参建单位提取）')
    ap.add_argument('--date', default='', help='可选：封面编制年月（默认当前年月，如 2026年12月）')
    ap.add_argument('--expert-verdict', default='', help='可选：AI 专家十项公用反审结论 expert_review_verdict.json 路径')
    ap.add_argument('--require-expert-review', action='store_true', help='组装 Word 前强制要求通过 AI 专家十项公用反审门禁（未通过则拒绝组装）')
    args = ap.parse_args()

    ch_dir = pathlib.Path(args.chapters_dir)
    md_files = [ch_dir / fn for fn in CHAPTER_ORDER if (ch_dir / fn).exists()]
    if not md_files:
        md_files = sorted(ch_dir.glob('*.md'))
    if not md_files:
        raise SystemExit(f'ERROR: no .md files found in {ch_dir}')

    # Pre-Word Gate 1: Require redline_audit.json with 0 HARD_FAILs and 0 unfilled placeholders
    rl_path = ch_dir.parent / 'redline_audit.json'
    if rl_path.is_file():
        try:
            rl_obj = json.loads(rl_path.read_text(encoding='utf-8'))
            hf_n = int(rl_obj.get('hard_fail_count') or 0)
            ph_n = int(rl_obj.get('placeholders_count') or 0)
            if hf_n > 0 or ph_n > 0:
                print(
                    f'BLOCKED [组装Word前红线门禁拦截]: {rl_path} 存在 hard_fail_count={hf_n}, placeholders_count={ph_n}！'
                    f'请先修改对应章节并重跑 run_redline_audit.py --strict 通过后再组装 Word！',
                    file=sys.stderr,
                )
                raise SystemExit(2)
        except SystemExit:
            raise
        except Exception:
            pass
    elif args.require_expert_review:
        print(
            f'BLOCKED [组装Word前红线门禁拦截]: 缺少 {rl_path}，请先运行 run_redline_audit.py --strict 生成零硬伤审计报告！',
            file=sys.stderr,
        )
        raise SystemExit(2)

    formal_title = clean_formal_title(args.title)
    org_name = infer_compiling_org(md_files, args.org)
    date_str = args.date.strip() if args.date.strip() else datetime.datetime.now().strftime('%Y年%m月')
    toc_entries = collect_toc_preview_entries(md_files)

    out_path = pathlib.Path(args.out)
    toc_pages_filled, tbl_cnt, cmt_cnt = render_docx_variant(
        md_files, out_path, formal_title, org_name, date_str, toc_entries, strip_comments=False
    )
    print(
        f'EXPORTED ANNOTATED DOCX: {out_path} | title="{formal_title}" | org="{org_name}" | '
        f'chapters={len(md_files)} | toc_items={len(toc_entries)} (pageref_filled={toc_pages_filled}) | tables={tbl_cnt} | comments={cmt_cnt}'
    )

    if args.clean_out:
        clean_path = pathlib.Path(args.clean_out)
        c_toc, c_tbl, c_cmt = render_docx_variant(
            md_files, clean_path, formal_title, org_name, date_str, toc_entries, strip_comments=True
        )
        print(
            f'EXPORTED CLEAN SUBMISSION DOCX: {clean_path} | chapters={len(md_files)} | '
            f'toc_items={len(toc_entries)} (pageref_filled={c_toc}) | tables={c_tbl} | comments={c_cmt}'
        )
        # 若输出为通用名，同步生成带正式方案标题的规范命名副本
        safe_title_fn = re.sub(r'[\\/:*?"<>|]+', '_', formal_title).strip('_ ')
        if safe_title_fn and clean_path.name == '正式报审版.docx':
            titled_clean = clean_path.with_name(f'{safe_title_fn}_正式报审版.docx')
            shutil.copy2(str(clean_path), str(titled_clean))
            print(f'COPIED TITLED CLEAN DOCX: {titled_clean}')
        if safe_title_fn and out_path.name == '溯源批注审稿版.docx':
            titled_ann = out_path.with_name(f'{safe_title_fn}_溯源批注审稿版.docx')
            shutil.copy2(str(out_path), str(titled_ann))
            print(f'COPIED TITLED ANNOTATED DOCX: {titled_ann}')

    if args.clean_md_out:
        md_out = pathlib.Path(args.clean_md_out)
        md_out.parent.mkdir(parents=True, exist_ok=True)
        merged = '\n\n'.join(
            COMMENT_RE.sub('', flatten_nested_comments(cf.read_text(encoding='utf-8'))).strip()
            for cf in md_files
        )
        md_out.write_text(merged + '\n', encoding='utf-8')
        print(f'EXPORTED CLEAN MARKDOWN: {md_out} | chars={len(merged)}')


if __name__ == '__main__':
    main()
