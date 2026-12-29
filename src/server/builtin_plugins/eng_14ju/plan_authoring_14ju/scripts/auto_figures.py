#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""
Generic automatic figure generator & blueprint cropper for V13 Chapters 1-4.
Zero project/company/standard hardcoding:
  1. Renders A4-proportioned Chinese flowcharts (`fig4_1_overall_flow.jpg`,
     `fig3_1_schedule_logic.jpg`) directly from `outline_plan.json` / `ch4_v13_spec.json`
     and `schedule_nodes.json`.
  2. Extracts real blueprint crops from `figure_assets.json` (`.dwg` via `maiyulao-cad`,
     small `.pdf` blueprint sheets via `pdftoppm`), trims white margins, compresses JPEG,
     and skips giant non-drawing reports and near-blank sheets.
  3. Idempotently injects `![图X.X-N 标题](figures/xxx.jpg)` into both `chapters/` and
     `chapters_review/`, removing redundant raw fenced ```text ASCII flow blocks.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import re
import shutil
import subprocess
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence, Tuple

try:
    from PIL import Image, ImageChops, ImageDraw, ImageFont
    PIL_AVAILABLE = True
except Exception:
    PIL_AVAILABLE = False

IMAGE_MD_RE = re.compile(r"^!\[[^\]]*\]\(([^)]+)\)")
NOISE_FNAME_RE = re.compile(
    r"(?:\(\d+\)|\.pdf-\d{4}-\d{2}-\d{2}[-\d]*|-\d{4}-\d{2}-\d{2}[-\d]*|[-_]模型$)"
)
SKIP_PDF_KEYWORDS = ("地质", "水文", "环境", "安全文明", "技术要求", "进度", "合同", "方案设计", "说明")
LAYOUT_KEYWORDS = ("平面布置", "布置图", "总平面", "总布置")
FLOW_KEYWORDS = ("工艺流程", "流程图", "系统图", "原理图", "工艺图")
SCAFFOLD_KEYWORDS = ("脚手架", "支撑架", "盘扣", "模板", "支模")


def _clean_caption(raw_name: str) -> str:
    stem = Path(raw_name).stem
    stem = NOISE_FNAME_RE.sub("", stem)
    stem = re.sub(r"^\d+[-_、.\s]+", "", stem)
    stem = re.sub(r"[_\s]+", " ", stem).strip(" -_")
    if stem.count("（") > stem.count("）"):
        stem += "）"
    return stem or "工程附图"


def _strip_heading_num(raw: str) -> str:
    s = re.sub(r"^#{1,6}\s*", "", (raw or "").strip())
    return re.sub(r"^\d+(?:\.\d+)*(?:[.、]\s*|\s+)", "", s).strip()


def _find_zh_font() -> Optional[str]:
    for direct in ("/usr/share/fonts/msyh.ttc",):
        if Path(direct).is_file():
            return direct
    for pat in (
        "Microsoft YaHei",
        "Noto Sans CJK SC:style=Medium",
        "Noto Sans CJK HK:style=Medium",
        "Noto Sans CJK SC",
        "Droid Sans Fallback",
        "WenQuanYi Micro Hei",
        "SimHei",
    ):
        try:
            out = subprocess.check_output(
                ["fc-match", "-f", "%{file}", pat], stderr=subprocess.DEVNULL
            ).decode("utf-8", "ignore").strip()
            if out and Path(out).is_file():
                return out
        except Exception:
            continue
    return None


def _find_maiyulao_cad() -> Optional[str]:
    cands = [
        "/home/user10/v2-deploy/agent-v2/bin/maiyulao-cad",
        str(Path.home() / ".local" / "bin" / "maiyulao-cad"),
        shutil.which("maiyulao-cad") or "",
    ]
    for c in cands:
        if c and Path(c).is_file():
            return c
    return None


_ATOM_TOKEN_RE = re.compile(
    r"(?:\d+(?:\.\d+)?\s*(?:m³/h|m3/h|m²/s|m/s|m³|m²|㎡|mm|cm|km|kW|kVA|kPa|MPa|Hz|V|A|t|d|h|m|℃|%))"
    r"|(?:[A-Za-z]{1,6}-?\d+[A-Za-z0-9./-]*)"
    r"|(?:≤|≥|<|>)?\d+(?:\.\d+)?[×xX*]\d+(?:\.\d+)?"
    r"|(?:\d+\.)"
)


def _tokenize_label(text: str) -> List[str]:
    """Split label into indivisible unit/model tokens and single CJK chars."""
    t = re.sub(r"\s+", "", (text or "").strip())
    tokens: List[str] = []
    pos = 0
    for m in _ATOM_TOKEN_RE.finditer(t):
        if m.start() > pos:
            tokens.extend(list(t[pos:m.start()]))
        tokens.append(m.group(0))
        pos = m.end()
    if pos < len(t):
        tokens.extend(list(t[pos:]))
    return tokens


def _wrap_label(text: str, max_chars: int = 10, max_lines: int = 3) -> List[str]:
    """Wrap Chinese engineering labels cleanly without breaking unit/model tokens mid-way."""
    raw = (text or "").strip()
    m_num = re.match(r"^(\d+\.)\s*(.*)$", raw)
    prefix = (m_num.group(1) + " ") if m_num else ""
    body = re.sub(r"\s+", "", m_num.group(2) if m_num else raw)
    clean = prefix + body
    if len(clean) <= max_chars:
        return [clean]
    tokens = ([prefix] if prefix else []) + _tokenize_label(body)
    # Try balanced 2 lines first if text fits comfortably
    if len(clean) <= max_chars * 2:
        target = len(clean) / 2.0
        best_idx = 1
        best_diff = 1e9
        acc = 0
        for i, tok in enumerate(tokens[:-1], 1):
            acc += len(tok)
            if tok in ("（", "(") or (prefix and i == 1 and tok == prefix):
                continue
            if acc <= max_chars + 1 and (len(clean) - acc) <= max_chars + 1:
                diff = abs(acc - target)
                if diff < best_diff:
                    best_diff = diff
                    best_idx = i
        l1 = "".join(tokens[:best_idx])
        l2 = "".join(tokens[best_idx:])
        if len(l1) <= max_chars + 1 and len(l2) <= max_chars + 1:
            return [l1, l2]

    # Greedy wrap keeping unit/model tokens intact, up to `max_lines`
    lines: List[str] = []
    cur = ""
    for tok in tokens:
        if cur and len(cur) + len(tok) > max_chars:
            lines.append(cur)
            cur = tok
        else:
            cur += tok
    if cur:
        lines.append(cur)
    if len(lines) > max_lines:
        tail = "".join(lines[max_lines - 1:])
        lines = lines[:max_lines - 1] + [tail]
    # Ellipsize only the last line if genuinely overflowing
    if len(lines[-1]) > max_chars + 1:
        lines[-1] = lines[-1][:max_chars].rstrip("（、-—") + "…"
    return lines


def _draw_arrow(draw: Any, x1: float, y1: float, x2: float, y2: float, color: str, width: int = 4, dashed: bool = False) -> None:
    if dashed:
        dist = math.hypot(x2 - x1, y2 - y1)
        step = 14
        for i in range(0, int(dist), step * 2):
            t0 = i / max(dist, 1.0)
            t1 = min(1.0, (i + step) / max(dist, 1.0))
            draw.line(
                (x1 + (x2 - x1) * t0, y1 + (y2 - y1) * t0, x1 + (x2 - x1) * t1, y1 + (y2 - y1) * t1),
                fill=color,
                width=width,
            )
    else:
        draw.line((x1, y1, x2, y2), fill=color, width=width)
    ang = math.atan2(y2 - y1, x2 - x1)
    hl = 13
    p1 = (x2 - hl * math.cos(ang - 0.45), y2 - hl * math.sin(ang - 0.45))
    p2 = (x2 - hl * math.cos(ang + 0.45), y2 - hl * math.sin(ang + 0.45))
    draw.polygon([(x2, y2), p1, p2], fill=color)


def _draw_polyline(draw: Any, pts: Sequence[Tuple[float, float]], color: str, width: int = 4, dashed: bool = False) -> None:
    for a, b in zip(pts[:-2], pts[1:-1]):  # noqa: B905
        if dashed:
            dist = math.hypot(b[0] - a[0], b[1] - a[1])
            step = 14
            for i in range(0, int(dist), step * 2):
                t0 = i / max(dist, 1.0)
                t1 = min(1.0, (i + step) / max(dist, 1.0))
                draw.line(
                    (a[0] + (b[0] - a[0]) * t0, a[1] + (b[1] - a[1]) * t0, a[0] + (b[0] - a[0]) * t1, a[1] + (b[1] - a[1]) * t1),
                    fill=color,
                    width=width,
                )
        else:
            draw.line((a, b), fill=color, width=width)
    _draw_arrow(draw, pts[-2][0], pts[-2][1], pts[-1][0], pts[-1][1], color=color, width=width, dashed=dashed)


def _draw_box(draw: Any, xy: Tuple[int, int, int, int], lines: Sequence[str], fill: str, outline: str, font: Any, text_color: str = "#0f172a", width: int = 3) -> None:
    x0, y0, x1, y1 = xy
    draw.rounded_rectangle(xy, radius=13, fill=fill, outline=outline, width=width)
    bboxes = [draw.textbbox((0, 0), ln, font=font) for ln in lines]
    lh = max(1, max(b[3] - b[1] for b in bboxes)) + 8
    total_h = lh * len(lines) - 8
    cy = y0 + (y1 - y0 - total_h) / 2.0
    for ln, bb in zip(lines, bboxes):  # noqa: B905
        tw = bb[2] - bb[0]
        draw.text((x0 + (x1 - x0 - tw) / 2.0 - bb[0], cy - bb[1]), ln, fill=text_color, font=font)
        cy += lh


_PALETTE = [
    ("#eff6ff", "#1e3a8a", "#334155"),
    ("#f0fdfa", "#0f766e", "#0f766e"),
    ("#fff7ed", "#c2410c", "#c2410c"),
    ("#fef2f2", "#b91c1c", "#b91c1c"),
    ("#fef9c3", "#a16207", "#a16207"),
]


def render_overall_flowchart(sections: Sequence[Dict[str, Any]], out_jpg: Path, chart_title: str = "总体施工工艺流程图") -> bool:
    """Render an A4-proportioned 4-column S-flow process chart directly from DAG-ordered Ch4 sections."""
    if not PIL_AVAILABLE or not sections:
        return False
    font_path = _find_zh_font()
    if not font_path:
        return False

    f_title = ImageFont.truetype(font_path, 34)
    f_box = ImageFont.truetype(font_path, 23)
    f_small = ImageFont.truetype(font_path, 19)

    steps: List[Tuple[str, str]] = []
    for s in sections[:16]:
        grp = _strip_heading_num(str(s.get("parent_heading") or ""))
        hd = _strip_heading_num(str(s.get("heading") or s.get("title") or ""))
        if hd:
            steps.append((grp, hd))
    if not steps:
        return False

    cols = 4
    rows = math.ceil(len(steps) / float(cols))
    bw, bh, gx, gy = 368, 114, 54, 42
    left_m = 82
    xs = [left_m + c * (bw + gx) for c in range(cols)]
    top_y = 104
    height = top_y + rows * bh + max(0, rows - 1) * gy + 74

    im = Image.new("RGB", (1800, height), "white")
    dr = ImageDraw.Draw(im)
    dr.text((54, 24), chart_title, fill="#0f172a", font=f_title)
    dr.line((54, 72, 1746, 72), fill="#cbd5e1", width=2)

    grp_color_idx: Dict[str, int] = {}
    for idx, (grp, hd) in enumerate(steps):
        if grp not in grp_color_idx:
            grp_color_idx[grp] = len(grp_color_idx) % len(_PALETTE)
        fl, ol, _ec = _PALETTE[grp_color_idx[grp]]
        r_i = idx // cols
        c_i = idx % cols
        x0 = xs[c_i]
        y0 = top_y + r_i * (bh + gy)
        lbl_lines = _wrap_label(f"{idx + 1}. {hd}", max_chars=12, max_lines=3)
        _draw_box(dr, (x0, y0, x0 + bw, y0 + bh), lbl_lines, fl, ol, f_box, width=3)
        if idx < len(steps) - 1:
            if c_i < cols - 1:
                _draw_arrow(dr, x0 + bw + 4, y0 + bh / 2.0, xs[c_i + 1] - 4, y0 + bh / 2.0, "#334155", 4)
            else:
                # Clean orthogonal lane between rows, zero text crossing
                mid_y = y0 + bh + gy / 2.0
                _draw_polyline(
                    dr,
                    [(x0 + bw / 2.0, y0 + bh), (x0 + bw / 2.0, mid_y), (xs[0] + bw / 2.0, mid_y), (xs[0] + bw / 2.0, y0 + bh + gy - 2)],
                    "#334155",
                    4,
                )

    note_txt = "注：按本章 DAG 工序依赖顺序自动生成；若超过 16 个子工序，仅展示前 16 项主线工序。" if len(sections) > 16 else "注：按本章 DAG 工序依赖顺序自动生成，与正文小节一一对应。"
    dr.text((left_m, height - 44), note_txt, fill="#475569", font=f_small)
    out_jpg.parent.mkdir(parents=True, exist_ok=True)
    im.save(out_jpg, "JPEG", quality=88, optimize=True)
    return True


def render_schedule_flowchart(
    schedule_nodes: Optional[Dict[str, Any]],
    h2_groups: Sequence[str],
    out_jpg: Path,
    chart_title: str = "施工关键线路与总控节点逻辑图",
) -> bool:
    """Render an A4-proportioned critical-path schedule diagram from `schedule_nodes.json` + Ch4 H2 groups."""
    if not PIL_AVAILABLE:
        return False
    font_path = _find_zh_font()
    if not font_path:
        return False

    f_title = ImageFont.truetype(font_path, 34)
    f_box = ImageFont.truetype(font_path, 23)
    f_small = ImageFont.truetype(font_path, 19)

    matched = (schedule_nodes or {}).get("matched_tasks") or []
    if matched:
        top = matched[0]
        code = str(top.get("code") or "")
        nm = str(top.get("name") or "")[:24]
        if len(matched) >= 2 and str(matched[1].get("code") or "") == code and matched[1].get("duration_days") != top.get("duration_days"):
            d1 = str(top.get("duration_days") or "?")
            d2 = str(matched[1].get("duration_days") or "?")
            line2 = f"多版工期：{d1}d / {d2}d（起止 {top.get('start') or ''}）"
            line3 = "完成日期待总进度计划批准后唯一确定"
        else:
            line2 = f"计划：{top.get('start') or '待核'} ～ {top.get('finish') or '待核'}（{top.get('duration_days') or '?'}d）"
            line3 = f"来源：{str(top.get('source_file') or '')[:26]}"
        banner_lines = [f"总控节点 {code}：{nm}", line2, line3]
    else:
        banner_lines = [
            "总控节点：暂未在给定进度计划中命中对应任务",
            "起止日期与关键工期须待项目总进度计划批准后锁定",
            "严禁在缺乏进度真源时编造总工期或流水步距",
        ]

    stages = [_strip_heading_num(g) for g in h2_groups if _strip_heading_num(g)][:8]
    if len(stages) < 2:
        stages = ["施工准备与测量", "主体结构施工", "验收与转序", "试运行与交接"]

    cols = min(4, len(stages))
    rows = math.ceil(len(stages) / float(cols))
    bw, bh, gx, gy = 368, 114, 54, 42
    left_m = 82
    xs = [left_m + c * (bw + gx) for c in range(cols)]
    stage_y = 248
    height = stage_y + rows * bh + max(0, rows - 1) * gy + 74

    im = Image.new("RGB", (1800, height), "white")
    dr = ImageDraw.Draw(im)
    dr.text((54, 24), chart_title, fill="#0f172a", font=f_title)
    dr.line((54, 72, 1746, 72), fill="#cbd5e1", width=2)

    _draw_box(dr, (left_m, 96, 1718, 206), banner_lines, "#dbeafe", "#1d4ed8", f_small, text_color="#1e3a8a", width=3)
    _draw_arrow(dr, xs[0] + bw / 2.0, 206, xs[0] + bw / 2.0, stage_y - 3, "#1d4ed8", 4, dashed=True)

    for idx, st_txt in enumerate(stages):
        r_i = idx // cols
        c_i = idx % cols
        x0 = xs[c_i]
        y0 = stage_y + r_i * (bh + gy)
        is_last = idx == len(stages) - 1
        _draw_box(
            dr,
            (x0, y0, x0 + bw, y0 + bh),
            _wrap_label(f"{idx + 1}. {st_txt}", max_chars=12, max_lines=3),
            "#fee2e2" if is_last else "#fef2f2",
            "#991b1b" if is_last else "#b91c1c",
            f_box,
            width=4 if is_last else 3,
        )
        if idx < len(stages) - 1:
            if c_i < cols - 1:
                _draw_arrow(dr, x0 + bw + 4, y0 + bh / 2.0, xs[c_i + 1] - 4, y0 + bh / 2.0, "#b91c1c", 5)
            else:
                mid_y = y0 + bh + gy / 2.0
                _draw_polyline(
                    dr,
                    [(x0 + bw / 2.0, y0 + bh), (x0 + bw / 2.0, mid_y), (xs[0] + bw / 2.0, mid_y), (xs[0] + bw / 2.0, y0 + bh + gy - 2)],
                    "#b91c1c",
                    5,
                )

    dr.text((left_m, height - 44), "注：红框主线示意工序逻辑；无上游明细时子工序起止日期按作业计划编制后补入。", fill="#475569", font=f_small)
    out_jpg.parent.mkdir(parents=True, exist_ok=True)
    im.save(out_jpg, "JPEG", quality=88, optimize=True)
    return True


def _trim_and_save_jpg(src_img: Path, dst_jpg: Path, max_w: int = 1800, quality: int = 82) -> bool:
    if not PIL_AVAILABLE or not src_img.is_file():
        return False
    im = Image.open(src_img).convert("RGB")
    bg = Image.new("RGB", im.size, (255, 255, 255))
    diff = ImageChops.difference(im, bg).convert("L")
    bbox = diff.point(lambda x: 255 if x > 18 else 0).getbbox()
    if not bbox:
        return False
    bw_c = bbox[2] - bbox[0]
    bh_c = bbox[3] - bbox[1]
    if bw_c < 180 or bh_c < 120:
        return False
    pad = 24
    im = im.crop((max(0, bbox[0] - pad), max(0, bbox[1] - pad), min(im.width, bbox[2] + pad), min(im.height, bbox[3] + pad)))
    if im.width > max_w:
        im = im.resize((max_w, int(im.height * max_w / float(im.width))), Image.LANCZOS)
    dst_jpg.parent.mkdir(parents=True, exist_ok=True)
    im.save(dst_jpg, "JPEG", quality=quality, optimize=True)
    return dst_jpg.stat().st_size >= 6000


def extract_blueprint_crops(
    figure_assets_path: Path, out_dir: Path, max_blueprints: int = 5
) -> Tuple[List[Dict[str, str]], List[str]]:
    """Extract clean trimmed JPEG crops from real `.dwg` and small `.pdf` blueprint sheets."""
    items: List[Dict[str, str]] = []
    warnings: List[str] = []
    if not PIL_AVAILABLE or not figure_assets_path.is_file():
        return items, warnings
    try:
        data = json.loads(figure_assets_path.read_text(encoding="utf-8"))
    except Exception as exc:
        return items, [f"figure_assets_read_failed: {exc}"]

    assets = data.get("assets") or []
    cad_bin = _find_maiyulao_cad()
    pdftoppm = shutil.which("pdftoppm")
    tmp_dir = out_dir / "_raw_tmp"
    tmp_dir.mkdir(parents=True, exist_ok=True)

    # Prioritize CAD drawings first, then small blueprint PDFs (<= 8 pages)
    cad_assets = [a for a in assets if a.get("asset_type") == "cad_drawing"]
    pdf_assets = [
        a for a in assets
        if a.get("asset_type") == "blueprint_pdf"
        and int(a.get("pages") or 0) in range(1, 9)
        and not any(k in str(a.get("rel") or "") for k in SKIP_PDF_KEYWORDS)
    ]

    for a in cad_assets:
        if len(items) >= max_blueprints:
            break
        rel = str(a.get("rel") or "")
        if any(k in rel for k in SKIP_PDF_KEYWORDS):
            continue
        fp = Path(str(a.get("path") or ""))
        if not fp.is_file() or not cad_bin:
            continue
        slug = hashlib.sha1(rel.encode("utf-8")).hexdigest()[:8]
        raw_jpg = tmp_dir / f"cad_{slug}.jpg"
        final_jpg = out_dir / f"bp_cad_{slug}.jpg"
        try:
            subprocess.check_call([cad_bin, "render", str(fp), "-o", str(raw_jpg)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=45)
            if _trim_and_save_jpg(raw_jpg, final_jpg, max_w=1600, quality=85):
                items.append({"file": final_jpg.name, "caption": _clean_caption(fp.name), "source_rel": rel, "kind": "cad"})
        except Exception as exc:
            warnings.append(f"cad_render_failed:{fp.name}:{exc}")

    for a in pdf_assets:
        if len(items) >= max_blueprints:
            break
        rel = str(a.get("rel") or "")
        fp = Path(str(a.get("path") or ""))
        if not fp.is_file() or not pdftoppm:
            continue
        slug = hashlib.sha1(rel.encode("utf-8")).hexdigest()[:8]
        prefix = tmp_dir / f"pdf_{slug}"
        try:
            # Render page 1 (and page 3 if >= 3 pages, common P&ID + layout split)
            pages_to_grab = [1] + ([3] if int(a.get("pages") or 0) >= 3 and len(items) + 1 < max_blueprints else [])
            for pg in pages_to_grab:
                if len(items) >= max_blueprints:
                    break
                subprocess.check_call(
                    [pdftoppm, "-jpeg", "-r", "120", "-f", str(pg), "-l", str(pg), str(fp), str(prefix)],
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                    timeout=45,
                )
                matches = sorted(tmp_dir.glob(f"pdf_{slug}-*{pg}.jpg"))
                if not matches:
                    continue
                final_jpg = out_dir / f"bp_pdf_{slug}_p{pg}.jpg"
                cap = _clean_caption(fp.name)
                if pg > 1:
                    cap = f"{cap}（第{pg}页）"
                if _trim_and_save_jpg(matches[-1], final_jpg, max_w=1800, quality=80):
                    items.append({"file": final_jpg.name, "caption": cap, "source_rel": rel, "kind": "pdf"})
        except Exception as exc:
            warnings.append(f"pdf_render_failed:{fp.name}:{exc}")

    shutil.rmtree(tmp_dir, ignore_errors=True)
    return items, warnings


def _insert_after_heading(md_text: str, heading_prefix: str, block: str, img_rel: str) -> Tuple[str, bool]:
    if img_rel in md_text:
        return md_text, False
    lines = md_text.splitlines()
    for i, ln in enumerate(lines):
        if ln.strip().startswith(heading_prefix):
            j = i + 1
            while j < len(lines) and not lines[j].strip():
                j += 1
            if j < len(lines) and not lines[j].strip().startswith(("#", "|", "**表", "![", "```")):
                j += 1
                while j < len(lines) and lines[j].strip() and not lines[j].strip().startswith(("#", "|", "**表", "![", "```")):
                    j += 1
            lines.insert(j, "")
            lines.insert(j + 1, block)
            lines.insert(j + 2, "")
            return "\n".join(lines) + "\n", True
    return md_text, False


