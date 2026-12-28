#!/usr/bin/env python3
"""
extract_cad_by_frames.py — 通用 CAD (.dwg/.dxf) 分图框语义拆解、完整轴网分跨链与大地坐标方位核验引擎

解决问题（针对运行轨迹暴露的 4 大痛点）：
1. 彻底替代 AI 在运行轨迹里手搓 10 个临时拆图脚本和瞎猜 `cad_eval` 字段名；
2. 子图框（frame）与详图子视图（sub_view）几何包含归属：每条文字/焊缝/构件标注绑定到最小包围子视图，
   彻底杜绝一维词表拍扁后把“焊缝趾部区”张冠李戴成“边坡挡墙坡脚”；
3. 不截断、不去重的横纵完整 AXIS_DIM 尺寸链还原：按坐标共线聚类、保留重复跨距、核验分跨求和 == 总尺寸，
   清晰区分标准主跨链与局部开门洞变跨链；
4. 空间坐标系与方位真值门禁：自动识别高斯-克吕格大地测量坐标（X=东, Y=北, 单位m）并输出相对南北东西顺序表；
   若为局部毫米绘图坐标且未检出指北针，则明确标注 orientation_verified=false 并禁止瞎编东南西北；
5. 兼容 Python 3.7.9+（纯标准库，零第三方依赖）。
"""
from __future__ import annotations

import argparse
import collections
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys

STD_MEMBER_RE = re.compile(
    r"(?:GZ|KFZ|KZ|GL|GJ|ZC|TL|SC|XG|LT|QL|YC|MZ|MJ|DZ|WJ|ZJG)[-\s]*[ØΦφ□方圆H]?\d+(?:[*×xX]\d+(?:\.\d+)?){0,2}(?:mm)?",
    re.IGNORECASE,
)
PROFILE_SPEC_RE = re.compile(
    r"(?:圆管|方管|焊管|圆钢|角钢|槽钢|工字钢|H型钢|彩钢瓦|透明瓦|压型钢板)[：:\s]*[ØΦφ]?\d+(?:\.\d+)?(?:[*×xX]\d+(?:\.\d+)?){0,2}(?:mm)?",
    re.IGNORECASE,
)
ELEV_TEXT_RE = re.compile(r"^(?:[±+\-−]?\d{1,4}\.\d{3}|.*标高.*|.*门洞[:：]?\s*高.*|.*\d+(?:\.\d+)?%\s*)$")
NORTH_TEXT_RE = re.compile(r"^(?:N|北|指北|NORTH)$", re.IGNORECASE)
TITLE_BLOCK_SIGN_RE = re.compile(
    r"^(?:审\s*定|核\s*定|审\s*查|校\s*核|设\s*计|制\s*图|描\s*图|批\s*准|比\s*例|图\s*号|日\s*期|"
    r"施工图(?:阶段)?|阶段|专业|负责人|项目经理|总工程师|工程名称|图名|签\s*字|版本|版次|会\s*签|日期|"
    r"APPROVED|CHECKED|DESIGNED|DRAWN|SCALE|DATE|DWG\.?\s*NO\.?)$",
    re.IGNORECASE,
)


def _is_genuine_data_table(cleaned_rows: list[str]) -> tuple[bool, str]:
    """Classify a CAD grid frame as a genuine multi-column data table vs title block / single-column callout."""
    if len(cleaned_rows) < 2:
        return False, "single_row_callout"
    multi_col_rows = 0
    all_cells = []
    for row_s in cleaned_rows:
        cells = [c.strip() for c in row_s.split("|") if c.strip()]
        if len(cells) >= 2:
            multi_col_rows += 1
        all_cells.extend(cells)
    if multi_col_rows < 2:
        return False, "single_column_callout"
    if not all_cells:
        return False, "empty"
    sign_hits = sum(1 for c in all_cells if TITLE_BLOCK_SIGN_RE.match(re.sub(r"[:：\s]+$", "", c)))
    if len(all_cells) <= 24 and sign_hits >= 3 and (sign_hits / float(len(all_cells))) >= 0.25:
        return False, "title_block_meta"
    return True, "data_table"


def clean_cad_text(s: str) -> str:
    if not s:
        return ""
    s = re.sub(r"m%%1303%%131", "m³", s, flags=re.IGNORECASE)
    s = re.sub(r"m%%1302%%131", "m²", s, flags=re.IGNORECASE)
    s = re.sub(r"%%[cC]", "Φ", s)
    s = re.sub(r"%%[dD]", "°", s)
    s = re.sub(r"%%[pP]", "±", s)
    s = re.sub(r"%%13[0-9]", "", s)
    return s.strip()


def find_maiyulao_cad() -> str | None:
    env_bin = os.environ.get("MAIYULAO_CAD_BIN", "").strip()
    cands = [
        env_bin if env_bin else None,
        shutil.which("maiyulao-cad"),
        str(pathlib.Path.home() / ".local/bin/maiyulao-cad"),
        "/home/user10/v2-deploy/agent-v2/bin/maiyulao-cad",
        "/home/user10/v2-deploy/cad-update-1121-NLSEVk/maiyulao-cad",
        shutil.which("cadpeek-rs"),
        str(pathlib.Path.home() / ".local/bin/cadpeek-rs"),
        "/home/user10/v2-deploy/agent-v2/bin/cadpeek-rs",
    ]
    for c in cands:
        if c and pathlib.Path(c).is_file():
            return c
    return None


