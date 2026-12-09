#!/usr/bin/env python3
"""Unit tests for eng_14ju Python bridges:
1. scan_blueprint_parser.py: native_text pages skip tiling & OCR/VLM (0 OCR calls, millisecond return),
   while scanned_or_vector pages or force_ocr=True invoke OCR/VLM.
2. cadpeek_bridge.py: unified {ok, mode, count, drawings} output for both single file & directory.
"""
from __future__ import annotations

import importlib.util
import json
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

ENG_14JU_DIR = Path(__file__).resolve().parents[1] / "src" / "server" / "builtin_plugins" / "eng_14ju"


def _load_module(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, str(path))
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


sbp = _load_module("scan_blueprint_parser_test_mod", ENG_14JU_DIR / "scan_blueprint_parser.py")


class TestScanBlueprintNativeTextFastPath(unittest.TestCase):
    def test_native_text_page_skips_ocr_and_returns_in_milliseconds(self):
        work_dir = Path(tempfile.mkdtemp(prefix="qa_sbp_native_"))
        fake_pdf = work_dir / "native_drawing.pdf"
        fake_pdf.write_bytes(b"%PDF-1.4\n%%EOF\n")

        native_text = (
            "图名：尾水主洞开挖支护布置图\n"
            "图号：202E63-04-06-04R\n"
            "施工详图 水工部分 比例 1:200\n"
            "城门洞型 断面尺寸 11.6m×11.6m 断面积 108.6m² 全长 420m 高程 EL320.0~EL308.4\n"
            "1、Ⅲ类围岩采用系统砂浆锚杆Φ25 L=4.5m @1.5×1.5m，挂网喷C25混凝土厚15cm。\n"
            "2、所有施工必须严格遵守DL/T 5099-2026与DL/T 5407-2019强制性条文要求。\n"
        )
        density_info = sbp.PageDensityInfo(
            page=1,
            width_pt=595.0,
            height_pt=842.0,
            rotation=0,
            visual_width_pt=595.0,
            visual_height_pt=842.0,
            text_chars=len("".join(native_text.split())),
            char_density_per_10k_pt2=3.2,
            classification="native_text",
        )

        with (
            mock.patch.object(sbp, "inspect_pdf_pages", return_value=[density_info]),
            mock.patch.object(sbp, "extract_native_page_text", return_value=native_text),
            mock.patch.object(sbp, "render_blueprint_crops") as m_render,
            mock.patch.object(sbp, "extract_blueprint_json") as m_vlm,
            mock.patch.object(sbp, "extract_blueprint_via_paddle_ocr") as m_ocr,
        ):
            t0 = time.perf_counter()
            res = sbp.parse_pdf_blueprint(fake_pdf, work_dir, backend="auto", force_ocr=False)
            elapsed_ms = (time.perf_counter() - t0) * 1000.0

            m_render.assert_not_called()
            m_vlm.assert_not_called()
            m_ocr.assert_not_called()

        self.assertTrue(res["ok"])
        self.assertFalse(res["force_ocr"])
        self.assertEqual(res["native_text_pages_skipped_ocr"], 1)
        self.assertEqual(len(res["processed_pages"]), 1)
        page0 = res["processed_pages"][0]
        self.assertEqual(page0["backend_used"], "native_pdf_text_direct")
        self.assertTrue(page0["skipped_ocr"])
        self.assertEqual(page0["crops"], [])
        self.assertEqual(page0["parsed"]["drawing_no"], "202E63-04-06-04R")
        self.assertEqual(page0["parsed"]["cavern_dimensions"]["width_m"], "11.6")
        self.assertEqual(page0["parsed"]["cavern_dimensions"]["height_m"], "11.6")
        self.assertGreaterEqual(len(page0["parsed"]["technical_notes"]), 2)
        self.assertLess(elapsed_ms, 200.0, f"expected millisecond-level return, got {elapsed_ms:.2f}ms")

    def test_force_ocr_overrides_native_text_fast_path(self):
        work_dir = Path(tempfile.mkdtemp(prefix="qa_sbp_force_"))
        fake_pdf = work_dir / "native_drawing.pdf"
        fake_pdf.write_bytes(b"%PDF-1.4\n%%EOF\n")

        density_info = sbp.PageDensityInfo(
            page=1,
            width_pt=595.0,
            height_pt=842.0,
            rotation=0,
            visual_width_pt=595.0,
            visual_height_pt=842.0,
            text_chars=240,
            char_density_per_10k_pt2=4.8,
            classification="native_text",
        )
        fake_crop = sbp.CropArtifact(
            role="full_thumb",
            path=str(work_dir / "thumb.jpg"),
            width_px=100,
            height_px=100,
            size_bytes=1024,
            bbox_norm=(0.0, 0.0, 1.0, 1.0),
        )
        fake_ocr_out = {
            "backend": "paddleocr_vl_intranet",
            "model": "paddleocr-vl",
            "parsed": sbp.structure_blueprint_from_ocr_text("图号：202E63-99-01\n"),
        }

        with (
            mock.patch.object(sbp, "inspect_pdf_pages", return_value=[density_info]),
            mock.patch.object(sbp, "render_blueprint_crops", return_value=[fake_crop]) as m_render,
            mock.patch.object(sbp, "extract_blueprint_via_paddle_ocr", return_value=fake_ocr_out) as m_ocr,
        ):
            res = sbp.parse_pdf_blueprint(fake_pdf, work_dir, backend="ocr", force_ocr=True)
            m_render.assert_called_once()
            m_ocr.assert_called_once()

        self.assertTrue(res["force_ocr"])
        self.assertEqual(res["native_text_pages_skipped_ocr"], 0)
        page0 = res["processed_pages"][0]
        self.assertEqual(page0["backend_used"], "paddleocr_vl_intranet")
        self.assertFalse(page0["skipped_ocr"])

    def test_mixed_pdf_skips_native_page_and_ocrs_scanned_page(self):
        work_dir = Path(tempfile.mkdtemp(prefix="qa_sbp_mixed_"))
        fake_pdf = work_dir / "mixed.pdf"
        fake_pdf.write_bytes(b"%PDF-1.4\n%%EOF\n")

        p1 = sbp.PageDensityInfo(1, 595.0, 842.0, 0, 595.0, 842.0, 180, 3.6, "native_text")
        p2 = sbp.PageDensityInfo(2, 1191.0, 842.0, 0, 1191.0, 842.0, 0, 0.0, "scanned_or_vector")
        fake_crop = sbp.CropArtifact("full_thumb", str(work_dir / "p2.jpg"), 100, 100, 1024, (0.0, 0.0, 1.0, 1.0))
        fake_ocr_out = {
            "backend": "paddleocr_vl_intranet",
            "model": "paddleocr-vl",
            "parsed": sbp.structure_blueprint_from_ocr_text("图名：竖井支护断面图\n图号：202E63-05-02\n"),
        }

        with (
            mock.patch.object(sbp, "inspect_pdf_pages", return_value=[p1, p2]),
            mock.patch.object(sbp, "extract_native_page_text", return_value="图名：设计总说明图\n1、严格执行规范要求。"),
            mock.patch.object(sbp, "render_blueprint_crops", return_value=[fake_crop]) as m_render,
            mock.patch.object(sbp, "extract_blueprint_via_paddle_ocr", return_value=fake_ocr_out) as m_ocr,
        ):
            res = sbp.parse_pdf_blueprint(fake_pdf, work_dir, backend="ocr", force_ocr=False)
            m_render.assert_called_once()
            m_ocr.assert_called_once()

        self.assertEqual(res["native_text_pages_skipped_ocr"], 1)
        self.assertEqual(len(res["processed_pages"]), 2)
        self.assertEqual(res["processed_pages"][0]["backend_used"], "native_pdf_text_direct")
        self.assertTrue(res["processed_pages"][0]["skipped_ocr"])
        self.assertEqual(res["processed_pages"][1]["backend_used"], "paddleocr_vl_intranet")
        self.assertFalse(res["processed_pages"][1]["skipped_ocr"])

    def test_density_threshold_requires_both_chars_and_density(self):
        fake_info = subprocess.CompletedProcess(
            args=["pdfinfo"],
            returncode=0,
            stdout="Pages:          2\nPage    1 size: 2384 x 1684 pts\nPage    2 size: 595 x 842 pts\n",
            stderr="",
        )
        # Page 1: huge A0 sheet with 90 chars -> density = 90 / 401.46 = 0.22 < 1.5 -> low_text_mixed
        # Page 2: A4 sheet with 120 chars -> density = 120 / 50.10 = 2.40 >= 1.5 -> native_text
        p1_txt = "字" * 90
        p2_txt = "字" * 120

        def fake_run(cmd, timeout=60):
            if cmd[0] == "pdfinfo":
                return fake_info
            page = cmd[2]
            return subprocess.CompletedProcess(cmd, 0, stdout=p1_txt if page == "1" else p2_txt, stderr="")

        with mock.patch.object(sbp, "_run_cmd", side_effect=fake_run):
            infos = sbp.inspect_pdf_pages("dummy.pdf")

        self.assertEqual(infos[0].classification, "low_text_mixed")
        self.assertEqual(infos[1].classification, "native_text")


