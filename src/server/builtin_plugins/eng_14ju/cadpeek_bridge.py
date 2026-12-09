#!/usr/bin/env python3
"""Thin bridge invoking external `cadpeek_postprocessor.py` + `cadpeek-rs`."""
from __future__ import annotations

import argparse
import importlib.util
import json
import sys
import time
from pathlib import Path
from typing import Any


def load_postprocessor(path: Path):
    spec = importlib.util.spec_from_file_location("cadpeek_postprocessor", str(path))
    if spec is None or spec.loader is None:
        raise RuntimeError(f"unable to load cadpeek_postprocessor from {path}")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def summarize_drawing(item: dict[str, Any]) -> dict[str, Any]:
    if "error" in item and "title_block" not in item:
        return item
    full_text = item.get("full_text") or ""
    preview = full_text[:4000]
    return {
        "file": item.get("file"),
        "filename": item.get("filename"),
        "elapsed_s": item.get("elapsed_s"),
        "bbox": item.get("bbox"),
        "layouts": item.get("layouts"),
        "active_layout": item.get("active_layout"),
        "has_3d": item.get("has_3d"),
        "entity_types": item.get("entity_types"),
        "title_block": item.get("title_block"),
        "design_notes": item.get("design_notes"),
        "diagram_callouts": item.get("diagram_callouts"),
        "tables": item.get("tables"),
        "native_tables_count": len(item.get("native_tables") or []),
        "grid_tables_count": len(item.get("grid_tables") or []),
        "has_ole2frame": item.get("has_ole2frame"),
        "ole2frame_count": item.get("ole2frame_count"),
        "ole_vlm_fallback": item.get("ole_vlm_fallback"),
        "dims": item.get("dims"),
        "texts_count": len(item.get("texts") or []),
        "text_rows_count": len(item.get("text_rows") or []),
        "full_text_chars": len(full_text),
        "full_text_preview": preview,
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="Bridge for cadpeek-rs + cadpeek_postprocessor.py")
    ap.add_argument("--target", required=True)
    ap.add_argument("--cadpeek-bin", required=True)
    ap.add_argument("--postprocessor", required=True)
    ap.add_argument("--out-json", default=None)
    ap.add_argument("--work-dir", required=True)
    ap.add_argument("--workers", type=int, default=4)
    ap.add_argument("--timeout", type=int, default=60)
    ap.add_argument("--ole-vlm", action="store_true")
    ap.add_argument("--pdf-dir", action="append", default=[])
    ap.add_argument("--vlm-model", default="deepseek-v4.1-flash")
    args = ap.parse_args()

    target = Path(args.target)
    if not target.exists():
        print(json.dumps({"ok": False, "error": f"CAD target does not exist: {target}"}, ensure_ascii=False))
        return 2

    mod = load_postprocessor(Path(args.postprocessor))
    pdf_dirs = [Path(p) for p in args.pdf_dir]
    work_dir = Path(args.work_dir)
    work_dir.mkdir(parents=True, exist_ok=True)

    t0 = time.perf_counter()
    if target.is_file():
        raw_res = mod.inspect_and_postprocess(
            target,
            cadpeek_bin=args.cadpeek_bin,
            enable_ole_vlm=args.ole_vlm,
            pdf_search_dirs=pdf_dirs,
            vlm_model=args.vlm_model,
            work_dir=work_dir,
            timeout=args.timeout,
        )
        single = summarize_drawing(raw_res)
        elapsed_s = single.get("elapsed_s")
        if elapsed_s is None:
            elapsed_s = round(time.perf_counter() - t0, 3)
        is_ok = "error" not in raw_res
        # Unified response contract: always expose ok, mode, count, drawings[],
        # while retaining `drawing` and flat top-level compatibility fields for single-file callers.
        summary = {
            **single,
            "ok": is_ok,
            "mode": "file",
            "count": 1,
            "elapsed_s": elapsed_s,
            "drawing": single,
            "drawings": [single],
        }
    else:
        files = sorted(
            [p for p in target.rglob("*") if p.is_file() and p.suffix.lower() in (".dwg", ".dxf")]
        )
        items = mod.batch_inspect_and_postprocess(
            files,
            workers=args.workers,
            cadpeek_bin=args.cadpeek_bin,
            enable_ole_vlm=args.ole_vlm,
            pdf_search_dirs=pdf_dirs,
            vlm_model=args.vlm_model,
            work_dir=work_dir,
        )
        summarized = [summarize_drawing(item) for item in items]
        raw_res = {
            "count": len(items),
            "elapsed_s": round(time.perf_counter() - t0, 3),
            "drawings": items,
        }
        summary = {
            "ok": True,
            "mode": "directory",
            "count": len(summarized),
            "elapsed_s": raw_res["elapsed_s"],
            "error_count": sum(1 for item in items if "error" in item),
            "drawings": summarized,
        }
        if len(summarized) == 1:
            summary["drawing"] = summarized[0]

    if args.out_json:
        out_path = Path(args.out_json)
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(json.dumps(raw_res, ensure_ascii=False, indent=2), encoding="utf-8")
        summary["out_json"] = str(out_path)

    print(json.dumps(summary, ensure_ascii=False))
    return 0 if summary.get("ok") else 1


if __name__ == "__main__":
    sys.exit(main())
