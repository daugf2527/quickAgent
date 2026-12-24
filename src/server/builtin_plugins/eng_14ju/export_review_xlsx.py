#!/usr/bin/env python3
"""Export any multi-expert review Markdown report into an annotated Excel (.xlsx) ledger.

Generic Markdown-to-Excel converter (no hardcoded project/plan rows):
- Splits report by `## ` sections.
- Converts Markdown tables (and bullet lists when a section has no table) into styled sheets.
- Adds native Excel cell comments (`openpyxl.comments.Comment`) on actionable/flagged rows.
- Adds interactive review tracking columns (`复核状态` dropdown, `责任人`, `整改回复`) on issue sheets.
- Builds a `汇总封面` sheet with live Excel formulas referencing each section sheet.
"""
from __future__ import annotations

import argparse
import re
from pathlib import Path
from typing import Any

from openpyxl import Workbook
from openpyxl.comments import Comment
from openpyxl.styles import Alignment, Border, Font, PatternFill, Side
from openpyxl.utils import get_column_letter
from openpyxl.worksheet.datavalidation import DataValidation

NAVY_FILL = PatternFill("solid", fgColor="1F3A5F")
SUB_FILL = PatternFill("solid", fgColor="EBF1F8")
ZEBRA_FILL = PatternFill("solid", fgColor="F7F9FC")
RED_FILL = PatternFill("solid", fgColor="FDECEA")
AMBER_FILL = PatternFill("solid", fgColor="FFF8E1")
GREEN_FILL = PatternFill("solid", fgColor="E8F5E9")
HEADER_FONT = Font(name="Microsoft YaHei", size=10, bold=True, color="FFFFFF")
TITLE_FONT = Font(name="Microsoft YaHei", size=14, bold=True, color="1F3A5F")
BODY_FONT = Font(name="Microsoft YaHei", size=9, color="1A1A1A")
BOLD_FONT = Font(name="Microsoft YaHei", size=9, bold=True, color="1A1A1A")
THIN = Side(border_style="thin", color="CFD8DC")
BORDER = Border(left=THIN, right=THIN, top=THIN, bottom=THIN)
INVALID_SHEET_CHARS = re.compile(r"[\\/*?:\[\]]")


def _clean_md(text: str) -> str:
    s = text.strip()
    s = re.sub(r"\*\*(.*?)\*\*", r"\1", s)
    s = re.sub(r"`([^`]*)`", r"\1", s)
    s = re.sub(r"<br\s*/?>", "\n", s, flags=re.I)
    return s.strip()


def _safe_sheet_name(title: str, used: set[str]) -> str:
    base = INVALID_SHEET_CHARS.sub(" ", _clean_md(title)).strip()
    # Keep Excel's 31-char hard limit cleanly.
    base = base[:31].rstrip() or "明细"
    name = base
    idx = 2
    while name in used:
        suffix = f"_{idx}"
        name = f"{base[:31 - len(suffix)]}{suffix}"
        idx += 1
    used.add(name)
    return name


def _is_sep_row(line: str) -> bool:
    cells = [c.strip() for c in line.strip().strip("|").split("|")]
    return bool(cells) and all(re.fullmatch(r":?-{2,}:?", c) for c in cells)


def _split_row(line: str) -> list[str]:
    return [_clean_md(c) for c in line.strip().strip("|").split("|")]


def _parse_sections(md_text: str) -> tuple[str, list[str], list[dict[str, Any]]]:
    doc_title = "多专家会审意见表"
    intro_lines: list[str] = []
    sections: list[dict[str, Any]] = []
    current: dict[str, Any] | None = None

    for raw in md_text.splitlines():
        line = raw.rstrip()
        if line.startswith("# ") and not line.startswith("## "):
            doc_title = _clean_md(line[2:])
            continue
        if line.startswith("## "):
            current = {"title": _clean_md(line[3:]), "lines": []}
            sections.append(current)
            continue
        if current is None:
            if line.strip() and line.strip() != "---":
                intro_lines.append(_clean_md(line))
        else:
            current["lines"].append(line)

    for sec in sections:
        tables: list[tuple[list[str], list[list[str]]]] = []
        notes: list[str] = []
        i = 0
        lines = sec["lines"]
        while i < len(lines):
            cur = lines[i].strip()
            if cur.startswith("|") and i + 1 < len(lines) and _is_sep_row(lines[i + 1]):
                headers = _split_row(cur)
                rows: list[list[str]] = []
                i += 2
                while i < len(lines) and lines[i].strip().startswith("|"):
                    row = _split_row(lines[i])
                    if len(row) < len(headers):
                        row.extend([""] * (len(headers) - len(row)))
                    rows.append(row[: len(headers)])
                    i += 1
                tables.append((headers, rows))
                continue
            if cur and cur != "---":
                notes.append(_clean_md(cur.lstrip("-* ").strip() if cur.startswith(("- ", "* ")) else cur))
            i += 1
        sec["tables"] = tables
        sec["notes"] = notes
    return doc_title, intro_lines, sections