def _match_ch4_heading(md_text: str, keywords: Sequence[str]) -> Optional[str]:
    for ln in md_text.splitlines():
        s = ln.strip()
        if s.startswith("### ") and any(k in s for k in keywords):
            return s.split(None, 2)[0] + " " + s.split(None, 2)[1] if len(s.split()) >= 2 else s
    return None


def renumber_figures_in_doc(md_text: str) -> str:
    """Ensure all `![图X.Y-N ...](figures/...)` captions increment strictly 1,2,3... in document order per H2."""
    cur_h2 = ""
    seq_map: Dict[str, int] = {}
    out_lines: List[str] = []
    for ln in md_text.splitlines():
        m_h2 = re.match(r"^##\s+(\d+\.\d+)\b", ln.strip())
        if m_h2:
            cur_h2 = m_h2.group(1)
        m_img = re.match(r"^(!\[)图\d+(?:\.\d+)*-\d+(\s+[^\]]*\]\([^)]+\))", ln)
        if m_img and cur_h2:
            seq_map[cur_h2] = seq_map.get(cur_h2, 0) + 1
            ln = f"{m_img.group(1)}图{cur_h2}-{seq_map[cur_h2]}{m_img.group(2)}"
        out_lines.append(ln)
    res = "\n".join(out_lines)
    if md_text.endswith("\n") and not res.endswith("\n"):
        res += "\n"
    return res


