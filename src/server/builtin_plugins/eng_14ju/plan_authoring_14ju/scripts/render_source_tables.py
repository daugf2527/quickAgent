#!/usr/bin/env python3
"""Deterministic Excel source-table renderer and physics-invariant auditor.

Splits multi-block / side-by-side worksheets into standalone Markdown tables
verbatim (preserving blank cells as '—' so downstream LLMs never fabricate or
retype numeric cells), flags cross-structure title mismatches generically, and
verifies arithmetic/physical closure invariants.

Requires: openpyxl (stdlib otherwise). Zero project/standard hardcoding.
"""

from __future__ import annotations

import argparse
import json
import math
import re
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence, Tuple

import openpyxl

EMPTY_CELL = "—"


def _clean_text(val: Any) -> str:
    if val is None:
        return ""
    if isinstance(val, float):
        if math.isnan(val) or math.isinf(val):
            return ""
        if val.is_integer():
            return str(int(val))
        return f"{val:.4f}".rstrip("0").rstrip(".")
    return re.sub(r"\s+", " ", str(val)).strip()


def _to_float(val: Any) -> Optional[float]:
    if val is None or isinstance(val, bool):
        return None
    if isinstance(val, (int, float)):
        f = float(val)
        return None if (math.isnan(f) or math.isinf(f)) else f
    s = str(val).strip().replace(",", "")
    if not s or s in ("/", "-", "—", "无"):
        return None
    m = re.match(r"^[+-]?\d+(?:\.\d+)?$", s)
    return float(s) if m else None


def _is_nonempty(val: Any) -> bool:
    return val is not None and str(val).strip() != ""


def _find_col_ranges(ws, r_start: int, r_end: int) -> List[Tuple[int, int]]:
    """Split a row band into contiguous non-empty column groups."""
    max_c = ws.max_column
    has_data = [
        any(_is_nonempty(ws.cell(r, c).value) for r in range(r_start, r_end + 1))
        for c in range(1, max_c + 1)
    ]
    groups: List[Tuple[int, int]] = []
    c = 0
    while c < max_c:
        if not has_data[c]:
            c += 1
            continue
        start = c
        while c < max_c and has_data[c]:
            c += 1
        groups.append((start + 1, c))
    return groups


def _find_row_bands(ws) -> List[Tuple[int, int]]:
    """Split a worksheet into contiguous non-empty row bands."""
    max_r = ws.max_row
    max_c = ws.max_column
    has_data = [
        any(_is_nonempty(ws.cell(r, c).value) for c in range(1, max_c + 1))
        for r in range(1, max_r + 1)
    ]
    bands: List[Tuple[int, int]] = []
    r = 0
    while r < max_r:
        if not has_data[r]:
            r += 1
            continue
        start = r
        while r < max_r and has_data[r]:
            r += 1
        bands.append((start + 1, r))
    return bands


