#!/usr/bin/env python3
"""
search_ingested.py — 零考题硬编码、零本地标准号正则的资料精准归集器与第5～8章双源技术书汇编器。

设计原则：
1. 路径解析兼容任意 cwd（优先绝对路径、cwd 相对路径、ing/extracted/<basename>）；
2. 子部位清单 100% 动态取自 cad_frames/*.json 与 cad_catalog.json（零考题写死词表）；
3. Tier-1 技术书引用的标准号直接委托 rag-go `POST /api/v1/standards/check-batch` 提取（零本地 STD_CODE_RE）；
4. 第 5～8 章技术书汇编（`ch5_8_tech_specs_digest.md`）按纯语义标题分类筛选，零具体设计院节号硬编码，
   自动过滤旧文本中“有限空间”过时行并完整保留环保、水保、安全文明与质量验收条款。
"""
from __future__ import annotations

import argparse
import json
import os
import pathlib
import re
import urllib.request

TIER_LABELS = {
    1: 'Tier-1 最高权威｜正式施工蓝图(.dwg/.dxf/矢量或盖章蓝图)/技联单/技术要求（几何尺寸、桩号高程、净距、支护参数、工程量唯一最高准则！）',
    2: 'Tier-2 次高权威｜实施性策划/总布置与风水电规划图/专项临电施组/最新进度/人员证照应急台账',
    3: 'Tier-3 前期规划与统计汇总表｜早期施工组织设计/旧特性统计汇总表（凡尺寸、高程、工程量与 Tier-1 冲突的，一律以 Tier-1 为准！）',
    4: 'Tier-4 专项背景与兜底｜可研地勘水文气象专节 & EPC合同清单',
}

TECH_DOC_NO_RE = re.compile(r'(?:[A-Z]{2,8}-[A-Z0-9-]{3,}|[\u4e00-\u9fff]{1,6}〔\d{4}〕\d+号|第?\d{1,4}号(?:设计通知单|技术联系单))')


def _resolve_extracted_paths(rec: dict, ing: pathlib.Path) -> list[pathlib.Path]:
    raw_list = rec.get('extracted_parts') or ([rec.get('extracted')] if rec.get('extracted') else [])
    found: list[pathlib.Path] = []
    for rp in raw_list:
        if not rp:
            continue
        p = pathlib.Path(str(rp))
        candidates = [p, ing / 'extracted' / p.name]
        if not p.is_absolute():
            candidates.insert(1, ing.parent / p)
        for cand in candidates:
            if cand.is_file():
                found.append(cand)
                break
    return found


def _load_record_text(rec: dict, ing: pathlib.Path, paired_pdf_texts: dict[str, str]) -> str:
    parts = _resolve_extracted_paths(rec, ing)
    if not parts:
        return ''
    txt = '\n'.join(ep.read_text(encoding='utf-8', errors='ignore') for ep in parts)
    if rec.get('path') in paired_pdf_texts:
        txt = txt + '\n' + paired_pdf_texts[rec['path']]
    return txt


def build_ocr_tolerant_regex(keywords: list[str]) -> re.Pattern:
    pats = []
    suffixes = ('洞', '室', '井', '坝', '桥', '坡', '坑', '渠', '站', '厂')
    for kw in keywords:
        kw = kw.strip()
        if not kw:
            continue
        pats.append(r'\s{0,3}'.join(re.escape(ch) for ch in kw))
        if len(kw) >= 3 and kw.endswith(suffixes):
            stem_pat = r'\s{0,2}'.join(re.escape(ch) for ch in kw[:-1])
            pats.append(f'{stem_pat}[\\u4e00-\\u9fff]{{0,3}}{re.escape(kw[-1])}')
    return re.compile('|'.join(pats), re.IGNORECASE)


def _extract_codes_from_rag_go(texts: list[str], rag_url: str) -> list[str]:
    if not texts:
        return []
    sample = '\n'.join(t[:6000] for t in texts)[:45000]
    url = f"{rag_url.rstrip('/')}/api/v1/standards/check-batch"
    headers = {'Content-Type': 'application/json'}
    token = os.environ.get('RAG_V2_TOKEN', '').strip()
    if token:
        headers['Authorization'] = f'Bearer {token}'
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    req = urllib.request.Request(
        url,
        data=json.dumps({'texts': [sample]}, ensure_ascii=False).encode('utf-8'),
        headers=headers,
        method='POST',
    )
    try:
        with opener.open(req, timeout=12) as resp:
            data = json.loads(resp.read().decode('utf-8'))
            return sorted({str(c).strip() for c in (data.get('extracted_codes') or []) if str(c).strip()})
    except Exception:
        return []