class TestCadpeekBridgeUnifiedSchema(unittest.TestCase):
    def test_file_and_directory_modes_share_unified_contract(self):
        work_dir = Path(tempfile.mkdtemp(prefix="qa_cad_bridge_"))
        dxf1 = work_dir / "a.dxf"
        dxf2 = work_dir / "b.dxf"
        dxf1.write_text("0\nEOF\n", encoding="utf-8")
        dxf2.write_text("0\nEOF\n", encoding="utf-8")
        mock_pp = work_dir / "mock_pp.py"
        mock_pp.write_text(
            """from pathlib import Path
def _mk(p):
    p = Path(p)
    return {
        "file": str(p),
        "filename": p.name,
        "elapsed_s": 0.01,
        "title_block": {"drawing_name": p.stem},
        "design_notes": [],
        "diagram_callouts": [],
        "tables": [],
        "dims": [],
        "full_text": "hello",
    }
def inspect_and_postprocess(target, **kwargs):
    return _mk(target)
def batch_inspect_and_postprocess(files, **kwargs):
    return [_mk(f) for f in files]
""",
            encoding="utf-8",
        )
        bridge = ENG_14JU_DIR / "cadpeek_bridge.py"

        # Single file mode
        proc_file = subprocess.run(
            [
                sys.executable,
                "-B",
                str(bridge),
                "--target",
                str(dxf1),
                "--cadpeek-bin",
                "/bin/true",
                "--postprocessor",
                str(mock_pp),
                "--work-dir",
                str(work_dir / "w1"),
            ],
            capture_output=True,
            text=True,
            check=True,
        )
        res_file = json.loads(proc_file.stdout)
        self.assertTrue(res_file["ok"])
        self.assertEqual(res_file["mode"], "file")
        self.assertEqual(res_file["count"], 1)
        self.assertEqual(len(res_file["drawings"]), 1)
        self.assertEqual(res_file["drawings"][0]["filename"], "a.dxf")
        self.assertEqual(res_file["drawing"]["filename"], "a.dxf")
        self.assertEqual(res_file["filename"], "a.dxf")
        self.assertEqual(res_file["title_block"]["drawing_name"], "a")

        # Directory mode
        proc_dir = subprocess.run(
            [
                sys.executable,
                "-B",
                str(bridge),
                "--target",
                str(work_dir),
                "--cadpeek-bin",
                "/bin/true",
                "--postprocessor",
                str(mock_pp),
                "--work-dir",
                str(work_dir / "w2"),
            ],
            capture_output=True,
            text=True,
            check=True,
        )
        res_dir = json.loads(proc_dir.stdout)
        self.assertTrue(res_dir["ok"])
        self.assertEqual(res_dir["mode"], "directory")
        self.assertEqual(res_dir["count"], 2)
        self.assertEqual(len(res_dir["drawings"]), 2)
        self.assertEqual([d["filename"] for d in res_dir["drawings"]], ["a.dxf", "b.dxf"])


if __name__ == "__main__":
    unittest.main()