def _row_fill(row_text: str, section_title: str) -> PatternFill | None:
    if any(k in row_text for k in ("废止", "红牌", "不予通过", "一票否决", "拦截", "错配", "无此版次", "五席全中")):
        return RED_FILL
    if any(k in row_text for k in ("待核实", "冲突", "过渡期", "预警", "缺失", "缺正文")):
        return AMBER_FILL
    if any(k in section_title for k in ("一致", "合规", "不需改")):
        return GREEN_FILL
    return None


def _is_actionable_section(title: str) -> bool:
    return not any(k in title for k in ("结论", "一致", "不需改"))


def _add_comment(cell: Any, text: str, author: str = "五席会审") -> None:
    clean = text.strip()
    if not clean:
        return
    cmt = Comment(clean[:900], author)
    cmt.width = 360
    cmt.height = max(90, min(280, 22 * (len(clean) // 26 + 3)))
    cell.comment = cmt


def _auto_fit_sheet(ws: Any, max_col: int) -> None:
    for col_idx in range(1, max_col + 1):
        letter = get_column_letter(col_idx)
        max_len = 10
        for cell in ws[letter]:
            val = str(cell.value or "")
            if not val or val.startswith("="):
                continue
            # Estimate CJK width roughly as 1.8x ASCII
            width = max((sum(1.8 if ord(ch) > 127 else 1.0 for ch in ln) for ln in val.splitlines()), default=0)
            if width > max_len:
                max_len = width
        ws.column_dimensions[letter].width = min(max(max_len + 3, 12), 54)


def export_markdown_to_xlsx(md_path: Path, out_path: Path) -> dict[str, Any]:
    md_text = md_path.read_text(encoding="utf-8")
    doc_title, intro_lines, sections = _parse_sections(md_text)

    wb = Workbook()
    cover = wb.active
    cover.title = "汇总封面"
    cover.views.sheetView[0].showGridLines = True
    used_names = {"汇总封面"}

    total_comments = 0
    sheet_stats: list[tuple[str, str, int, int]] = []

    for sec in sections:
        sec_title = sec["title"]
        sname = _safe_sheet_name(sec_title, used_names)
        ws = wb.create_sheet(title=sname)
        ws.views.sheetView[0].showGridLines = True

        # Banner
        ws.merge_cells(start_row=1, start_column=1, end_row=1, end_column=6)
        b = ws.cell(row=1, column=1, value=sec_title)
        b.font = TITLE_FONT
        b.fill = SUB_FILL
        b.alignment = Alignment(vertical="center", wrap_text=True)
        ws.row_dimensions[1].height = 28

        r_idx = 3
        actionable = _is_actionable_section(sec_title)
        data_row_count = 0
        sec_comments = 0
        max_cols_seen = 6

        if sec["tables"]:
            for t_idx, (headers, rows) in enumerate(sec["tables"]):
                full_headers = list(headers)
                if actionable and not any("复核状态" in h for h in full_headers):
                    full_headers.extend(["复核状态", "责任人", "整改回复"])
                max_cols_seen = max(max_cols_seen, len(full_headers))
                if t_idx > 0:
                    r_idx += 1
                header_row = r_idx
                for c_idx, h in enumerate(full_headers, 1):
                    cell = ws.cell(row=r_idx, column=c_idx, value=h)
                    cell.font = HEADER_FONT
                    cell.fill = NAVY_FILL
                    cell.border = BORDER
                    cell.alignment = Alignment(horizontal="center", vertical="center", wrap_text=True)
                ws.row_dimensions[r_idx].height = 26
                r_idx += 1

                first_data_row = r_idx
                for row_offset, row in enumerate(rows):
                    joined = " | ".join(row)
                    fill = _row_fill(joined, sec_title) or (ZEBRA_FILL if row_offset % 2 == 1 else None)
                    for c_idx, val in enumerate(row, 1):
                        cell = ws.cell(row=r_idx, column=c_idx, value=val)
                        cell.font = BOLD_FONT if c_idx == 1 else BODY_FONT
                        if fill:
                            cell.fill = fill
                        cell.border = BORDER
                        cell.alignment = Alignment(vertical="top", wrap_text=True)
                    if actionable and len(full_headers) > len(headers):
                        status_val = "待核实" if "待核实" in sec_title else "待整改"
                        for extra_idx, extra_val in enumerate((status_val, "", ""), start=len(headers) + 1):
                            cell = ws.cell(row=r_idx, column=extra_idx, value=extra_val)
                            cell.font = BODY_FONT
                            if fill:
                                cell.fill = fill
                            cell.border = BORDER
                            cell.alignment = Alignment(horizontal="center" if extra_idx == len(headers) + 1 else "left", vertical="top", wrap_text=True)
                    # Native Excel cell comment summarizing source, evidence, and action
                    comment_parts = [f"【{sec_title}】"]
                    for h, v in zip(headers, row, strict=True):
                        if v:
                            comment_parts.append(f"{h}: {v}")
                    if actionable:
                        comment_parts.append("处置提示: 整改闭环后请将“复核状态”改为“已修改”并留痕。")
                        target_col = 2 if len(row) >= 2 and len(row[0]) <= 5 else 1
                        _add_comment(ws.cell(row=r_idx, column=target_col), "\n".join(comment_parts))
                        sec_comments += 1
                    r_idx += 1
                    data_row_count += 1

                if actionable and len(full_headers) > len(headers) and rows:
                    status_col = get_column_letter(len(headers) + 1)
                    dv = DataValidation(type="list", formula1='"待整改,已修改,不采纳,待核实"', allow_blank=True)
                    ws.add_data_validation(dv)
                    dv.add(f"{status_col}{first_data_row}:{status_col}{r_idx - 1}")

                if t_idx == 0:
                    ws.freeze_panes = f"A{header_row + 1}"
                    ws.auto_filter.ref = f"A{header_row}:{get_column_letter(len(full_headers))}{max(header_row, r_idx - 1)}"

            if sec["notes"]:
                r_idx += 1
                ws.cell(row=r_idx, column=1, value="补充说明").font = BOLD_FONT
                r_idx += 1
                for note in sec["notes"]:
                    ws.merge_cells(start_row=r_idx, start_column=1, end_row=r_idx, end_column=max_cols_seen)
                    c = ws.cell(row=r_idx, column=1, value=note)
                    c.font = BODY_FONT
                    c.alignment = Alignment(vertical="top", wrap_text=True)
                    r_idx += 1
        else:
            headers = ["序号", "意见内容", "复核状态", "责任人", "备注"] if actionable else ["序号", "说明内容"]
            max_cols_seen = len(headers)
            for c_idx, h in enumerate(headers, 1):
                cell = ws.cell(row=r_idx, column=c_idx, value=h)
                cell.font = HEADER_FONT
                cell.fill = NAVY_FILL
                cell.border = BORDER
                cell.alignment = Alignment(horizontal="center", vertical="center")
            ws.row_dimensions[r_idx].height = 24
            r_idx += 1
            first_data_row = r_idx
            for idx, note in enumerate(sec["notes"], 1):
                fill = _row_fill(note, sec_title) or (ZEBRA_FILL if idx % 2 == 0 else None)
                vals = [idx, note, "待核实" if "待核实" in sec_title else "待整改", "", ""] if actionable else [idx, note]
                for c_idx, v in enumerate(vals, 1):
                    cell = ws.cell(row=r_idx, column=c_idx, value=v)
                    cell.font = BOLD_FONT if c_idx == 1 else BODY_FONT
                    if fill:
                        cell.fill = fill
                    cell.border = BORDER
                    cell.alignment = Alignment(horizontal="center" if c_idx in (1, 3) else "left", vertical="top", wrap_text=True)
                if actionable:
                    _add_comment(ws.cell(row=r_idx, column=2), f"【{sec_title}】\n{note}")
                    sec_comments += 1
                r_idx += 1
                data_row_count += 1
            if actionable and data_row_count:
                dv = DataValidation(type="list", formula1='"待整改,已修改,不采纳,待核实"', allow_blank=True)
                ws.add_data_validation(dv)
                dv.add(f"C{first_data_row}:C{r_idx - 1}")
            ws.freeze_panes = "A4"

        total_comments += sec_comments
        sheet_stats.append((sec_title, sname, data_row_count, sec_comments))
        _auto_fit_sheet(ws, max_cols_seen)
        ws.page_setup.orientation = ws.ORIENTATION_LANDSCAPE
        ws.page_setup.fitToWidth = 1
        ws.page_setup.fitToHeight = 0

    # Populate Cover Sheet with live Excel formulas
    cover.merge_cells("A1:E1")
    tcell = cover["A1"]
    tcell.value = doc_title
    tcell.font = Font(name="Microsoft YaHei", size=16, bold=True, color="FFFFFF")
    tcell.fill = NAVY_FILL
    tcell.alignment = Alignment(horizontal="center", vertical="center")
    cover.row_dimensions[1].height = 38

    r = 3
    for line in intro_lines[:8]:
        cover.merge_cells(start_row=r, start_column=1, end_row=r, end_column=5)
        c = cover.cell(row=r, column=1, value=line)
        c.font = BODY_FONT
        c.alignment = Alignment(vertical="center", wrap_text=True)
        r += 1

    r += 1
    for c_idx, h in enumerate(["章节", "工作表", "条目数", "原生批注数", "说明"], 1):
        cell = cover.cell(row=r, column=c_idx, value=h)
        cell.font = HEADER_FONT
        cell.fill = NAVY_FILL
        cell.border = BORDER
        cell.alignment = Alignment(horizontal="center", vertical="center")
    cover.row_dimensions[r].height = 24
    r += 1
    start_stat_row = r
    for sec_title, sname, cnt, cmt_cnt in sheet_stats:
        cover.cell(row=r, column=1, value=sec_title).font = BODY_FONT
        link_cell = cover.cell(row=r, column=2, value=sname)
        link_cell.hyperlink = f"#'{sname}'!A1"
        link_cell.font = Font(name="Microsoft YaHei", size=9, color="0B57D0", underline="single")
        cnt_cell = cover.cell(row=r, column=3, value=cnt)
        cnt_cell.alignment = Alignment(horizontal="center")
        cmt_cell = cover.cell(row=r, column=4, value=cmt_cnt)
        cmt_cell.alignment = Alignment(horizontal="center")
        note_cell = cover.cell(row=r, column=5, value="可筛选/含复核下拉/悬停查看单元格批注" if cmt_cnt else "背景与汇总说明")
        note_cell.font = BODY_FONT
        for col in range(1, 6):
            cover.cell(row=r, column=col).border = BORDER
            if (r - start_stat_row) % 2 == 1:
                cover.cell(row=r, column=col).fill = ZEBRA_FILL
        r += 1

    # Totals row with live Excel SUM formulas
    cover.cell(row=r, column=1, value="合计").font = BOLD_FONT
    cover.cell(row=r, column=2, value=f"{len(sheet_stats)} 个明细表").font = BOLD_FONT
    sum_cnt = cover.cell(row=r, column=3, value=f"=SUM(C{start_stat_row}:C{r - 1})")
    sum_cnt.font = BOLD_FONT
    sum_cnt.alignment = Alignment(horizontal="center")
    sum_cmt = cover.cell(row=r, column=4, value=f"=SUM(D{start_stat_row}:D{r - 1})")
    sum_cmt.font = BOLD_FONT
    sum_cmt.alignment = Alignment(horizontal="center")
    cover.cell(row=r, column=5, value="红底=废止/拦截/全票必改，黄底=待核实/冲突/过渡期，绿底=已核合规").font = BODY_FONT
    for col in range(1, 6):
        cover.cell(row=r, column=col).fill = SUB_FILL
        cover.cell(row=r, column=col).border = BORDER

    _auto_fit_sheet(cover, 5)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    wb.save(out_path)
    return {"output": str(out_path), "sheets": len(wb.sheetnames), "total_rows": sum(x[2] for x in sheet_stats), "total_comments": total_comments}


def main() -> int:
    ap = argparse.ArgumentParser(description="Export multi-expert review Markdown into an annotated .xlsx ledger.")
    ap.add_argument("input_md", help="Input Markdown report path")
    ap.add_argument("output_xlsx", help="Output .xlsx path")
    args = ap.parse_args()
    res = export_markdown_to_xlsx(Path(args.input_md), Path(args.output_xlsx))
    print(res)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