def _bbox_valid(bb) -> bool:
    return isinstance(bb, (list, tuple)) and len(bb) == 4 and all(isinstance(v, (int, float)) for v in bb)


def _bbox_norm(bb):
    x0, y0, x1, y1 = float(bb[0]), float(bb[1]), float(bb[2]), float(bb[3])
    return [min(x0, x1), min(y0, y1), max(x0, x1), max(y0, y1)]


def _bbox_area(bb) -> float:
    return max(0.0, bb[2] - bb[0]) * max(0.0, bb[3] - bb[1])


def _point_in_bbox(x: float, y: float, bb, pad: float = 0.0) -> bool:
    return (bb[0] - pad) <= x <= (bb[2] + pad) and (bb[1] - pad) <= y <= (bb[3] + pad)


def _assign_frame(x: float, y: float, frames: list[dict]) -> int | None:
    hits = []
    for fr in frames:
        bb = fr.get("bbox_num")
        if bb and _point_in_bbox(x, y, bb, pad=10.0):
            hits.append((_bbox_area(bb), fr["index"]))
    if not hits:
        return None
    hits.sort()
    return hits[0][1]


def _assign_sub_view(x: float, y: float, sub_views: list[dict], frame_idx: int | None) -> str | None:
    hits = []
    for sv in sub_views:
        title = sv.get("title") or ""
        if not title:
            continue
        bb = sv.get("bbox_num")
        if not bb:
            continue
        sv_fi = sv.get("frame_index")
        if frame_idx is not None and sv_fi is not None and sv_fi != frame_idx:
            continue
        # Slightly pad sub_view bbox because callout text often sits right next to the geometry box
        w = max(100.0, bb[2] - bb[0])
        h = max(100.0, bb[3] - bb[1])
        pad = min(4000.0, max(500.0, 0.25 * max(w, h)))
        if _point_in_bbox(x, y, bb, pad=pad):
            hits.append((_bbox_area(bb), title))
    if not hits:
        return None
    hits.sort()
    return hits[0][1]


def _extract_raw_from_cad(cli: str, dwg_path: pathlib.Path) -> tuple[dict, dict]:
    cad_env = dict(os.environ)
    cad_env["CADPEEK_WORKING_SET_MB"] = cad_env.get("CADPEEK_WORKING_SET_MB", "6144")

    # 1) inspect --json (structural frames, sub_views, title_block, design_notes, tables)
    r_ins = subprocess.run(
        [cli, "inspect", str(dwg_path), "--max-texts", "5000", "--json"],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True, timeout=120, env=cad_env
    )
    if r_ins.returncode == 2:
        r_ins = subprocess.run(
            [cli, "inspect", str(dwg_path), "--json"],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True, timeout=120, env=cad_env
        )
    if r_ins.returncode != 0 or not r_ins.stdout.strip():
        raise RuntimeError("CAD inspect failed: rc={} err={}".format(r_ins.returncode, (r_ins.stderr or "")[:300]))
    ins_payload = json.loads(r_ins.stdout)
    ins = ins_payload.get("inspect", ins_payload)

    # 2) eval --json (full un-truncated texts with (x,y) coords + full dimensions with bbox + north arrow check)
    eval_data = {"texts": [], "dims": [], "north_layers": [], "drawing_bbox": None, "ok": False}
    js_code = (
        "const doc = cad.open(" + json.dumps(str(dwg_path), ensure_ascii=False) + ");\n"
        "const s = doc.summary ? doc.summary({ include_frames: false }) : {};\n"
        "const rawTexts = doc.texts ? doc.texts({ limit: 8000, include_hidden: false }) : [];\n"
        "const texts = [];\n"
        "const northLayers = [];\n"
        "for (let i = 0; i < rawTexts.length; i++) {\n"
        "  const t = rawTexts[i] || {};\n"
        "  const txt = String(t.text || t.value || t.contents || '').trim();\n"
        "  if (!txt) continue;\n"
        "  const bb = Array.isArray(t.bbox) && t.bbox.length === 4 ? t.bbox : null;\n"
        "  const x = (typeof t.x === 'number') ? t.x : (bb ? (bb[0] + bb[2]) * 0.5 : null);\n"
        "  const y = (typeof t.y === 'number') ? t.y : (bb ? (bb[1] + bb[3]) * 0.5 : null);\n"
        "  const lay = String(t.layer || '');\n"
        "  if (/指北|NORTH|compass/i.test(lay) || /^(?:N|北|指北针)$/i.test(txt)) {\n"
        "    northLayers.push({ layer: lay, text: txt, x: x, y: y });\n"
        "  }\n"
        "  texts.push({ h: t.handle || '', l: lay, t: txt, x: x, y: y, ht: t.height || 0 });\n"
        "}\n"
        "const rawDims = doc.dimensions ? doc.dimensions({ include_hidden: false }) : [];\n"
        "const dims = [];\n"
        "for (let i = 0; i < rawDims.length; i++) {\n"
        "  const d = rawDims[i] || {};\n"
        "  dims.push({\n"
        "    h: d.handle || '',\n"
        "    l: String(d.layer || ''),\n"
        "    dt: String(d.display_text || ''),\n"
        "    nt: (typeof d.numeric_text === 'number') ? d.numeric_text : null,\n"
        "    am: (typeof d.actual_measurement === 'number') ? d.actual_measurement : null,\n"
        "    ov: !!d.is_overridden,\n"
        "    md: (typeof d.mismatch_delta === 'number') ? d.mismatch_delta : 0,\n"
        "    bb: Array.isArray(d.bbox) && d.bbox.length === 4 ? d.bbox : null\n"
        "  });\n"
        "}\n"
        "return { ok: true, bbox: s.bbox || null, text_total: rawTexts.length, dim_total: rawDims.length, texts: texts, dims: dims, north_layers: northLayers };\n"
    )
    try:
        r_ev = subprocess.run(
            [cli, "eval", "--workspace", "/", "--code", js_code, "--max-open-bytes", "268435456", "--json"],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True, timeout=120, env=cad_env
        )
        if r_ev.returncode == 0 and r_ev.stdout.strip():
            ev_json = json.loads(r_ev.stdout)
            res = ev_json.get("result", ev_json)
            if isinstance(res, dict) and res.get("ok"):
                eval_data = res
    except Exception as exc:
        eval_data["error"] = str(exc)

    return ins, eval_data