def collect_dynamic_cad_subparts(ing: pathlib.Path) -> list[str]:
    """Derive drawing frame titles, detail sub-views, and embedded table titles dynamically from CAD JSONs."""
    items: list[str] = []
    seen: set[str] = set()
    noise = (
        '局部施工绘图坐标', '未检出指北针', '严禁凭猜测', '说明', '目录', '封面', '图例',
        '勘测设计研究院', 'ENGINEERING CORPOR', '施工详图 | 阶段', '强制性条文条款',
        '审定', '校核', '批准', '执行规范', '编号 | 名称', '图纸比例',
    )

    def _add(label: str) -> None:
        s = re.sub(r'\s+', ' ', str(label or '')).strip()
        if (
            2 <= len(s) <= 44
            and not any(n in s for n in noise)
            and not re.match(r'^0(?:\.\d+)?A\d$', s, flags=re.I)
            and not re.match(r'^0\s*\|\s*\d+\s*\|\s*\d+', s)
            and not re.match(r'^\d{4}\.\d{2}$', s)
            and s not in seen
        ):
            seen.add(s)
            items.append(s)

    cad_cat_p = ing / 'cad_catalog.json'
    if cad_cat_p.is_file():
        try:
            cat = json.loads(cad_cat_p.read_text(encoding='utf-8', errors='ignore'))
            for d in (cat.get('drawings') or []):
                for fr in (d.get('frames') or []):
                    _add(fr.get('title') or '')
                for tt in (d.get('table_titles') or []):
                    _add(tt)
        except Exception:
            pass

    frames_dir = ing / 'cad_frames'
    if frames_dir.is_dir():
        for cjf in sorted(frames_dir.glob('*.json')):
            if any(k in cjf.name for k in ('地质平面图', '总布置')):
                continue
            try:
                cf = json.loads(cjf.read_text(encoding='utf-8', errors='ignore'))
            except Exception:
                continue
            for fr in (cf.get('frames') or []):
                _add(fr.get('title') or '')
            for sv in (cf.get('sub_views') or []):
                _add(sv.get('title') or '')
    return items[:40]


def build_blueprint_hard_facts_banner(
    t1_texts: list[tuple[str, str]],
    dynamic_subparts: list[str],
    rag_url: str,
) -> str:
    axis_dims, key_clauses, tech_spec_notes = [], [], []
    seen_ax, seen_cl, seen_ts = set(), set(), set()

    for fname, txt in t1_texts:
        for m in re.finditer(r'\b(\d{4,6}(?:\.\d+)?)\s*\(AXIS_DIM\)', txt):
            val_mm = float(m.group(1))
            if val_mm >= 10000:
                key = (fname, round(val_mm, 1))
                if key not in seen_ax:
                    seen_ax.add(key)
                    axis_dims.append(f"《{fname}》轴网总标注 `{m.group(1)}(AXIS_DIM)` = **{round(val_mm/1000.0, 3):g}m**")
        for m_ch in re.finditer(r'(水平链|竖向链)\[图框[^\]]+\][^\n]+', txt):
            k_ch = (fname, m_ch.group(0)[:100])
            if k_ch not in seen_ax:
                seen_ax.add(k_ch)
                axis_dims.append(f"《{fname}》{m_ch.group(0).strip()}")
        for m_or in re.finditer(r'orientation_verified=(?:true|false)[^\n]*', txt):
            cl_or = m_or.group(0).strip()
            if cl_or not in seen_cl:
                seen_cl.add(cl_or)
                key_clauses.append(f"《{fname}》方位结论：{cl_or}")
        if any(k in fname for k in ('技术要求', '技术联系单', '技联', '设计通知单')):
            doc_nos = list(dict.fromkeys(TECH_DOC_NO_RE.findall(txt[:5000])))[:6]
            doc_s = '、'.join(doc_nos) if doc_nos else '见正文文号'
            entry = f"《{fname}》（文号：{doc_s}）→ 须在正文与第4～7章落地具体定量条款"
            if entry not in seen_ts:
                seen_ts.add(entry)
                tech_spec_notes.append(entry)
        for pat in (
            r'[^。；\n]{0,18}(?:使用年限|设计年限)[^。；\n]{1,36}',
            r'[^。；\n]{0,15}(?:断层|f[-_]?\d+|F\d+)[^。；\n]{0,30}(?:桩号|[Kk]\d+\+\d+)[^。；\n]{0,40}',
        ):
            for m in re.finditer(pat, txt):
                cl = re.sub(r'\s+', ' ', m.group(0)).strip(' ；，,|-')
                if 6 <= len(cl) <= 130 and cl not in seen_cl:
                    seen_cl.add(cl)
                    key_clauses.append(f"《{fname}》：`{cl}`")

    t1_std_codes = _extract_codes_from_rag_go([t for _fn, t in t1_texts], rag_url)

    lines = [
        '\n## 【零幻觉必核：Tier-1 施工蓝图硬事实自动核对账本（写第1/3/4章前必须逐条对齐！）】',
        '- **铁律1（轴网实标尺寸与明细表实计数量优先于封面/图签旧标题）**：正文与表格必须采用图内 `AXIS_DIM` / 尺寸链实标尺寸，构件数量按明细表实计填写。',
        '- **铁律2（子图框与详图覆盖零遗漏）**：下方列出的子图框与表名均源自本项目 CAD 矢量解析，须在第1.1.2节与第4章核销覆盖。',
    ]
    if axis_dims:
        lines.append('- **检出轴网/尺寸链实标值**：' + '；'.join(axis_dims[:12]))
    if dynamic_subparts:
        lines.append('- **检出本项目 CAD 子图框/详图子视图/表名（动态提取）**：' + '；'.join(f"`{x}`" for x in dynamic_subparts[:24]))
    if t1_std_codes:
        lines.append('- **检出蓝图/技术要求显式引用标准（rag-go 单一真源提取）**：' + '、'.join(f"`{c}`" for c in t1_std_codes[:28]))
    if tech_spec_notes:
        lines.append('- **本项目专用〈施工技术要求/技联单/设计通知单〉必落清单**：\n  - ' + '\n  - '.join(tech_spec_notes[:12]))
    if key_clauses:
        lines.append('- **检出蓝图设计说明定量约束**：\n  - ' + '\n  - '.join(key_clauses[:16]))
    return '\n'.join(lines) + '\n'