def _extract_block(ws, r0: int, r1: int, c0: int, c1: int) -> Dict[str, Any]:
    """Extract title (if single-cell header row), headers, rows, and subtotals."""
    grid: List[List[Any]] = [
        [ws.cell(r, c).value for c in range(c0, c1 + 1)]
        for r in range(r0, r1 + 1)
    ]
    # Trim trailing completely empty rows/cols inside this sub-block
    while grid and not any(_is_nonempty(v) for v in grid[0]):
        grid.pop(0)
        r0 += 1
    while grid and not any(_is_nonempty(v) for v in grid[-1]):
        grid.pop()
        r1 -= 1

    title = ""
    hdr_idx = 0
    if grid:
        nonempty_first = [_clean_text(v) for v in grid[0] if _is_nonempty(v)]
        if len(nonempty_first) == 1 and (c1 - c0 + 1) >= 3:
            title = nonempty_first[0]
            hdr_idx = 1

    # Detect 1-row vs 2-row merged-style headers
    headers: List[str] = []
    data_start = hdr_idx + 1
    if hdr_idx < len(grid):
        h1 = [_clean_text(v) for v in grid[hdr_idx]]
        h2 = [_clean_text(v) for v in grid[hdr_idx + 1]] if hdr_idx + 1 < len(grid) else []
        # Two-row header when h1 has empty spans filled by h2 labels with units/subnames
        use_two = False
        if h2:
            h1_empty = sum(1 for x in h1 if not x)
            h2_alpha = sum(1 for x in h2 if re.search(r"[\u4e00-\u9fffA-Za-z]", x) and _to_float(x) is None)
            if h1_empty >= 2 and h2_alpha >= max(2, h1_empty // 2):
                use_two = True
        if use_two:
            last_group = ""
            for i in range(len(h1)):
                if h1[i]:
                    last_group = h1[i]
                sub = h2[i]
                if sub:
                    headers.append(sub)
                else:
                    headers.append(last_group or f"col_{i+1}")
            data_start = hdr_idx + 2
        else:
            headers = [h or f"col_{i+1}" for i, h in enumerate(h1)]
            data_start = hdr_idx + 1

    rows: List[List[Any]] = []
    subtotals: List[List[Any]] = []
    row_groups: List[Tuple[List[List[Any]], Optional[List[Any]]]] = []
    cur_group: List[List[Any]] = []
    for raw_row in grid[data_start:]:
        if not any(_is_nonempty(v) for v in raw_row):
            continue
        first_txt = _clean_text(raw_row[0])
        if first_txt in ("小计", "合计", "总计"):
            subtotals.append(raw_row)
            row_groups.append((cur_group, raw_row))
            cur_group = []
        else:
            rows.append(raw_row)
            cur_group.append(raw_row)
    if cur_group:
        row_groups.append((cur_group, None))

    # Inherit blank leading categorical cells for audit calculations (display preserves raw)
    return {
        "sheet": ws.title,
        "row_range": [r0, r1],
        "col_range": [c0, c1],
        "title": title,
        "headers": headers,
        "rows": rows,
        "subtotals": subtotals,
        "row_groups": row_groups,
    }


def _find_col(headers: Sequence[str], include: Sequence[str], exclude: Sequence[str] = ()) -> Optional[int]:
    for idx, h in enumerate(headers):
        norm = re.sub(r"\s+", "", h).lower()
        if any(ex in norm for ex in exclude):
            continue
        if any(inc in norm for inc in include):
            return idx
    return None


def _audit_blast_block(block: Dict[str, Any]) -> Tuple[List[str], Dict[str, Any]]:
    """Run generic physics/arithmetic checks on drill-blast & tech-param tables."""
    headers = block["headers"]
    rows = block["rows"]
    row_groups = block.get("row_groups") or [(rows, None)]
    anomalies: List[str] = []
    facts: Dict[str, Any] = {}

    c_part = _find_col(headers, ("分层", "部位"))
    c_hole = _find_col(headers, ("炮孔名称", "孔名"))
    c_depth = _find_col(headers, ("孔深",))
    c_holes = _find_col(headers, ("孔数", "钻孔总数"))
    c_chg_len = _find_col(headers, ("装药长度",))
    c_blk = _find_col(headers, ("堵塞长度",))
    c_q1 = _find_col(headers, ("单孔药量",))
    c_lin = _find_col(headers, ("线装药密度",))
    c_stage = _find_col(headers, ("段药量",))
    c_area = _find_col(headers, ("开挖断面",))
    c_adv = _find_col(headers, ("预期进尺", "进尺"))
    c_vol = _find_col(headers, ("爆破方量", "方量"))
    c_tot_q = _find_col(headers, ("总装药", "总药量"))
    c_pf = _find_col(headers, ("单耗",))
    c_dens = _find_col(headers, ("密集系数",))

    # Scale helper: detect cm vs m from header unit
    def unit_to_m(col_idx: Optional[int], val: Optional[float]) -> Optional[float]:
        if col_idx is None or val is None:
            return None
        h = headers[col_idx].lower()
        if "cm" in h or "厘米" in h:
            return val / 100.0
        if "mm" in h or "毫米" in h:
            return val / 1000.0
        return val

    sum_holes = 0.0
    sum_stage = 0.0
    has_holes = False
    has_stage = False
    cur_hole_name = ""
    density_depth_rows: List[str] = []
    density_missing_rows: List[str] = []

    for r_i, row in enumerate(rows, start=1):
        hole_txt = _clean_text(row[c_hole]) if c_hole is not None else ""
        part_txt = _clean_text(row[c_part]) if c_part is not None else ""
        if hole_txt and hole_txt != "/":
            cur_hole_name = hole_txt
        elif part_txt and part_txt != "/":
            cur_hole_name = part_txt
        label = cur_hole_name or f"第{r_i}行"

        n_h = _to_float(row[c_holes]) if c_holes is not None else None
        q1 = _to_float(row[c_q1]) if c_q1 is not None else None
        st = _to_float(row[c_stage]) if c_stage is not None else None
        if n_h is not None:
            sum_holes += n_h
            has_holes = True
        if st is not None:
            sum_stage += st
            has_stage = True

        # Check holes * single_hole_charge == stage_charge
        if n_h is not None and q1 is not None and st is not None:
            expected_st = n_h * q1
            if abs(expected_st - st) > max(0.05, 0.01 * abs(expected_st)):
                anomalies.append(
                    f"{label}（第{r_i}行）：孔数×单孔药量={expected_st:.3f}kg ≠ 原表段药量={st:.3f}kg"
                )

        # Check charge_len + blockage == hole_depth
        d_m = unit_to_m(c_depth, _to_float(row[c_depth]) if c_depth is not None else None)
        cl_m = unit_to_m(c_chg_len, _to_float(row[c_chg_len]) if c_chg_len is not None else None)
        bk_m = unit_to_m(c_blk, _to_float(row[c_blk]) if c_blk is not None else None)
        if d_m is not None and cl_m is not None and bk_m is not None and abs((cl_m + bk_m) - d_m) > 0.05:
            blk_raw = _clean_text(row[c_blk])
            hint = ""
            if bk_m < 0.05 and abs((cl_m + bk_m * 100.0) - d_m) <= 0.15:
                hint = f"（疑似单位笔误：{blk_raw}cm 实为 {blk_raw}m={bk_m*10000:.0f}cm，待原表核定）"
            anomalies.append(
                f"{label}（第{r_i}行）：装药长度{cl_m:.2f}m + 堵塞长度{bk_m:.3f}m = {cl_m+bk_m:.3f}m ≠ 孔深{d_m:.2f}m{hint}"
            )

        # Check linear charge density: q1 / charge_len_m vs source cell
        if c_lin is not None and q1 is not None and cl_m is not None and cl_m > 0:
            lin_raw = _to_float(row[c_lin])
            by_chg = q1 / cl_m
            if lin_raw is None:
                density_missing_rows.append(f"{label}({by_chg:.3f}kg/m)")
            elif abs(lin_raw - by_chg) > max(0.01, 0.02 * by_chg):
                if d_m and d_m > 0 and abs(lin_raw - (q1 / d_m)) <= max(0.01, 0.02 * (q1 / d_m)):
                    density_depth_rows.append(f"{label}(原表{lin_raw:.4f}≈q/孔深, 按装药长应为{by_chg:.3f})")
                else:
                    anomalies.append(
                        f"{label}（第{r_i}行）：原表线装药密度={lin_raw:.4f}kg/m，按单孔药量÷装药长度={by_chg:.3f}kg/m（差异超2%，请按源表口径核定）"
                    )

        # Tech-parameter summary row checks
        area = _to_float(row[c_area]) if c_area is not None else None
        adv = _to_float(row[c_adv]) if c_adv is not None else None
        vol = _to_float(row[c_vol]) if c_vol is not None else None
        tot_q = _to_float(row[c_tot_q]) if c_tot_q is not None else None
        pf = _to_float(row[c_pf]) if c_pf is not None else None
        dens = _to_float(row[c_dens]) if c_dens is not None else None
        part_name = _clean_text(row[c_part]) if c_part is not None else label

        if area is not None and adv is not None and vol is not None and abs(area * adv - vol) > max(0.5, 0.01 * vol):
            anomalies.append(
                f"{part_name}：开挖断面×预期进尺={area*adv:.2f}m³ ≠ 原表爆破方量={vol:.2f}m³"
            )
        if tot_q is not None and vol is not None and vol > 0 and pf is not None and abs((tot_q / vol) - pf) > max(0.02, 0.02 * pf):
            anomalies.append(
                f"{part_name}：总药量÷方量={tot_q/vol:.4f}kg/m³ ≠ 原表单耗={pf:.4f}kg/m³"
            )
        if n_h is not None and area is not None and area > 0 and dens is not None and abs((n_h / area) - dens) > max(0.02, 0.02 * dens):
            anomalies.append(
                f"{part_name}：钻孔总数÷断面={n_h/area:.4f}孔/m² ≠ 原表密集系数={dens:.4f}孔/m²"
            )

        if area is not None or adv is not None or vol is not None:
            facts.setdefault("summary_rows", []).append({
                "part": part_name,
                "section_area_m2": area,
                "advance_m": adv,
                "volume_m3": vol,
                "total_holes": n_h,
                "total_charge_kg": tot_q,
                "powder_factor_kg_per_m3": pf,
            })

    if density_depth_rows:
        anomalies.append(
            "线装药密度口径提示：原表部分行按“单孔药量÷孔深”（而非装药长度）折算："
            + "；".join(density_depth_rows[:6])
        )
    if density_missing_rows:
        anomalies.append(
            "线装药密度原表留空（已保留“—”，参考值=单孔药量÷装药长度）："
            + "；".join(dict.fromkeys(density_missing_rows))
        )

    total_holes_all = 0.0
    total_charge_all = 0.0
    for grp_rows, st_row in row_groups:
        if st_row is None:
            continue
        grp_holes = sum(_to_float(r[c_holes]) or 0.0 for r in grp_rows) if c_holes is not None else 0.0
        grp_stage = sum(_to_float(r[c_stage]) or 0.0 for r in grp_rows) if c_stage is not None else 0.0
        total_holes_all += grp_holes
        total_charge_all += grp_stage
        st_h = _to_float(st_row[c_holes]) if c_holes is not None else None
        st_q = _to_float(st_row[c_stage]) if c_stage is not None else None
        grp_label = _clean_text(grp_rows[0][c_part]) if (grp_rows and c_part is not None and _clean_text(grp_rows[0][c_part])) else "本小节"
        if c_holes is not None and st_h is not None and abs(grp_holes - st_h) > 0.01:
            anomalies.append(f"{grp_label}小计孔数核对：明细求和={grp_holes:.0f} ≠ 原表小计={st_h:.0f}")
        if c_stage is not None and st_q is not None and abs(grp_stage - st_q) > max(0.05, 0.005 * st_q):
            anomalies.append(f"{grp_label}小计段药量核对：明细求和={grp_stage:.3f}kg ≠ 原表小计={st_q:.3f}kg")
    if has_holes:
        facts["subtotal_holes"] = total_holes_all or sum_holes
    if has_stage:
        facts["subtotal_charge_kg"] = round(total_charge_all or sum_stage, 4)

    return anomalies, facts


def _render_md_table(block: Dict[str, Any]) -> str:
    headers = block["headers"]
    lines = [
        "| " + " | ".join(h.replace("|", "\\|") for h in headers) + " |",
        "| " + " | ".join("---" for _ in headers) + " |",
    ]
    for row in block["rows"] + block["subtotals"]:
        cells = [_clean_text(v) or EMPTY_CELL for v in row]
        while len(cells) < len(headers):
            cells.append(EMPTY_CELL)
        lines.append("| " + " | ".join(c.replace("|", "\\|") for c in cells[: len(headers)]) + " |")
    return "\n".join(lines)


def _check_scope_mismatch(
    text: str, target_keywords: Sequence[str], foreign_keywords: Sequence[str]
) -> Optional[str]:
    if not text:
        return None
    has_target = any(k in text for k in target_keywords if k)
    hits_foreign = [k for k in foreign_keywords if k and k in text]
    if hits_foreign and not has_target:
        return f"表题/页签命中其他部位关键词 {hits_foreign} 且未命中目标 {list(target_keywords)}，疑似跨部位混放"
    if hits_foreign and has_target:
        return f"表题同时含目标与疑似其他部位关键词 {hits_foreign}，请核对表头串位"
    return None


def main() -> int:
    ap = argparse.ArgumentParser(description="Render Excel source tables verbatim with physics audits.")
    ap.add_argument("--xlsx", action="append", required=True, help="Source .xlsx file path (repeatable)")
    ap.add_argument("--out-md", required=True, help="Output Markdown path for rendered tables")
    ap.add_argument("--out-json", required=True, help="Output JSON path for structured facts & anomalies")
    ap.add_argument("--target-keywords", default="", help="Comma-separated target structure keywords")
    ap.add_argument("--foreign-keywords", default="", help="Comma-separated non-target structure keywords to flag")
    args = ap.parse_args()

    target_kw = [x.strip() for x in args.target_keywords.split(",") if x.strip()]
    foreign_kw = [x.strip() for x in args.foreign_keywords.split(",") if x.strip()]

    md_parts: List[str] = []
    all_blocks: List[Dict[str, Any]] = []
    excluded_blocks: List[Dict[str, Any]] = []
    block_idx = 0

    for xlsx_path_str in args.xlsx:
        xlsx_path = Path(xlsx_path_str)
        wb = openpyxl.load_workbook(str(xlsx_path), data_only=True)
        for sheet_name in wb.sheetnames:
            ws = wb[sheet_name]
            bands = _find_row_bands(ws)
            for r0, r1 in bands:
                col_groups = _find_col_ranges(ws, r0, r1)
                for c0, c1 in col_groups:
                    # Skip tiny stray formula scratchpads (<2 rows or <2 cols)
                    if (r1 - r0 + 1) < 2 or (c1 - c0 + 1) < 2:
                        continue
                    blk = _extract_block(ws, r0, r1, c0, c1)
                    if not blk["rows"]:
                        continue
                    block_idx += 1
                    bid = f"tbl_{block_idx:02d}"
                    scope_note = _check_scope_mismatch(
                        f"{sheet_name} {blk['title']}", target_kw, foreign_kw
                    )
                    anomalies, facts = _audit_blast_block(blk)
                    entry = {
                        "block_id": bid,
                        "source_file": xlsx_path.name,
                        "sheet": sheet_name,
                        "row_range": blk["row_range"],
                        "col_range": blk["col_range"],
                        "title": blk["title"] or f"{sheet_name} R{r0}-R{r1}C{c0}-C{c1}",
                        "headers": blk["headers"],
                        "row_count": len(blk["rows"]),
                        "has_subtotal": bool(blk["subtotals"]),
                        "scope_warning": scope_note,
                        "anomalies": anomalies,
                        "facts": facts,
                        "markdown": _render_md_table(blk),
                    }
                    all_blocks.append(entry)
                    if scope_note and "且未命中目标" in scope_note:
                        excluded_blocks.append(
                            {
                                "block_id": bid,
                                "sheet": sheet_name,
                                "title": entry["title"],
                                "reason": scope_note,
                            }
                        )
                    md_parts.append(f"### {{TABLE:{bid}}} {entry['title']}")
                    md_parts.append(
                        f"<!--BLOCK_START:{bid}-->\n"
                        f"{entry['markdown']}\n"
                        f"<!--BLOCK_END:{bid}-->"
                    )
                    if scope_note:
                        md_parts.append(f"> 〔范围提示｜{bid}〕{scope_note}")
                    if anomalies:
                        md_parts.append(f"> 〔源表核对｜{bid}〕" + "；".join(anomalies))
                    md_parts.append("")

    # Build canonical summary JSON (no internal block markers in body output later)
    out_md = Path(args.out_md)
    out_md.parent.mkdir(parents=True, exist_ok=True)
    out_md.write_text("\n".join(md_parts) + "\n", encoding="utf-8")

    payload = {
        "sources": [Path(p).name for p in args.xlsx],
        "target_keywords": target_kw,
        "foreign_keywords": foreign_kw,
        "block_count": len(all_blocks),
        "excluded_blocks": excluded_blocks,
        "blocks": all_blocks,
    }
    out_json = Path(args.out_json)
    out_json.parent.mkdir(parents=True, exist_ok=True)
    out_json.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({
        "ok": True,
        "block_count": len(all_blocks),
        "excluded_count": len(excluded_blocks),
        "anomaly_blocks": sum(1 for b in all_blocks if b["anomalies"]),
        "out_md": str(out_md),
        "out_json": str(out_json),
    }, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