def _detect_unit_to_mm(axis_dims: list[dict], frames: list[dict]) -> tuple[float, str]:
    """Auto-detect CAD drawing units (millimeters vs meters) from frame extents & dimension magnitudes."""
    frame_spans = []
    for fr in frames:
        bb = fr.get("bbox_num")
        if bb:
            frame_spans.append(max(bb[2] - bb[0], bb[3] - bb[1]))
    dim_vals = []
    for d in axis_dims:
        v = d.get("nt") if (isinstance(d.get("nt"), (int, float)) and d["nt"] > 0) else d.get("am")
        if isinstance(v, (int, float)) and v > 0:
            dim_vals.append(float(v))
    max_frame = max(frame_spans) if frame_spans else 0.0
    max_dim = max(dim_vals) if dim_vals else 0.0
    med_dim = sorted(dim_vals)[len(dim_vals) // 2] if dim_vals else 0.0
    # Meter-unit civil/road/hydro layout drawings typically have frame spans 50..2000 and dim medians < 300
    if (0 < max_frame < 2500.0 and max_dim < 2500.0) or (dim_vals and med_dim < 150.0 and max_dim < 2000.0):
        return 1000.0, "m"
    return 1.0, "mm"


def _cluster_axis_chains(axis_dims: list[dict], frames: list[dict]) -> dict:
    """
    Reconstruct collinear horizontal and vertical AXIS_DIM chains without deduplication.
    Unit-adaptive (supports both millimeter architectural/structural DWGs and meter civil/site DWGs).
    """
    unit_to_mm, raw_unit = _detect_unit_to_mm(axis_dims, frames)
    h_items = []
    v_items = []
    for d in axis_dims:
        bb = d.get("bb")
        if not _bbox_valid(bb):
            continue
        nb = _bbox_norm(bb)
        w = (nb[2] - nb[0]) * unit_to_mm
        h = (nb[3] - nb[1]) * unit_to_mm
        xc = 0.5 * (nb[0] + nb[2]) * unit_to_mm
        yc = 0.5 * (nb[1] + nb[3]) * unit_to_mm
        nb_mm = [nb[0] * unit_to_mm, nb[1] * unit_to_mm, nb[2] * unit_to_mm, nb[3] * unit_to_mm]
        val = d.get("nt") if (isinstance(d.get("nt"), (int, float)) and d["nt"] > 0) else d.get("am")
        if not isinstance(val, (int, float)) or val <= 0:
            continue
        val_mm = round(float(val) * unit_to_mm, 1)
        fi = _assign_frame(0.5 * (nb[0] + nb[2]), 0.5 * (nb[1] + nb[3]), frames)
        rec = {
            "handle": d.get("h", ""),
            "frame_index": fi,
            "val": val_mm,
            "val_int": int(round(val_mm)),
            "disp": d.get("dt", ""),
            "xc": xc,
            "yc": yc,
            "bbox": nb_mm,
            "span_geom": w if w >= h else h,
        }
        if w >= h:
            h_items.append(rec)
        else:
            v_items.append(rec)

    def _frame_tol_mm(frame_idx: int | None) -> float:
        for fr in frames:
            if fr.get("index") == frame_idx and fr.get("bbox_num"):
                bb = fr["bbox_num"]
                span_mm = max(bb[2] - bb[0], bb[3] - bb[1]) * unit_to_mm
                return max(500.0, min(5000.0, span_mm * 0.015))
        return 1200.0

    def build_chains(items: list[dict], direction: str) -> list[dict]:
        if not items:
            return []
        perp_key = "yc" if direction == "horizontal" else "xc"
        para_key = "xc" if direction == "horizontal" else "yc"
        items_sorted = sorted(items, key=lambda it: (it["frame_index"] or 0, it[perp_key], it[para_key]))
        clusters = []
        for it in items_sorted:
            tol = _frame_tol_mm(it["frame_index"])
            placed = False
            for cl in clusters:
                if cl["frame_index"] == it["frame_index"] and abs(cl["anchor"] - it[perp_key]) <= tol:
                    cl["items"].append(it)
                    placed = True
                    break
            if not placed:
                clusters.append({"frame_index": it["frame_index"], "anchor": it[perp_key], "items": [it]})

        chains = []
        seen_sigs = set()
        for cl in clusters:
            seq = sorted(cl["items"], key=lambda it: it[para_key])
            max_val = max(it["val"] for it in seq)
            total_items = [it for it in seq if len(seq) >= 3 and it["val"] >= max_val * 0.99 and sum(x["val"] for x in seq if x is not it) >= max_val * 0.85]
            bay_items = [it for it in seq if it not in total_items] if total_items else seq
            gap_limit = max(8000.0, _frame_tol_mm(cl["frame_index"]) * 12.0)
            sub_groups = []
            if bay_items:
                cur = [bay_items[0]]
                for it in bay_items[1:]:
                    gap = (it["bbox"][0] - cur[-1]["bbox"][2]) if direction == "horizontal" else (it["bbox"][1] - cur[-1]["bbox"][3])
                    if gap > gap_limit:
                        sub_groups.append(cur)
                        cur = [it]
                    else:
                        cur.append(it)
                sub_groups.append(cur)

            for sg in sub_groups:
                vals = [it["val_int"] for it in sg]
                s_val = sum(vals)
                if len(vals) == 1 and vals[0] < 5000:
                    continue
                matched_total = None
                if total_items:
                    matched_total = total_items[0]["val_int"]
                else:
                    close_tol = max(20.0, s_val * 0.002)
                    for cand in items_sorted:
                        if cand["frame_index"] == cl["frame_index"] and abs(cand["val_int"] - s_val) <= close_tol and len(vals) >= 2:
                            matched_total = cand["val_int"]
                            break
                sig = (direction, cl["frame_index"], tuple(vals), matched_total)
                if sig in seen_sigs:
                    continue
                seen_sigs.add(sig)
                closure_tol = max(20.0, (matched_total or s_val) * 0.002)
                closure_ok = matched_total is not None and abs(s_val - matched_total) <= closure_tol
                chains.append({
                    "direction": direction,
                    "frame_index": cl["frame_index"],
                    "span_count": len(vals),
                    "spans_mm": vals,
                    "sum_mm": s_val,
                    "overall_dim_mm": matched_total,
                    "closure_ok": closure_ok,
                    "is_uniform_or_primary": (len(vals) >= 2 and s_val >= 10000),
                })

        chains.sort(key=lambda c: (-(1 if c["closure_ok"] else 0), -c["sum_mm"], -c["span_count"], c["frame_index"] or 0))
        return chains

    h_chains = build_chains(h_items, "horizontal")
    v_chains = build_chains(v_items, "vertical")
    h_totals = sorted({it["val_int"] for it in h_items if it["val_int"] >= 10000}, reverse=True)
    v_totals = sorted({it["val_int"] for it in v_items if it["val_int"] >= 10000}, reverse=True)

    return {
        "detected_raw_unit": raw_unit,
        "unit_to_mm": unit_to_mm,
        "axis_dim_count": len(axis_dims),
        "horizontal_totals_mm": h_totals[:10],
        "vertical_totals_mm": v_totals[:10],
        "horizontal_chains": h_chains[:16],
        "vertical_chains": v_chains[:16],
    }


def _analyze_spatial_orientation(texts: list[dict], north_layers: list[dict], drawing_bbox) -> dict:
    """
    Detect whether drawing uses Gauss-Kruger geodetic coordinates (X=East m, Y=North m)
    or has an explicit north arrow. Emit relative cardinal positions when verified;
    emit a strict prohibition warning when unverified.
    """
    xs = [t["x"] for t in texts if isinstance(t.get("x"), (int, float))]
    ys = [t["y"] for t in texts if isinstance(t.get("y"), (int, float))]
    is_geodetic = False
    if xs and ys:
        xmin, xmax = min(xs), max(xs)
        ymin, ymax = min(ys), max(ys)
        # Gauss-Kruger / UTM projected meters in China: E ~ 100k..900k (or 38xxxxxx..45xxxxxx), N ~ 1.5M..6.0M
        east_ok = (100000.0 <= xmin <= 900000.0 and 100000.0 <= xmax <= 900000.0) or (10000000.0 <= xmin <= 50000000.0)
        north_ok = (1500000.0 <= ymin <= 6000000.0 and 1500000.0 <= ymax <= 6000000.0)
        span_x = xmax - xmin
        span_y = ymax - ymin
        if east_ok and north_ok and 10.0 <= max(span_x, span_y) <= 20000.0:
            is_geodetic = True

    has_north_arrow = bool(north_layers)
    if is_geodetic:
        # Collect meaningful facility/location labels with (E, N) coordinates
        skip_re = re.compile(r"^(?:K\d+\+|BP|ZY|QZ|YZ|EP|JD\d+|R[-∞\d]|1:\d|\d+(?:\.\d+)?%?$|AutoCAD|审\s*定|核\s*定|审\s*查|校\s*核|设\s*计|制\s*图|日\s*期|图\s*号|施工图|施\s*工\s*阶\s*段)", re.I)
        facs = []
        seen = set()
        for t in texts:
            s = clean_cad_text(t.get("t", ""))
            if not s or len(s) < 2 or len(s) > 40 or skip_re.match(s):
                continue
            if not isinstance(t.get("x"), (int, float)) or not isinstance(t.get("y"), (int, float)):
                continue
            key = (s, round(t["x"], 1), round(t["y"], 1))
            if key in seen:
                continue
            seen.add(key)
            facs.append({"label": s.replace("\n", " "), "E_x": round(t["x"], 1), "N_y": round(t["y"], 1), "layer": t.get("l", "")})
        # Order North-to-South then West-to-East
        facs.sort(key=lambda f: (-f["N_y"], f["E_x"]))
        return {
            "orientation_verified": True,
            "coord_system": "geodetic_EN_meters",
            "north_arrow_found": has_north_arrow,
            "note": "本图采用大地测量投影坐标（X=东坐标m，Y=北坐标m；Y越大越偏北，X越大越偏东）。编写周边环境与空间关系时必须严格按下列坐标排序，严禁倒置东西南北！",
            "facilities_N_to_S": facs[:100],
        }

    if has_north_arrow:
        return {
            "orientation_verified": True,
            "coord_system": "local_with_north_arrow",
            "north_arrow_found": True,
            "north_markers": north_layers[:10],
            "note": "本图检出指北针标记，请结合指北针朝向与各标签坐标核定方位。",
        }

    return {
        "orientation_verified": False,
        "coord_system": "local_no_north_arrow",
        "north_arrow_found": False,
        "warning": (
            "[空间方位门禁] 本图为局部施工绘图坐标且未检出指北针："
            "严禁凭猜测编写“东侧/西侧/南侧/北侧”！空间关系一律按轴线方向（如1轴侧/13轴侧、A轴侧/H轴侧）或引用带大地坐标的总平面图描述。"
        ),
    }


def extract_cad_full(dwg_path: pathlib.Path, out_txt: pathlib.Path | None = None, out_json: pathlib.Path | None = None, max_chars: int = 1000000) -> dict:
    cli = find_maiyulao_cad()
    if not cli:
        return {"status": "cad_cli_missing", "read_mode": "cad_error", "chars": 0, "needs_vlm": False}

    try:
        ins, ev = _extract_raw_from_cad(cli, dwg_path)
    except Exception as exc:
        return {"status": "error", "read_mode": "cad_error", "error": str(exc)[:300], "chars": 0, "needs_vlm": False}

    # Build frame index
    raw_frames = ins.get("frames") or {}
    raw_frame_list = raw_frames.get("frames", []) if isinstance(raw_frames, dict) else (raw_frames if isinstance(raw_frames, list) else [])
    frames = []
    for fi, fr in enumerate(raw_frame_list, 1):
        if not isinstance(fr, dict):
            continue
        bb = fr.get("bbox")
        bb_n = _bbox_norm(bb) if _bbox_valid(bb) else None
        ftitle = clean_cad_text(str(fr.get("drawing_title") or fr.get("title") or fr.get("sheet_name") or fr.get("drawing_no") or ""))
        frames.append({
            "index": int(fr.get("index") or fi),
            "title": ftitle or "图框{}".format(fi),
            "bbox_num": bb_n,
            "bbox": [round(v, 1) for v in bb_n] if bb_n else None,
            "sub_views": [],
            "texts_by_sub_view": {},
            "member_specs": {},
            "elevations": [],
        })
    frame_by_idx = {f["index"]: f for f in frames}

    # Build sub_views list and bind to frames
    sub_views = []
    for sv in (ins.get("sub_views") or []):
        if not isinstance(sv, dict):
            continue
        title = clean_cad_text(str(sv.get("title") or sv.get("name") or ""))
        bb = sv.get("bbox")
        bb_n = _bbox_norm(bb) if _bbox_valid(bb) else None
        fi = None
        if bb_n:
            fi = _assign_frame(0.5 * (bb_n[0] + bb_n[2]), 0.5 * (bb_n[1] + bb_n[3]), frames)
        if title:
            sv_obj = {
                "title": title,
                "frame_index": fi,
                "bbox_num": bb_n,
                "bbox": [round(v, 1) for v in bb_n] if bb_n else None,
            }
            sub_views.append(sv_obj)
            if fi in frame_by_idx and title not in frame_by_idx[fi]["sub_views"]:
                frame_by_idx[fi]["sub_views"].append(title)
                if frame_by_idx[fi]["title"].startswith("图框") and any(k in title for k in ("平面图", "布置图", "立面图", "支撑图", "檩条", "柱脚", "说明", "详图")):
                    frame_by_idx[fi]["title"] = title

    # Assign eval texts to frames & sub_views (preserving coordinate provenance!)
    ev_texts = ev.get("texts") or []
    unassigned_texts = []
    global_member_counter = collections.Counter()
    global_elevs = set()

    for t in ev_texts:
        txt = clean_cad_text(t.get("t", ""))
        if not txt:
            continue
        x, y = t.get("x"), t.get("y")
        fi = _assign_frame(x, y, frames) if (isinstance(x, (int, float)) and isinstance(y, (int, float))) else None
        sv_title = _assign_sub_view(x, y, sub_views, fi) if (isinstance(x, (int, float)) and isinstance(y, (int, float))) else None

        # Count member spec occurrences (Counter, never deduplicate away counts!)
        for mm in STD_MEMBER_RE.findall(txt):
            global_member_counter[mm.replace(" ", "")] += 1
            if fi in frame_by_idx:
                frame_by_idx[fi]["member_specs"][mm.replace(" ", "")] = frame_by_idx[fi]["member_specs"].get(mm.replace(" ", ""), 0) + 1
        for pm in PROFILE_SPEC_RE.findall(txt):
            global_member_counter[pm.replace(" ", "")] += 1

        if ELEV_TEXT_RE.match(txt) and len(txt) <= 32:
            global_elevs.add(txt)
            if fi in frame_by_idx and txt not in frame_by_idx[fi]["elevations"]:
                frame_by_idx[fi]["elevations"].append(txt)

        # Skip huge design notes paragraphs from per-subview label lists (they are in design_notes)
        if len(txt) > 90:
            continue
        if fi in frame_by_idx:
            bucket_key = sv_title or "__frame_root__"
            bucket = frame_by_idx[fi]["texts_by_sub_view"].setdefault(bucket_key, [])
            if len(bucket) < 120:
                bucket.append(txt)
        else:
            if len(unassigned_texts) < 150:
                unassigned_texts.append(txt)

    # Also capture callout_clusters from inspect with frame/sub_view attribution (preserves multi-line callouts like "趾部区（A区范围） 主管")
    callout_by_sv = []
    for cc in (ins.get("callout_clusters") or [])[:120]:
        if not isinstance(cc, dict):
            continue
        ctxt = clean_cad_text(str(cc.get("text") or " ".join(cc.get("lines") or [])))
        bb = cc.get("bbox")
        if not ctxt or not _bbox_valid(bb):
            continue
        nb = _bbox_norm(bb)
        xc, yc = 0.5 * (nb[0] + nb[2]), 0.5 * (nb[1] + nb[3])
        fi = _assign_frame(xc, yc, frames)
        svt = _assign_sub_view(xc, yc, sub_views, fi)
        callout_by_sv.append({
            "frame_index": fi,
            "sub_view": svt or "(图框根级)",
            "text": ctxt.replace("\n", " "),
        })

    # Axis chains & overridden dims
    ev_dims = ev.get("dims") or []
    axis_dims = [d for d in ev_dims if "AXIS" in (d.get("l") or "").upper()]
    axis_summary = _cluster_axis_chains(axis_dims, frames)
    overridden = []
    for d in ev_dims:
        if d.get("ov") and abs(float(d.get("md") or 0.0)) > 1.0:
            overridden.append({
                "handle": d.get("h", ""),
                "layer": d.get("l", ""),
                "display_text": d.get("dt", ""),
                "actual_measurement": round(float(d.get("am") or 0.0), 2),
                "mismatch_delta": round(float(d.get("md") or 0.0), 2),
            })

    # Spatial orientation check
    spatial = _analyze_spatial_orientation(ev_texts, ev.get("north_layers") or [], ev.get("bbox"))

    # Title block vs AXIS_DIM mismatch check
    tb = ins.get("title_block") or {}
    tb_blob = " ".join(str(x) for x in (tb.get("raw_rows") or [])) + " " + " ".join(
        t.get("t", "") for t in ev_texts[:300] if re.search(r"\d+\s*[米mM]\s*[*×xX]\s*\d+", t.get("t", ""))
    )
    title_mismatch_alerts = []
    m_title_sz = re.search(r"(\d{2,3}(?:\.\d+)?)\s*[米mM]\s*[*×xX]\s*(\d{2,3}(?:\.\d+)?)\s*[米mM]?", tb_blob)
    if m_title_sz and axis_summary["horizontal_totals_mm"]:
        t_len_m = float(m_title_sz.group(1))
        t_wid_m = float(m_title_sz.group(2))
        ax_len_m = round(axis_summary["horizontal_totals_mm"][0] / 1000.0, 3)
        if abs(t_len_m - ax_len_m) >= 5.0:
            title_mismatch_alerts.append(
                "图名/标题栏旧尺寸为 {}m×{}m，但图内 AXIS_DIM 实标水平总长为 {}mm（{}m），存在显著换版差异！必须以 AXIS_DIM 实标为准并列入第2.4节排雷表。".format(
                    t_len_m, t_wid_m, axis_summary["horizontal_totals_mm"][0], ax_len_m
                )
            )

    # Design notes & grid tables
    notes_clean = []
    seen_notes = set()
    for n in (ins.get("design_notes") or []):
        nt = clean_cad_text(n.get("text") or "\n".join(n.get("lines", [])))
        if nt and nt not in seen_notes:
            seen_notes.add(nt)
            notes_clean.append(nt)

    gtables_raw = ins.get("grid_tables") or ins.get("tables") or []
    tables_clean = []
    grid_callouts_clean = []
    title_block_extra_rows = []
    table_titles = []
    seen_tsig = set()
    for gt in gtables_raw:
        if not isinstance(gt, dict):
            continue
        rows = gt.get("rows") or []
        if not rows and gt.get("cells"):
            # Reconstruct rows from cells (r0/c0)
            rmap = collections.defaultdict(list)
            for c in gt["cells"]:
                rmap[int(c.get("r0", 0))].append((int(c.get("c0", 0)), clean_cad_text(str(c.get("text") or ""))))
            for rk in sorted(rmap.keys()):
                rows.append(" | ".join(v for _, v in sorted(rmap[rk]) if v))
        cleaned_rows = []
        for r in rows:
            rs = clean_cad_text(r if isinstance(r, str) else " | ".join(str(x) for x in r))
            rs = re.sub(r"(\s*\|\s*){2,}", " | ", rs).strip(" |")
            if rs:
                cleaned_rows.append(rs)
        if not cleaned_rows:
            continue
        sig = "\n".join(cleaned_rows[:6])
        if sig in seen_tsig:
            continue
        seen_tsig.add(sig)
        t_title = clean_cad_text(str(gt.get("title") or cleaned_rows[0][:40]))
        is_tbl, kind = _is_genuine_data_table(cleaned_rows)
        if is_tbl:
            table_titles.append(t_title)
            tables_clean.append({"title": t_title, "rows": cleaned_rows})
        elif kind == "title_block_meta":
            title_block_extra_rows.extend(cleaned_rows)
        else:
            grid_callouts_clean.append({"title": t_title, "rows": cleaned_rows})

    # Strip internal bbox_num from serialized JSON
    frames_out = []
    for f in frames:
        f_copy = {k: v for k, v in f.items() if k != "bbox_num"}
        frames_out.append(f_copy)

    is_stroked_sparse_cad = bool(
        len(ev_texts) < 10 and len(ev_dims) == 0 and len(notes_clean) == 0 and len(tables_clean) == 0
    )

    tb_merged = list(tb.get("raw_rows") or [])
    for extra_r in title_block_extra_rows:
        if extra_r not in tb_merged:
            tb_merged.append(extra_r)

    structured = {
        "file": dwg_path.name,
        "path": str(dwg_path),
        "cad_engine": os.path.basename(cli),
        "eval_ok": bool(ev.get("ok")),
        "text_total": int(ev.get("text_total", len(ev_texts))),
        "dim_total": int(ev.get("dim_total", len(ev_dims))),
        "is_stroked_sparse_cad": is_stroked_sparse_cad,
        "title_block": tb_merged,
        "title_mismatch_alerts": title_mismatch_alerts,
        "spatial_orientation": spatial,
        "axis_summary": axis_summary,
        "elevations": sorted(global_elevs),
        "member_spec_counts": dict(global_member_counter.most_common(60)),
        "design_notes": notes_clean,
        "tables": tables_clean,
        "grid_callouts_count": len(grid_callouts_clean),
        "grid_callouts": grid_callouts_clean,
        "frames": frames_out,
        "callout_sub_view_bindings": callout_by_sv,
        "overridden_dims_count": len(overridden),
        "overridden_dims_sample": overridden[:25],
    }

    if out_json:
        out_json.parent.mkdir(parents=True, exist_ok=True)
        out_json.write_text(json.dumps(structured, ensure_ascii=False, indent=2), encoding="utf-8")

    # Build dense, LLM-ready Markdown projection
    parts = ["[最高权威：CAD施工蓝图分图框原生矢量解析] 文件：{}（绝对路径：{}）".format(dwg_path.name, dwg_path)]

    if title_mismatch_alerts:
        parts.append("\n[标题栏与轴网实标差异告警]")
        for al in title_mismatch_alerts:
            parts.append("  - " + al)

    parts.append("\n[空间坐标体系与方位核验结论]")
    if spatial["orientation_verified"]:
        parts.append("  - orientation_verified=true ({})".format(spatial["coord_system"]))
        if spatial.get("note"):
            parts.append("  - " + spatial["note"])
        if spatial.get("facilities_N_to_S"):
            parts.append("  - 按大地北坐标(Y)由北向南、东坐标(X)由西向东排列的图面设施：")
            for fac in spatial["facilities_N_to_S"][:60]:
                parts.append("    * {} (E/X={}m, N/Y={}m)".format(fac["label"], fac["E_x"], fac["N_y"]))
    else:
        parts.append("  - orientation_verified=false ({})".format(spatial["coord_system"]))
        parts.append("  - " + spatial.get("warning", ""))

    parts.append("\n[AXIS_DIM 完整轴网分跨链（严禁去重，保留全部重复跨距与闭合核验）]")
    parts.append("  - 轴网总水平标注(>=10m): {}".format(axis_summary["horizontal_totals_mm"]))
    parts.append("  - 轴网总竖向标注(>=10m): {}".format(axis_summary["vertical_totals_mm"]))
    for ch in axis_summary["horizontal_chains"][:8]:
        parts.append("  - 水平链[图框{}] {}跨 spans_mm={} sum={}mm overall={}mm closure_ok={}".format(
            ch["frame_index"], ch["span_count"], ch["spans_mm"], ch["sum_mm"], ch["overall_dim_mm"], ch["closure_ok"]
        ))
    for ch in axis_summary["vertical_chains"][:8]:
        parts.append("  - 竖向链[图框{}] {}跨 spans_mm={} sum={}mm overall={}mm closure_ok={}".format(
            ch["frame_index"], ch["span_count"], ch["spans_mm"], ch["sum_mm"], ch["overall_dim_mm"], ch["closure_ok"]
        ))

    if tb_merged:
        parts.append("\n[图签摘要]")
        for r in tb_merged[:30]:
            parts.append("  " + clean_cad_text(str(r)))

    if global_elevs:
        parts.append("\n[图面标高与坡度/门洞标注]")
        parts.append("  " + " ； ".join(sorted(global_elevs)))

    if global_member_counter:
        parts.append("\n[图面构件编号与规格出现频次（按图框统计，供与主材表核对，最终柱根数须结合布置图核定）]")
        parts.append("  " + " ； ".join("{} ×{}".format(k, v) for k, v in global_member_counter.most_common()))

    if notes_clean:
        parts.append("\n[图纸设计说明与技术附注]")
        for nt in notes_clean:
            parts.append(nt)

    if tables_clean:
        parts.append("\n[图纸内嵌参数表与工程量表（共 {} 张）]".format(len(tables_clean)))
        for idx_t, tc in enumerate(tables_clean, 1):
            parts.append("\n--- CAD表格 {} {} ---".format(idx_t, tc["title"]))
            parts.extend(tc["rows"])

    if grid_callouts_clean:
        parts.append("\n[图面格线标注块（非数据表，共 {} 处，保留高程尺/剖面号/局部框注零丢失）]".format(len(grid_callouts_clean)))
        for gc in grid_callouts_clean:
            parts.append("  * [{}] {}".format(gc["title"][:40], " / ".join(gc["rows"][:25])))

    if frames_out:
        parts.append("\n[子图框与详图子视图文字归属（共 {} 幅图框，禁止跨子图张冠李戴！）]".format(len(frames_out)))
        for fr in frames_out:
            parts.append("\n### 图框{}：{} {}".format(fr["index"], fr["title"], "[bbox={}]".format(fr["bbox"]) if fr.get("bbox") else ""))
            if fr["sub_views"]:
                parts.append("  包含子视图：" + " / ".join(fr["sub_views"]))
            if fr["member_specs"]:
                spec_s = " ； ".join("{}×{}".format(k, v) for k, v in sorted(fr["member_specs"].items(), key=lambda x: -x[1]))
                parts.append("  本图框构件标注频次：" + spec_s)
            if fr["elevations"]:
                parts.append("  本图框标高/坡度：" + " ； ".join(fr["elevations"]))
            for sv_k, txts in fr["texts_by_sub_view"].items():
                if not txts:
                    continue
                uniq_ordered = []
                seen_u = set()
                for x in txts:
                    if x not in seen_u:
                        seen_u.add(x)
                        uniq_ordered.append(x)
                label_head = "图框根级文字" if sv_k == "__frame_root__" else "子视图《{}》".format(sv_k)
                parts.append("  - {}: {}".format(label_head, " ； ".join(uniq_ordered)))

    if callout_by_sv:
        parts.append("\n[引注簇与所属子视图强制绑定清单（严防将局部焊缝详图术语误当土建边坡！）]")
        for cb in callout_by_sv[:45]:
            parts.append("  - [图框{} > 《{}》] {}".format(cb["frame_index"], cb["sub_view"], cb["text"][:100]))

    if overridden:
        parts.append("\n[篡改/覆盖尺寸告警（共 {} 处）]".format(len(overridden)))
        for ov in overridden[:15]:
            parts.append("  - handle={} layer={} 显示={} 实测={} 差={}".format(
                ov["handle"], ov["layer"], ov["display_text"], ov["actual_measurement"], ov["mismatch_delta"]
            ))

    text = "\n".join(parts)
    if out_txt:
        out_txt.parent.mkdir(parents=True, exist_ok=True)
        out_txt.write_text(text[:max_chars], encoding="utf-8")

    return {
        "status": "ok",
        "read_mode": "maiyulao_cad_vector",
        "engine": os.path.basename(cli),
        "chars": len(text),
        "truncated": len(text) > max_chars,
        "needs_vlm": False,
        "extracted": str(out_txt) if out_txt else "",
        "cad_frames_json": str(out_json) if out_json else "",
        "frames_count": len(frames_out),
        "notes_count": len(notes_clean),
        "tables_count": len(tables_clean),
        "grid_callouts_count": len(grid_callouts_clean),
        "table_titles": table_titles,
        "text_total": int(ev.get("text_total", len(ev_texts))),
        "dim_total": int(ev.get("dim_total", len(ev_dims))),
        "is_stroked_sparse_cad": is_stroked_sparse_cad,
        "orientation_verified": spatial["orientation_verified"],
        "axis_horizontal_totals_mm": axis_summary["horizontal_totals_mm"],
        "axis_vertical_totals_mm": axis_summary["vertical_totals_mm"],
        "frames": [{"index": f["index"], "title": f["title"], "bbox": str(f.get("bbox") or "")} for f in frames_out],
    }


def main() -> None:
    ap = argparse.ArgumentParser(description="CAD (.dwg/.dxf) 分图框、完整轴网分跨链与空间方位核验提取器")
    ap.add_argument("--dwg", required=True, help=".dwg / .dxf 文件路径")
    ap.add_argument("--out-json", required=True, help="输出结构化 JSON 路径")
    ap.add_argument("--out-md", default="", help="可选：输出 Markdown 摘要路径")
    args = ap.parse_args()

    dwg_p = pathlib.Path(args.dwg).resolve()
    out_j = pathlib.Path(args.out_json).resolve()
    out_m = pathlib.Path(args.out_md).resolve() if args.out_md else out_j.with_suffix(".md")
    res = extract_cad_full(dwg_p, out_txt=out_m, out_json=out_j)
    print(json.dumps(res, ensure_ascii=False, indent=2))
    if res.get("status") != "ok":
        sys.exit(1)


if __name__ == "__main__":
    main()