def merge_windows(spans: list[tuple[int, int]]) -> list[tuple[int, int]]:
    if not spans:
        return []
    spans = sorted(spans)
    merged = [spans[0]]
    for s, e in spans[1:]:
        ps, pe = merged[-1]
        if s <= pe + 150:
            merged[-1] = (ps, max(pe, e))
        else:
            merged.append((s, e))
    return merged


def _split_heading_sections(text: str) -> list[tuple[str, str]]:
    sections: list[tuple[str, str]] = []
    cur_h = '总则'
    cur_lines: list[str] = []
    heading_rx = re.compile(r'^(?:第[一二三四五六七八九十\d]+[章节篇]\s*\S+|\d+(?:\.\d+){0,2}\s+[\u4e00-\u9fffA-Za-z][^.\u2026·]{1,42})$')
    for ln in text.splitlines():
        s = ln.strip()
        if not s or s.count('.') >= 6 or s.count('…') >= 3 or s.count('·') >= 6:
            continue
        if len(s) <= 52 and heading_rx.match(s) and not s.endswith(('。', '；', '，')):
            if cur_lines:
                sections.append((cur_h, '\n'.join(cur_lines)))
            cur_h = s
            cur_lines = [s]
        else:
            cur_lines.append(s)
    if cur_lines:
        sections.append((cur_h, '\n'.join(cur_lines)))
    return sections


def _filter_obsolete_confined_space(body: str) -> tuple[str, int]:
    kept: list[str] = []
    dropped = 0
    for ln in body.splitlines():
        if '有限空间' in ln or re.search(r'GB\s*46768', ln):
            dropped += 1
            continue
        kept.append(ln)
    return '\n'.join(kept), dropped


def _take_section_budget(sections: list[tuple[str, str]], keep_fn, cap_chars: int) -> tuple[str, int]:
    out_parts: list[str] = []
    used = 0
    dropped_total = 0
    for h, b in sections:
        if not keep_fn(h, b):
            continue
        cleaned, dropped = _filter_obsolete_confined_space(b)
        dropped_total += dropped
        cleaned = re.sub(r'\n{3,}', '\n\n', cleaned).strip()
        if not cleaned:
            continue
        if used + len(cleaned) > cap_chars:
            rem = cap_chars - used
            if rem < 250:
                break
            out_parts.append(cleaned[:rem] + '\n…（本节已达汇编上限，完整原文见 extracted/）')
            break
        out_parts.append(cleaned)
        used += len(cleaned) + 2
    return '\n\n'.join(out_parts), dropped_total