def inject_figures_into_chapters(
    run_dir: Path,
    has_ch3_flow: bool,
    has_ch4_flow: bool,
    blueprints: Sequence[Dict[str, str]],
) -> Dict[str, Any]:
    """Idempotently embed generated flowcharts and blueprint crops into both `chapters/` and `chapters_review/`."""
    report: Dict[str, Any] = {"inserted": [], "skipped": []}
    for sub in ("chapters", "chapters_review"):
        base_d = run_dir / sub
        if not base_d.is_dir():
            continue
        p1 = base_d / "01-overview.md"
        p3 = base_d / "03-construction-plan.md"
        p4 = base_d / "04-process.md"

        ch_h2_seq: Dict[str, int] = {}

        def _next_fig_label(sec_code: str, seq_map: Dict[str, int] = ch_h2_seq) -> str:
            h2 = ".".join(sec_code.split(".")[:2]) if "." in sec_code else sec_code
            seq_map[h2] = seq_map.get(h2, 0) + 1
            return f"图{h2}-{seq_map[h2]}"

        if has_ch3_flow and p3.is_file():
            t3 = p3.read_text(encoding="utf-8")
            lbl3 = _next_fig_label("3.1")
            t3_n, ok = _insert_after_heading(t3, "### 3.1.2 ", f"![{lbl3} 施工关键线路与总控节点逻辑图](figures/fig3_1_schedule_logic.jpg)", "figures/fig3_1_schedule_logic.jpg")
            if not ok:
                t3_n, ok = _insert_after_heading(t3, "## 3.1 ", f"![{lbl3} 施工关键线路与总控节点逻辑图](figures/fig3_1_schedule_logic.jpg)", "figures/fig3_1_schedule_logic.jpg")
            if ok:
                p3.write_text(t3_n, encoding="utf-8")
                if sub == "chapters":
                    report["inserted"].append("fig3_1_schedule_logic.jpg")

        if has_ch4_flow and p4.is_file():
            t4 = p4.read_text(encoding="utf-8")
            # Strip raw fenced ASCII flow blocks only when replacing with a real rendered flowchart
            t4 = re.sub(r"\n*```text\s*\n[^`]*[↓→][^`]*```\s*\n*", "\n\n", t4, flags=re.S)
            lbl4 = _next_fig_label("4.1")
            t4_n, ok = _insert_after_heading(t4, "### 4.1.1 ", f"![{lbl4} 总体施工工艺流程图](figures/fig4_1_overall_flow.jpg)", "figures/fig4_1_overall_flow.jpg")
            if not ok:
                t4_n, ok = _insert_after_heading(t4, "## 4.1 ", f"![{lbl4} 总体施工工艺流程图](figures/fig4_1_overall_flow.jpg)", "figures/fig4_1_overall_flow.jpg")
            if ok:
                p4.write_text(t4_n, encoding="utf-8")
                if sub == "chapters":
                    report["inserted"].append("fig4_1_overall_flow.jpg")

        for bp in blueprints:
            fname = bp["file"]
            cap = bp["caption"]
            rel_img = f"figures/{fname}"
            if any(k in cap for k in LAYOUT_KEYWORDS) and p1.is_file():
                lbl = _next_fig_label("1.4")
                t1 = p1.read_text(encoding="utf-8")
                t1_n, ok = _insert_after_heading(t1, "## 1.4 ", f"![{lbl} {cap}]({rel_img})", rel_img)
                if not ok:
                    lbl = _next_fig_label("1.1")
                    t1_n, ok = _insert_after_heading(t1, "### 1.1.2 ", f"![{lbl} {cap}]({rel_img})", rel_img)
                if ok:
                    p1.write_text(t1_n, encoding="utf-8")
                    if sub == "chapters":
                        report["inserted"].append(fname)
                    continue
            if any(k in cap for k in FLOW_KEYWORDS) and p1.is_file():
                lbl = _next_fig_label("1.1")
                t1 = p1.read_text(encoding="utf-8")
                t1_n, ok = _insert_after_heading(t1, "### 1.1.2 ", f"![{lbl} {cap}]({rel_img})", rel_img)
                if ok:
                    p1.write_text(t1_n, encoding="utf-8")
                    if sub == "chapters":
                        report["inserted"].append(fname)
                    continue
            if p4.is_file():
                t4 = p4.read_text(encoding="utf-8")
                target_h = None
                if any(k in cap for k in SCAFFOLD_KEYWORDS):
                    target_h = _match_ch4_heading(t4, SCAFFOLD_KEYWORDS)
                if not target_h and bp.get("kind") == "cad":
                    # Match CAD detail sheets by specific 2-char craft tokens (skip generic 4.1 program intro)
                    toks = [cap[i:i + 2] for i in range(max(0, len(cap) - 1)) if re.fullmatch(r"[\u4e00-\u9fa5]{2}", cap[i:i + 2])]
                    for tok in toks:
                        cand_h = _match_ch4_heading(t4, [tok])
                        if cand_h and not cand_h.startswith("### 4.1.1"):
                            target_h = cand_h
                            break
                if target_h:
                    sec_num = target_h.split()[1] if len(target_h.split()) >= 2 else "4.1"
                    lbl = _next_fig_label(sec_num)
                    t4_n, ok = _insert_after_heading(t4, target_h + " ", f"![{lbl} {cap}]({rel_img})", rel_img)
                    if ok:
                        p4.write_text(t4_n, encoding="utf-8")
                        if sub == "chapters":
                            report["inserted"].append(fname)
                        continue
                # Fallback: append neatly at end of Ch4 (never crowd 4.1.1 flowchart)
                if rel_img not in t4:
                    lbl = _next_fig_label("4.1")
                    p4.write_text(t4.rstrip() + f"\n\n![{lbl} {cap}]({rel_img})\n", encoding="utf-8")
                    if sub == "chapters":
                        report["inserted"].append(fname)
                else:
                    report["skipped"].append(fname)
        # Final pass: guarantee strict ascending 图X.Y-1, 图X.Y-2 order inside each chapter file
        for fp in (p1, p3, p4):
            if fp.is_file():
                cur_t = fp.read_text(encoding="utf-8")
                fixed_t = renumber_figures_in_doc(cur_t)
                if fixed_t != cur_t:
                    fp.write_text(fixed_t, encoding="utf-8")
    return report


def run_auto_figures(
    run_dir: Path,
    ingest_dir: Optional[Path] = None,
    schedule_json: Optional[Path] = None,
    max_blueprints: int = 5,
) -> Dict[str, Any]:
    fig_dir = run_dir / "figures"
    fig_dir.mkdir(parents=True, exist_ok=True)
    ch4_spec_p = run_dir / "ch4_v13" / "ch4_v13_spec.json"
    outline_p = run_dir / "outline_plan.json"
    if not outline_p.is_file():
        outline_p = run_dir / "ch4_v13" / "outline_plan.json"

    sections: List[Dict[str, Any]] = []
    h2_groups: List[str] = []
    if ch4_spec_p.is_file():
        sp = json.loads(ch4_spec_p.read_text(encoding="utf-8"))
        sections = sp.get("sections") or []
    if outline_p.is_file():
        op = json.loads(outline_p.read_text(encoding="utf-8"))
        h2_groups = ((op.get("dag") or {}).get("h2_groups")) or []
        if not sections:
            sections = (((op.get("chapters") or {}).get("4") or {}).get("sections")) or []
    if not h2_groups:
        seen = set()
        for s in sections:
            g = _strip_heading_num(str(s.get("parent_heading") or ""))
            if g and g not in seen:
                seen.add(g)
                h2_groups.append(g)

    sched_obj = None
    if schedule_json and schedule_json.is_file():
        try:
            sched_obj = json.loads(schedule_json.read_text(encoding="utf-8"))
        except Exception:
            sched_obj = None

    has_ch4_flow = render_overall_flowchart(sections, fig_dir / "fig4_1_overall_flow.jpg")
    has_ch3_flow = render_schedule_flowchart(sched_obj, h2_groups, fig_dir / "fig3_1_schedule_logic.jpg")

    blueprints: List[Dict[str, str]] = []
    bp_warnings: List[str] = []
    if ingest_dir and (ingest_dir / "figure_assets.json").is_file():
        blueprints, bp_warnings = extract_blueprint_crops(ingest_dir / "figure_assets.json", fig_dir, max_blueprints=max_blueprints)

    inj = inject_figures_into_chapters(run_dir, has_ch3_flow, has_ch4_flow, blueprints)
    return {
        "ok": True,
        "pil_available": PIL_AVAILABLE,
        "ch3_flowchart": has_ch3_flow,
        "ch4_flowchart": has_ch4_flow,
        "blueprints_count": len(blueprints),
        "blueprints": blueprints,
        "warnings": bp_warnings,
        "injection": inj,
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="Generate generic Chinese flowcharts and real blueprint crops into V13 Ch1-4.")
    ap.add_argument("--run-dir", required=True)
    ap.add_argument("--ingest-dir", default="")
    ap.add_argument("--schedule-json", default="")
    ap.add_argument("--max-blueprints", type=int, default=5)
    args = ap.parse_args()

    res = run_auto_figures(
        Path(args.run_dir),
        Path(args.ingest_dir) if args.ingest_dir else None,
        Path(args.schedule_json) if args.schedule_json else None,
        max_blueprints=args.max_blueprints,
    )
    print(json.dumps(res, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