def build_ch5_8_tech_specs_digest(
    records: list[dict],
    paired_pdf_texts: dict[str, str],
    ing: pathlib.Path,
    title: str,
) -> tuple[pathlib.Path, int]:
    """Build <ingest-dir>/ch5_8_tech_specs_digest.md using pure semantic heading selection (zero doc section numbers)."""
    t_str = title or ''
    topic_rules = [
        ('爆破', ('开挖', '洞', '井', '边坡', '爆破', '路')),
        ('隧洞', ('洞', '厂房', '井', '岩壁')),
        ('洞挖', ('洞', '厂房', '井', '岩壁')),
        ('通风', ('洞', '厂房', '井', '岩壁')),
        ('排烟', ('洞', '厂房', '井', '岩壁')),
        ('竖井', ('井', '竖井', '斜井')),
        ('明挖', ('边坡', '路', '基础', '明挖')),
        ('基坑', ('边坡', '路', '基础', '明挖', '池', '土建')),
        ('混凝土', ('混凝土', '梁', '牛腿', '池', '土建', '拌和站', '污水')),
        ('模板', ('混凝土', '梁', '牛腿', '池', '土建', '拌和站', '污水')),
        ('钢筋', ('混凝土', '梁', '牛腿', '池', '土建', '拌和站', '污水')),
        ('机电', ('钢结构', '封装', '安拆', '安装', '吊装', '生产系统')),
        ('金属结构', ('钢结构', '封装', '安拆', '安装', '吊装', '生产系统')),
        ('起重', ('钢结构', '封装', '安拆', '安装', '吊装', '生产系统', '梁')),
        ('吊装', ('钢结构', '封装', '安拆', '安装', '吊装', '生产系统', '梁')),
        ('灌浆', ('支护', '灌浆', '锚', '岩壁')),
        ('锚固', ('支护', '灌浆', '锚', '岩壁')),
    ]
    universal_safety_terms = (
        '总则', '编制说明', '管理原则', '管理目标', '总体要求', '基本要求',
        '施工区域', '工地运输', '交通', '脚手架', '高处作业', '施工用电',
        '临时用电', '电气', '消防', '防火', '动火', '危险源', '应急', '文明施工',
        '劳动保护', '安全防护', '机械', '特种设备', '气瓶', '氧气', '乙炔', '排水',
    )
    water_soil_terms = (
        '总则', '一般规定', '措施计划', '土石方', '表土', '土地整治', '弃渣',
        '挡护', '护坡', '植物', '绿化', '植被', '临时覆盖', '恢复', '维护', '验收',
    )

    def _safety_keep(h: str, _b: str) -> bool:
        if any(g in h for g in universal_safety_terms):
            return True
        return any((term in h) and any(tk in t_str for tk in triggers) for term, triggers in topic_rules)

    buckets: dict[str, list[tuple[str, str]]] = {'A': [], 'B': [], 'C': [], 'D': [], 'E': []}
    for rec in records:
        if rec.get('read_mode') == 'paired_cad_use_maiyulao_plugin':
            continue
        rel = rec.get('rel', '')
        p_obj = pathlib.Path(rel)
        name = p_obj.name
        near = f'{p_obj.parent.name}/{name}' if p_obj.parent.name else name
        if '安全文明' in name:
            txt = _load_record_text(rec, ing, paired_pdf_texts)
            if txt:
                buckets['A'].append((rel, txt))
        elif '环境保护' in name and ('技术要求' in name or '规范' in name or '管理' in name):
            txt = _load_record_text(rec, ing, paired_pdf_texts)
            if txt:
                buckets['B'].append((rel, txt))
        elif '水土保持' in name and ('技术要求' in name or '规范' in name or '管理' in name):
            txt = _load_record_text(rec, ing, paired_pdf_texts)
            if txt:
                buckets['C'].append((rel, txt))
        elif any(k in name for k in ('技术要求', '技术联系单', '技联', '设计通知单', '排水回用及应急引排')) and rec.get('authority_tier', 3) <= 2:
            txt = _load_record_text(rec, ing, paired_pdf_texts)
            if txt:
                buckets['D'].append((rel, txt))
        elif any(k in name for k in ('人员构成', '班子成员', '部门职责', '特种作业', '证书', '应急物资', '医疗物资', '应急台账')) or any(k in near for k in ('防洪度汛', '应急')):
            txt = _load_record_text(rec, ing, paired_pdf_texts)
            if txt:
                buckets['E'].append((rel, txt))

    out_lines = [
        '# 第 5～8 章设计院技术书与台账双源全量汇编（`ch5_8_tech_specs_digest.md`）\n',
        '> **Wave 2 编制铁律（双源应写尽写 + 废旧雷区净化）**：',
        '> 1. 无字数上限！将现行国行标（`frozen_standards.json`）与下方设计院技术书（安全文明/环保/水保/本专业技术要求）适用条款逐节完整落入第 5～8 章，严禁缩写成大纲。',
        '> 2. 净除旧模板 4 颗雷区：① 电力/抽蓄禁写“有限空间”（本文件已过滤旧行）；② 禁写有害物/危废掩埋焚烧；③ 禁写建设单位组织危大验收（须施工总承包单位组织）；④ 禁写已淘汰“1211灭火器”。\n',
    ]

    # A: 安全文明
    out_lines.append('\n## A. 项目《安全文明施工技术要求》')
    if not buckets['A']:
        out_lines.append('（资料包未检出安全文明施工技术要求文件）')
    else:
        per_cap = max(8000, 42000 // len(buckets['A']))
        for rel, txt in buckets['A']:
            body_a, dr_a = _take_section_budget(_split_heading_sections(txt), _safety_keep, per_cap)
            out_lines.append(f'\n### 来源：`{rel}`（原长 {len(txt)} 字，语义精选 {len(body_a)} 字，过滤“有限空间”旧行 {dr_a} 行）\n{body_a}')

    # B: 环境保护
    out_lines.append('\n## B. 项目《环境保护施工技术要求》')
    if not buckets['B']:
        out_lines.append('（资料包未检出环境保护施工技术要求文件）')
    else:
        per_cap = max(6000, 22000 // len(buckets['B']))
        for rel, txt in buckets['B']:
            body_b, _ = _take_section_budget(_split_heading_sections(txt), lambda _h, _b: True, per_cap)
            out_lines.append(f'\n### 来源：`{rel}`（原长 {len(txt)} 字，保留 {len(body_b)} 字）\n{body_b}')

    # C: 水土保持
    out_lines.append('\n## C. 项目《水土保持施工技术要求》')
    if not buckets['C']:
        out_lines.append('（资料包未检出水土保持施工技术要求文件）')
    else:
        per_cap = max(6000, 20000 // len(buckets['C']))
        for rel, txt in buckets['C']:
            body_c, _ = _take_section_budget(
                _split_heading_sections(txt),
                lambda h, _b: any(k in h for k in water_soil_terms),
                per_cap,
            )
            out_lines.append(f'\n### 来源：`{rel}`（原长 {len(txt)} 字，语义提取 {len(body_c)} 字）\n{body_c}')

    # D: 本专业技术要求/技联单/排水回用
    out_lines.append('\n## D. 本专业《施工技术要求》/技联单/排水回用方案（质量检验、验收偏差与回用条款）')
    if not buckets['D']:
        out_lines.append('（资料包未检出其他专业施工技术要求/排水回用文件）')
    else:
        d_budget, d_used = 18000, 0
        q_rx = re.compile(r'质量|检验|验收|允许偏差|检测|抽查|试验|养护|温控|排水回用|应急引排|回用|不外排|零排放')
        for rel, txt in buckets['D']:
            if d_used >= d_budget:
                break
            per_d = min(6500, d_budget - d_used)
            spans = [(max(0, m.start() - 180), min(len(txt), m.end() + 420)) for m in q_rx.finditer(txt)]
            chunks_d: list[str] = []
            used_f = 0
            for s, e in merge_windows(spans):
                if used_f >= per_d:
                    break
                seg, _ = _filter_obsolete_confined_space(txt[s : min(e, s + (per_d - used_f))].strip())
                seg = re.sub(r'\n{3,}', '\n\n', seg)
                if seg:
                    chunks_d.append(seg)
                    used_f += len(seg) + 3
            if chunks_d:
                body_d = '\n…\n'.join(chunks_d)
                d_used += len(body_d)
                out_lines.append(f'\n### 来源：`{rel}`（摘录质量验收/回用窗口 {len(body_d)} 字）\n{body_d}')

    # E: 人员证照与应急台账
    out_lines.append('\n## E. 项目部主要人员构成、特种作业证书与应急台账')
    if not buckets['E']:
        out_lines.append('（资料包未检出人员构成/证照/应急台账文件）')
    else:
        e_budget, e_used = 12000, 0
        for rel, txt in buckets['E']:
            if e_used >= e_budget:
                break
            per_e = min(5000, e_budget - e_used)
            body_e, _ = _filter_obsolete_confined_space(txt[:per_e].strip())
            body_e = re.sub(r'\n{3,}', '\n\n', body_e)
            if body_e:
                e_used += len(body_e)
                out_lines.append(f'\n### 来源：`{rel}`（摘录 {len(body_e)} 字 / 原长 {len(txt)} 字）\n{body_e}')

    digest_text = '\n'.join(out_lines).strip() + '\n'
    raw_b = digest_text.encode('utf-8')
    if len(raw_b) > 340000:
        digest_text = raw_b[:340000].decode('utf-8', errors='ignore') + '\n…（已达 340KB 安全读档上限）\n'
    digest_path = ing / 'ch5_8_tech_specs_digest.md'
    digest_path.write_text(digest_text, encoding='utf-8')
    return digest_path, len(digest_text.encode('utf-8'))


def expand_document_toc(ing: pathlib.Path, doc_query: str, section_filter: str = '') -> None:
    """PageIndex L2 drilldown: print the full L1-L4 section tree and table list for matching document(s)."""
    cat_path = ing / 'materials_catalog.json'
    if not cat_path.is_file():
        raise SystemExit(f'ERROR: materials_catalog.json not found at {cat_path}')
    cat = json.loads(cat_path.read_text(encoding='utf-8'))
    q_low = doc_query.strip().lower()
    sf_low = section_filter.strip().lower()
    matches = [
        f for f in (cat.get('files') or [])
        if q_low in str(f.get('rel') or '').lower() or q_low in pathlib.Path(str(f.get('rel') or '')).name.lower()
    ]
    if not matches:
        raise SystemExit(f'NO MATCH for --expand-doc "{doc_query}" in {cat_path}')

    lines: list[str] = [f'# 目录树下钻结果（匹配 `{doc_query}`，共 {len(matches)} 份）']
    for f in matches:
        parts = ', '.join(f'`{p}`' for p in (f.get('extracted_parts') or [])) or '（无独立提取文件）'
        lines.append(f"\n## `{f.get('rel')}`")
        lines.append(
            f"- Tier-{f.get('authority_tier')} ｜ mode=`{f.get('read_mode')}` ｜ toc=`{f.get('toc_source') or 'none'}` ｜ chars=`{f.get('chars')}` ｜ 分卷：{parts}"
        )
        tables = f.get('tables') or []
        if tables:
            lines.append(f'- 表格清单（{len(tables)} 张）：')
            for t in tables:
                if sf_low and sf_low not in str(t).lower():
                    continue
                lines.append(f'  - `{t}`')
        secs = f.get('sections') or []
        lines.append(f'- 完整章节树（{len(secs)} 项）：')
        for sc in secs:
            title = str(sc.get('title') or '')
            if sf_low and sf_low not in title.lower():
                continue
            lvl = max(1, min(4, int(sc.get('level') or 1)))
            indent = '  ' * lvl
            pg = f" p.{sc['page']}" if sc.get('page') is not None else ''
            lines.append(
                f"{indent}- [L{lvl}] `{sc.get('part_file')}` L{sc.get('start_line')}-{sc.get('end_line')}{pg}：{title}"
            )
    print('\n'.join(lines))


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument('--ingest-dir', required=True, help='ingest_upstream.py 输出目录')
    ap.add_argument('--keywords', default='', help='逗号分隔的目标部位/专题关键词（与 --expand-doc 二选一）')
    ap.add_argument('--expand-doc', default='', help='PageIndex L2 下钻：按文件名片段展开该文件完整 L1-L4 目录树与表格清单')
    ap.add_argument('--section-filter', default='', help='配合 --expand-doc 使用：仅显示标题/表名包含该关键词的节点')
    ap.add_argument('--title', default='', help='方案正式全称')
    ap.add_argument('--rag-url', default='', help='rag-go 服务地址（默认 $RAG_V2_BASE_URL 或 http://127.0.0.1:8082）')
    ap.add_argument('--window', type=int, default=1300, help='单次命中前后截取字符半径')
    ap.add_argument('--max-per-file', type=int, default=18000, help='普通长文档最多输出聚合字符数')
    ap.add_argument('--out', default='', help='输出 focused_context.md 路径')
    args = ap.parse_args()

    ing = pathlib.Path(args.ingest_dir)
    if args.expand_doc.strip():
        expand_document_toc(ing, args.expand_doc.strip(), args.section_filter.strip())
        return
    idx_path = ing / 'index.json'
    if not idx_path.exists():
        raise SystemExit(f'ERROR: index.json not found at {idx_path}')
    rag_url = (args.rag_url or os.environ.get('RAG_V2_BASE_URL') or 'http://127.0.0.1:8082').rstrip('/')

    index = json.loads(idx_path.read_text(encoding='utf-8'))
    kws = [k.strip() for k in re.split(r'[,，;；]+', args.keywords) if k.strip()]
    if not kws:
        raise SystemExit('ERROR: --keywords must contain at least one keyword (or pass --expand-doc)')
    rx = build_ocr_tolerant_regex(kws)

    out_sections = [
        f'# 目标部位精准检索聚合摘要（关键词：{", ".join(kws)}）\n',
        '> **权威优先级**：Tier-1（正式蓝图CAD/技联单/技术要求） > Tier-2（策划/总布置/临电/进度/台账） > Tier-3（早期施组/统计汇总表） > Tier-4（可研/地勘/合同清单）。',
    ]

    cad_cat_path = ing / 'cad_catalog.json'
    if cad_cat_path.exists():
        cad_cat = json.loads(cad_cat_path.read_text(encoding='utf-8'))
        drawings = cad_cat.get('drawings', [])
        if drawings:
            out_sections.append('\n## 【路径一：矢量图纸清单】')
            for d in drawings:
                out_sections.append(
                    f'- `[Tier-{d.get("authority_tier", 1)}]` `{d.get("rel")}` → `{d.get("path")}` '
                    f'（子图框:{d.get("frames_count", 0)}，内嵌表:{d.get("tables_count", 0)}，说明:{d.get("notes_count", 0)}）'
                )
        vlm_files = cad_cat.get('vlm_fallback_files', [])
        if vlm_files:
            out_sections.append('\n## 【路径二：无矢量源且无文字层的扫描件兜底清单】')
            for vf in vlm_files:
                imgs_s = ', '.join(vf.get('vlm_images', [])[:8])
                out_sections.append(
                    f'- `[Tier-{vf.get("authority_tier", 1)}]` `{vf.get("rel")}`（共 {vf.get("pages", 1)} 页）→ `{imgs_s}`'
                )

    records = sorted(
        index.get('records', []),
        key=lambda r: (r.get('authority_tier', 3), 0 if r.get('ext') in ('.dwg', '.dxf') else 1, r.get('rel', '')),
    )

    paired_pdf_texts: dict[str, str] = {}
    for rec in records:
        if rec.get('read_mode') == 'paired_cad_use_maiyulao_plugin' and rec.get('paired_cad'):
            joined_p = _load_record_text(rec, ing, {})
            if len(joined_p) >= 500:
                paired_pdf_texts.setdefault(rec['paired_cad'], '')
                paired_pdf_texts[rec['paired_cad']] += '\n[配对矢量PDF补充文字层]\n' + joined_p[:60000]

    hit_files = 0
    total_hits = 0
    t1_fact_sources: list[tuple[str, str]] = []
    body_sections: list[str] = []
    for rec in records:
        if rec.get('read_mode') == 'paired_cad_use_maiyulao_plugin':
            continue
        text = _load_record_text(rec, ing, paired_pdf_texts)
        if not text:
            continue
        tier = rec.get('authority_tier', 3)
        rel = rec.get('rel', '')
        name = pathlib.Path(rel).name
        matches = list(rx.finditer(text))
        file_name_hit = bool(rx.search(name))
        is_t1_master_cad = (tier == 1 and rec.get('ext') in ('.dwg', '.dxf') and '布置图' in name)
        is_layout_cad = (tier == 2 and rec.get('ext') in ('.dwg', '.dxf'))
        is_companion = any(k in name for k in (
            '实施性策划', '计算书', '工程量', '起重性能表', '人员构成', '班子成员', '部门职责',
            '特种作业', '证书', '应急物资', '医疗物资', '应急台账',
            '安全文明', '环境保护', '水土保持', '技术要求', '总进度', '试验', '地质', '水文', '气象', '合同',
        ))
        if not (matches or (tier == 1 and file_name_hit) or is_t1_master_cad or is_layout_cad or is_companion):
            continue

        hit_files += 1
        total_hits += len(matches)
        if tier == 1 and not any(n in rel for n in ('安全文明', '水土保持', '环境保护', '特性统计')):
            t1_fact_sources.append((pathlib.Path(rel).name, text[:180000]))
        body_sections.append(f'\n## 【{TIER_LABELS.get(tier, TIER_LABELS[3])}】\n### 文件：`{rel}`（命中 {len(matches)} 处，全长 {len(text)} 字）')

        if tier == 1 and (rec.get('ext') in ('.dwg', '.dxf') or len(text) <= 25000):
            body_sections.append(text[:120000].strip() + '\n')
            continue
        if is_layout_cad and len(matches) <= 2:
            body_sections.append(text[:35000].strip() + '\n')
            continue
        if not matches and is_companion:
            cap_comp = 10000 if any(k in name for k in ('计算书', '实施性策划', '人员构成', '班子成员', '部门职责', '证书', '应急物资', '医疗物资', '应急台账', '起重性能表')) else 4500
            comp_excerpt = re.sub(r"\n{3,}", "\n\n", text[:cap_comp].strip())
            body_sections.append(f'\n#### 核心配套文件摘要（0～{min(len(text), cap_comp)}）\n{comp_excerpt}\n')
            continue

        file_cap = 18000 if (tier == 1 or any(k in rel for k in ('技术要求', '招标', '地质', '水文'))) else min(args.max_per_file, 15000)
        raw_spans = [(max(0, m.start() - args.window), min(len(text), m.end() + args.window)) for m in matches]
        merged = merge_windows(raw_spans)
        scored = []
        for s, e in merged:
            chunk = text[s:e]
            cnt = len(rx.findall(chunk))
            dot_ratio = (chunk.count('.') + chunk.count('…') + chunk.count('·')) / max(1, len(chunk))
            scored.append((max(1, cnt) * (0.2 if dot_ratio > 0.08 else 1.0), s, e))
        scored.sort(key=lambda x: (-x[0], x[1]))
        chosen, used = [], 0
        for _sc, s, e in scored:
            if used >= file_cap:
                break
            te = min(e, s + (file_cap - used))
            chosen.append((s, te))
            used += (te - s)
        chosen.sort()
        for idx_w, (s, e) in enumerate(chosen, 1):
            seg_excerpt = re.sub(r"\n{3,}", "\n\n", text[s:e].strip())
            body_sections.append(f'\n#### 片段 {idx_w}（{s}～{e}）\n{seg_excerpt}\n')

    dynamic_subparts = collect_dynamic_cad_subparts(ing)
    if t1_fact_sources or dynamic_subparts:
        out_sections.append(build_blueprint_hard_facts_banner(t1_fact_sources, dynamic_subparts, rag_url))

    cad_slope_bindings = []
    seen_sb: set[tuple[str, str]] = set()
    frames_dir = ing / 'cad_frames'
    if frames_dir.is_dir():
        for cjf in sorted(frames_dir.glob('*.json')):
            if any(ns in cjf.name for ns in ('地质平面图', '总布置')):
                continue
            try:
                cf = json.loads(cjf.read_text(encoding='utf-8', errors='ignore'))
            except Exception:
                continue
            for fr in (cf.get('frames') or []):
                ftitle = str(fr.get('title') or '').strip()
                blob = '\n'.join(str(x) for x in (fr.get('design_notes') or []) + (fr.get('key_texts') or []) + (fr.get('elevations') or []))
                for ms_i in re.finditer(r'(?:i\s*[=＝]\s*|坡度[为：:\s]*)(\d{1,2}(?:\.\d+)?)\s*%', blob):
                    gv = ms_i.group(1)
                    kb = (ftitle[:30], gv)
                    if kb not in seen_sb:
                        seen_sb.add(kb)
                        cad_slope_bindings.append({
                            'tunnel_or_frame': ftitle[:45] or cjf.stem,
                            'grade_pct': gv,
                            'evidence': re.sub(r'\s+', ' ', blob[max(0, ms_i.start() - 25) : min(len(blob), ms_i.end() + 25)]).strip(),
                        })

    scope_rule = (
        '公用资料夹常包含相邻通道及全枢纽背景图纸。必须以方案正式标题（title）锁定的目标工程本体为唯一编制主角'
        '（完整展开本体各分层/分部、本阶段岩台/基面成形及期中已浇结构保护）；相邻运输洞/施工支洞/排水廊道仅作为'
        '借路施工通道及洞口交岔锁口接口交代，严禁喧宾夺主写成多主角拼盘方案！'
    )
    checklist_obj = {
        'title': args.title,
        'scope_rule': scope_rule,
        'dynamic_cad_subparts': dynamic_subparts,
        'slope_grade_bindings': cad_slope_bindings,
    }
    (ing / 'must_cover_checklist.json').write_text(json.dumps(checklist_obj, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')

    if dynamic_subparts or cad_slope_bindings:
        mc_lines = [
            '\n## 【动态子图框与纵坡核对清单（已写入 must_cover_checklist.json）】',
            f'- **主次定界铁律**：{scope_rule}',
        ]
        if dynamic_subparts:
            mc_lines.append('- 图纸子图框/详图视图/内嵌表名：' + '、'.join(f"`{x}`" for x in dynamic_subparts[:24]))
        if cad_slope_bindings:
            mc_lines.append('- 检出纵坡与图框绑定：')
            for sb in cad_slope_bindings[:14]:
                mc_lines.append(f"  - `{sb['tunnel_or_frame']}` → `{sb['grade_pct']}%` ｜ {sb['evidence']}")
        out_sections.append('\n'.join(mc_lines) + '\n')

    MAX_BYTES = 880000
    header_bytes = len('\n'.join(out_sections).encode('utf-8'))
    groups, cur_grp = [], []
    for item in body_sections:
        if item.startswith('\n## 【') and cur_grp:
            groups.append(cur_grp)
            cur_grp = [item]
        else:
            cur_grp.append(item)
    if cur_grp:
        groups.append(cur_grp)
    while header_bytes + sum(len('\n'.join(g).encode('utf-8')) for g in groups) + 6000 > MAX_BYTES and len(groups) > 1:
        last_g = groups[-1]
        if len('\n'.join(last_g).encode('utf-8')) > 6000:
            groups[-1] = [last_g[0], '\n'.join(last_g[1:])[:2200] + '\n…（接近读档上限已截断）\n']
        else:
            groups.pop()
    flat_body = [item for g in groups for item in g]

    prelim_text = '\n'.join(out_sections + ['__INDEX_PLACEHOLDER__'] + flat_body)
    toc_entries = [(ln_i, ln_s[3:].strip()) for ln_i, ln_s in enumerate(prelim_text.splitlines(), 1) if ln_s.startswith('### 文件：')]
    toc_offset = len(toc_entries) + 3
    toc_block = '\n'.join(['\n## 【已归集文件行号目录索引】'] + [f'- 行 {ln_i + toc_offset}：{desc}' for ln_i, desc in toc_entries]) + '\n'
    final_text = '\n'.join(out_sections + [toc_block] + flat_body)
    raw_bytes = final_text.encode('utf-8')
    if len(raw_bytes) > MAX_BYTES:
        final_text = raw_bytes[:MAX_BYTES].decode('utf-8', errors='ignore') + '\n…（已达880KB上限截断）\n'

    out_path = pathlib.Path(args.out) if args.out else (ing / 'focused_context.md')
    out_path.write_text(final_text, encoding='utf-8')
    digest_path, digest_bytes = build_ch5_8_tech_specs_digest(records, paired_pdf_texts, ing, args.title)
    print(
        f'SEARCH DONE: keywords={kws}, hit_files={hit_files}, total_hits={total_hits}, '
        f'bytes={len(final_text.encode("utf-8"))}, out={out_path}, '
        f'ch5_8_digest={digest_path} ({digest_bytes} bytes)'
    )


if __name__ == '__main__':
    main()
