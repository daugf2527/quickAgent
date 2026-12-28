#!/usr/bin/env python3
"""Dynamic integration and security test suite for bundled_plugins/cad-viewer.

Runs against real `bin/cad-viewer-server` subprocess and real `cadpeek-rs` (with mock fallback test).
Does not delete any files and does not embed any secrets.
"""

from __future__ import annotations

import base64
import hashlib
import http.client
import json
import os
import secrets
import shutil
import socket
import subprocess
import sys
import time
import unittest
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any

PLUGIN_DIR = Path(__file__).resolve().parents[1]
LAUNCHER = PLUGIN_DIR / "bin" / "cad-viewer-server"
SERVER_PY = PLUGIN_DIR / "server.py"
MANIFEST_PATH = PLUGIN_DIR / "plugin.json"
SKILL_PATH = PLUGIN_DIR / "SKILL.md"
PAGE_PATH = PLUGIN_DIR / "page" / "index.html"

SCRATCH_BASE = Path(
    os.environ.get(
        "CAD_VIEWER_TEST_SCRATCH_DIR",
        "/home/sunsun/.gemini/antigravity-cli/brain/e4140027-87e9-42e1-b261-6e9c6e367ca3/scratch/cad-viewer-test-runs",
    )
)

REAL_DWG_SAMPLE = Path("/home/sunsun/work/cadpeek/.cache_public_dwgs/autodesk/architectural_example-imperial.dwg")
REAL_DXF_SAMPLE = Path("/home/sunsun/work/cadpeek/tests/fixtures/torture_master.dxf")


def _free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def _make_minimal_pdf_bytes() -> bytes:
    """Create a valid minimal 1-page PDF binary for testing upload, inline preview & OCR flow."""
    return (
        b"%PDF-1.4\n"
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n"
        b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n"
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>\nendobj\n"
        b"4 0 obj\n<< /Length 44 >>\nstream\nBT /F1 12 Tf 72 720 Td (CAD Blueprint Test) Tj ET\nendstream\nendobj\n"
        b"xref\n0 5\n0000000000 65535 f \n0000000009 00000 n \n0000000058 00000 n \n"
        b"0000000115 00000 n \n0000000196 00000 n \n"
        b"trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n290\n%%EOF\n"
    )


def _build_multipart(field_name: str, filename: str, payload: bytes, content_type: str = "application/octet-stream") -> tuple[str, bytes]:
    boundary = f"----CadViewerBoundary{secrets.token_hex(8)}"
    body = (
        f"--{boundary}\r\n"
        f'Content-Disposition: form-data; name="{field_name}"; filename="{filename}"\r\n'
        f"Content-Type: {content_type}\r\n\r\n"
    ).encode("utf-8") + payload + f"\r\n--{boundary}--\r\n".encode("utf-8")
    return f"multipart/form-data; boundary={boundary}", body


def _http_request(
    port: int,
    method: str,
    path: str,
    body: bytes | None = None,
    headers: dict[str, str] | None = None,
    timeout: float = 60.0,
) -> tuple[int, dict[str, str], bytes]:
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=timeout)
    try:
        conn.request(method, path, body=body, headers=headers or {})
        resp = conn.getresponse()
        raw = resp.read()
        hdrs = {k.lower(): v for k, v in resp.getheaders()}
        return resp.status, hdrs, raw
    finally:
        conn.close()


def _wait_for_health(port: int, timeout_s: float = 10.0) -> dict[str, Any]:
    deadline = time.time() + timeout_s
    last_err: Exception | None = None
    while time.time() < deadline:
        try:
            code, _hdrs, raw = _http_request(port, "GET", "/health", timeout=2.0)
            if code == 200:
                return json.loads(raw.decode("utf-8"))
        except Exception as exc:
            last_err = exc
        time.sleep(0.15)
    raise RuntimeError(f"cad-viewer-server failed to start on port {port}: {last_err}")


def _write_mock_ocr_script(script_path: Path) -> None:
    script_path.write_text(
        "#!/usr/bin/env python3\n"
        "import argparse, json\n"
        "from pathlib import Path\n"
        "ap = argparse.ArgumentParser()\n"
        "ap.add_argument('--pdf', required=True)\n"
        "ap.add_argument('--work-dir', required=True)\n"
        "ap.add_argument('--backend', default='auto')\n"
        "ap.add_argument('--out-json', required=True)\n"
        "ap.add_argument('--pages', default=None)\n"
        "ap.add_argument('--ocr-api-url', default=None)\n"
        "ap.add_argument('--force-ocr', action='store_true')\n"
        "args = ap.parse_args()\n"
        "res = {\n"
        "  'ok': True,\n"
        "  'total_pages': 1,\n"
        "  'backend_requested': args.backend,\n"
        "  'processed_pages': [{\n"
        "    'page': 1,\n"
        "    'backend_used': 'mock-paddleocr-vl',\n"
        "    'markdown': '### 第 1 页\\n- 图号: 202E63-04-06-04R\\n- 锚杆: Φ25 L=4.5m @1.5m',\n"
        "    'parsed': {\n"
        "      'drawing_title': '引水隧洞开挖支护图(1/3)',\n"
        "      'drawing_no': '202E63-04-06-04R',\n"
        "      'design_stage': '施工详图 水工部分',\n"
        "      'scale': '1:100',\n"
        "      'cavern_dimensions': {'section_shape': '城门洞型', 'width_m': '8.5', 'height_m': '9.2'},\n"
        "      'technical_notes': ['1、喷射C30混凝土厚15cm。', '2、系统锚杆采用Φ25螺纹钢L=4.5m。'],\n"
        "      'support_params': [{'section_name': 'Ⅲ类围岩断面', 'rock_class': 'Ⅲ类', 'bolt_spec': 'Φ25 L=4.5m @1.5×1.5m', 'shotcrete_spec': 'C30 15cm', 'steel_arch_spec': '', 'grouting_or_drainage': '排水孔Φ50'}],\n"
        "      'quantities_table': [{'table_title': '主要工程量表', 'item': 'C30喷混凝土', 'spec': '厚15cm', 'unit': 'm³', 'quantity': '1280.5', 'remark': ''}],\n"
        "      'raw_text': '图号 202E63-04-06-04R 锚杆 C30 纵坡 0.5%'\n"
        "    }\n"
        "  }]\n"
        "}\n"
        "Path(args.out_json).write_text(json.dumps(res, ensure_ascii=False, indent=2), encoding='utf-8')\n",
        encoding="utf-8",
    )
    os.chmod(str(script_path), 0o755)


def _write_mock_cadpeek_svg_fail(script_path: Path) -> None:
    """Mock cadpeek-rs where `svg` fails so we verify automatic `crop` raster fallback."""
    script_path.write_text(
        "#!/usr/bin/env python3\n"
        "import json, sys\n"
        "from pathlib import Path\n"
        "cmd = sys.argv[1] if len(sys.argv) > 1 else ''\n"
        "if cmd == 'inspect':\n"
        "  print(json.dumps({'inspect': {'active_layout': 'Model', 'visible_entities': 12, 'layers_counts': {'0': 12}, 'entity_types': {'LINE': 12}, 'title_block': {'drawing_no': 'FALLBACK-01', 'drawing_title': '光栅兜底测试图'}, 'design_notes': [], 'dims': [], 'native_tables': [], 'grid_tables': []}}))\n"
        "  sys.exit(0)\n"
        "if cmd == 'svg':\n"
        "  sys.stderr.write('simulated svg failure')\n"
        "  sys.exit(1)\n"
        "if cmd == 'crop':\n"
        "  out = sys.argv[sys.argv.index('-o') + 1]\n"
        "  Path(out).write_bytes(b'\\xff\\xd8\\xff\\xe0\\x00\\x10JFIF\\x00\\x01\\x01\\x00\\x00\\x01\\x00\\x01\\x00\\x00\\xff\\xd9')\n"
        "  print(json.dumps({'ok': True, 'out_path': out, 'width': 800, 'height': 600}))\n"
        "  sys.exit(0)\n"
        "sys.exit(1)\n",
        encoding="utf-8",
    )
    os.chmod(str(script_path), 0o755)


class TestCadViewerContract(unittest.TestCase):
    def test_manifest_and_files_contract(self) -> None:
        self.assertTrue(MANIFEST_PATH.is_file())
        self.assertTrue(SKILL_PATH.is_file())
        self.assertTrue(LAUNCHER.is_file())
        self.assertTrue(os.access(str(LAUNCHER), os.X_OK), "bin/cad-viewer-server must be executable")
        self.assertTrue(PAGE_PATH.is_file())

        manifest = json.loads(MANIFEST_PATH.read_text(encoding="utf-8"))
        self.assertEqual(manifest["id"], "cad-viewer")
        self.assertEqual(manifest["title"], "CAD 图纸中心")
        self.assertTrue(manifest["enabled_by_default"])
        self.assertEqual(manifest["local_service"]["program"], "bin/cad-viewer-server")
        self.assertEqual(manifest["pages"][0]["id"], "studio")
        self.assertEqual(manifest["pages"][0]["title"], "CAD 图纸预览与解析")
        self.assertEqual(manifest["pages"][0]["entry"], "page/index.html")
        self.assertEqual(manifest["pages"][0]["renderer"], "html")
        self.assertEqual(set(manifest["attachment_extensions"]), {"dwg", "dxf", "pdf"})

        # Verify zero deprecated cgi module in server.py
        server_src = SERVER_PY.read_text(encoding="utf-8")
        self.assertNotIn("import cgi", server_src)

        # Verify page/index.html has zero external CDN links and implements quickAgent OfficeFrame protocol
        html_src = PAGE_PATH.read_text(encoding="utf-8")
        self.assertNotIn("https://cdn", html_src)
        self.assertNotIn("https://unpkg", html_src)
        self.assertIn("/agent/skill-packages/cad-viewer/local-api", html_src)
        self.assertIn("quickagent:preview-ready", html_src)
        self.assertIn("quickagent:preview-error", html_src)
        self.assertIn("quickagent:theme", html_src)
        self.assertIn("quickagent:reload-file", html_src)
        self.assertIn("/api/workspace-svg", html_src)
        self.assertIn("/api/workspace-inspect", html_src)


class TestCadViewerDynamicIntegration(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.run_dir = SCRATCH_BASE / f"run_{int(time.time())}_{secrets.token_hex(4)}"
        cls.work_dir = cls.run_dir / "work"
        cls.sync_dir = cls.run_dir / "sync_input"
        cls.ws_dir = cls.run_dir / "isolated_workspace"
        cls.work_dir.mkdir(parents=True, exist_ok=True)
        cls.sync_dir.mkdir(parents=True, exist_ok=True)
        cls.ws_dir.mkdir(parents=True, exist_ok=True)

        cls.mock_ocr = cls.run_dir / "mock_scan_parser.py"
        _write_mock_ocr_script(cls.mock_ocr)

        # Copy a real DWG into isolated_workspace for workspace-svg / workspace-inspect tests
        if REAL_DWG_SAMPLE.is_file():
            shutil.copy2(str(REAL_DWG_SAMPLE), str(cls.ws_dir / "sample_arch.dwg"))
        if REAL_DXF_SAMPLE.is_file():
            shutil.copy2(str(REAL_DXF_SAMPLE), str(cls.ws_dir / "sample_master.dxf"))

        cls.port = _free_port()
        env = os.environ.copy()
        env["PORT"] = str(cls.port)
        env["BIND"] = f"127.0.0.1:{cls.port}"
        env["CAD_VIEWER_WORK_DIR"] = str(cls.work_dir)
        env["CAD_SYNC_INPUT_DIR"] = str(cls.sync_dir)
        env["CAD_WORKSPACE_ROOT"] = str(cls.ws_dir)
        env["SCAN_BLUEPRINT_PARSER_SCRIPT"] = str(cls.mock_ocr)
        cls.proc = subprocess.Popen(
            [str(LAUNCHER)],
            cwd=str(PLUGIN_DIR),
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        cls.health = _wait_for_health(cls.port)

    @classmethod
    def tearDownClass(cls) -> None:
        if getattr(cls, "proc", None) and cls.proc.poll() is None:
            cls.proc.terminate()
            try:
                cls.proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                cls.proc.kill()

    def test_01_health_and_index(self) -> None:
        self.assertTrue(self.health["ok"])
        self.assertEqual(self.health["service"], "cad-viewer")
        self.assertTrue(self.health["scan_parser_available"])
        self.assertEqual(self.health["work_dir"], str(self.work_dir.resolve()))

        code, hdrs, raw = _http_request(self.port, "GET", "/")
        self.assertEqual(code, 200)
        self.assertIn("text/html", hdrs.get("content-type", ""))
        self.assertIn("CAD 图纸预览与解析", raw.decode("utf-8"))

    def test_02_security_invalid_ext_and_traversal(self) -> None:
        # Invalid extension (.sh)
        ctype, body = _build_multipart("file", "evil.sh", b"#!/bin/sh\necho hi\n")
        code, _, raw = _http_request(self.port, "POST", "/api/drawings", body=body, headers={"Content-Type": ctype})
        self.assertEqual(code, 400)
        self.assertIn("仅支持上传", json.loads(raw.decode("utf-8"))["error"])

        # Fake PDF missing %PDF- header
        ctype, body = _build_multipart("file", "fake.pdf", b"NOT A REAL PDF FILE")
        code, _, raw = _http_request(self.port, "POST", "/api/drawings", body=body, headers={"Content-Type": ctype})
        self.assertEqual(code, 400)
        self.assertIn("%PDF-", json.loads(raw.decode("utf-8"))["error"])

        # Empty file
        ctype, body = _build_multipart("file", "empty.dwg", b"")
        code, _, _ = _http_request(self.port, "POST", "/api/drawings", body=body, headers={"Content-Type": ctype})
        self.assertEqual(code, 400)

        # Path traversal in drawing_id and URL
        for bad_path in (
            "/api/drawings/../etc/passwd",
            "/api/drawings/%2e%2e%2fsecret",
            "/api/drawings/bad$id",
            "/api/workspace-svg?path=../../etc/passwd",
            "/api/workspace-svg?path=/etc/passwd",
            "/api/workspace-inspect?path=../work/meta.json",
        ):
            code, _, _ = _http_request(self.port, "GET", bad_path)
            self.assertEqual(code, 400, f"Expected 400 for {bad_path}, got {code}")

    def test_03_real_dwg_end_to_end(self) -> None:
        if not self.health.get("cadpeek_available") or not REAL_DWG_SAMPLE.is_file():
            self.skipTest("cadpeek-rs or real DWG sample not available")

        dwg_bytes = REAL_DWG_SAMPLE.read_bytes()
        ctype, body = _build_multipart("file", "测试建筑样例.dwg", dwg_bytes)
        code, _, raw = _http_request(self.port, "POST", "/api/drawings", body=body, headers={"Content-Type": ctype})
        self.assertEqual(code, 201, raw.decode("utf-8", errors="replace"))
        meta = json.loads(raw.decode("utf-8"))
        did = meta["id"]
        self.assertEqual(meta["file_type"], "dwg")
        self.assertEqual(meta["preview_mode"], "svg")
        self.assertTrue(meta["svg_dark_ready"])
        self.assertTrue(meta["svg_light_ready"])
        self.assertGreater(meta["inspect"]["stats"]["visible_entities"], 0)
        self.assertGreater(len(meta["inspect"]["dims"]), 0)

        # GET /api/drawings list
        code, _, raw = _http_request(self.port, "GET", "/api/drawings")
        self.assertEqual(code, 200)
        drawings = {d["id"]: d for d in json.loads(raw.decode("utf-8"))["drawings"]}
        self.assertEqual(drawings[did]["source_sha256"], hashlib.sha256(dwg_bytes).hexdigest())

        # GET dark SVG & light SVG
        code, hdrs, svg_dark = _http_request(self.port, "GET", f"/api/drawings/{did}/svg?theme=dark")
        self.assertEqual(code, 200)
        self.assertIn("image/svg+xml", hdrs.get("content-type", ""))
        self.assertIn(b"<svg", svg_dark[:300])
        self.assertIn(b"data-layer=", svg_dark)

        code, hdrs, svg_light = _http_request(self.port, "GET", f"/api/drawings/{did}/svg?theme=light")
        self.assertEqual(code, 200)
        self.assertIn("image/svg+xml", hdrs.get("content-type", ""))
        self.assertIn(b"#ffffff", svg_light[:400])

        # GET raster.jpg
        code, hdrs, jpg = _http_request(self.port, "GET", f"/api/drawings/{did}/raster.jpg")
        self.assertEqual(code, 200)
        self.assertEqual(hdrs.get("content-type"), "image/jpeg")
        self.assertTrue(jpg.startswith(b"\xff\xd8"))

        # GET export.pdf
        code, hdrs, pdf = _http_request(self.port, "GET", f"/api/drawings/{did}/export.pdf")
        self.assertEqual(code, 200)
        self.assertEqual(hdrs.get("content-type"), "application/pdf")
        self.assertTrue(pdf.startswith(b"%PDF-"))

        # GET source
        code, _, src = _http_request(self.port, "GET", f"/api/drawings/{did}/source")
        self.assertEqual(code, 200)
        self.assertEqual(len(src), len(dwg_bytes))

        # POST search
        search_body = json.dumps({"query": "WALL"}).encode("utf-8")
        code, _, sraw = _http_request(
            self.port, "POST", f"/api/drawings/{did}/search", body=search_body, headers={"Content-Type": "application/json"}
        )
        self.assertEqual(code, 200)
        sdata = json.loads(sraw.decode("utf-8"))
        self.assertTrue(sdata["ok"])
        self.assertGreater(sdata["hit_count"], 0)
        self.assertIn("x", sdata["hits"][0])

        # POST sync-workspace twice (verify non-overwrite protection!)
        code, _, syn1_raw = _http_request(self.port, "POST", f"/api/drawings/{did}/sync-workspace")
        self.assertEqual(code, 200)
        syn1 = json.loads(syn1_raw.decode("utf-8"))
        self.assertTrue(syn1["synced_to_workspace"])
        p1_dwg = Path(syn1["synced_files"]["drawing_path"])
        p1_md = Path(syn1["synced_files"]["ledger_path"])
        self.assertTrue(p1_dwg.is_file())
        self.assertTrue(p1_md.is_file())
        self.assertIn("CAD 图纸结构化解析台账", p1_md.read_text(encoding="utf-8"))

        code, _, syn2_raw = _http_request(self.port, "POST", f"/api/drawings/{did}/sync-workspace")
        self.assertEqual(code, 200)
        syn2 = json.loads(syn2_raw.decode("utf-8"))
        p2_dwg = Path(syn2["synced_files"]["drawing_path"])
        p2_md = Path(syn2["synced_files"]["ledger_path"])
        self.assertNotEqual(p1_dwg, p2_dwg, "Second sync must not overwrite existing drawing")
        self.assertNotEqual(p1_md, p2_md, "Second sync must not overwrite existing ledger")
        self.assertTrue(p2_dwg.is_file())
        self.assertTrue(p2_md.is_file())

    def test_04_real_dxf_json_base64_and_structured_extract(self) -> None:
        if not self.health.get("cadpeek_available") or not REAL_DXF_SAMPLE.is_file():
            self.skipTest("cadpeek-rs or real DXF sample not available")

        dxf_b64 = base64.b64encode(REAL_DXF_SAMPLE.read_bytes()).decode("ascii")
        payload = json.dumps({"filename": "基准工程图.dxf", "content_base64": dxf_b64}).encode("utf-8")
        code, _, raw = _http_request(
            self.port, "POST", "/api/drawings", body=payload, headers={"Content-Type": "application/json"}
        )
        self.assertEqual(code, 201, raw.decode("utf-8", errors="replace"))
        meta = json.loads(raw.decode("utf-8"))
        ins = meta["inspect"]
        self.assertEqual(ins["title_block"]["drawing_no"], "TEST-MASTER-001")
        self.assertEqual(ins["title_block"]["drawing_title"], "通用工程特性测试基准图")
        self.assertEqual(ins["title_block"]["scale"], "1:100")
        self.assertGreater(len(ins["design_notes"]), 0)
        self.assertGreater(len(ins["tables"]), 0)

        # Search Chinese keyword in DXF
        code, _, sraw = _http_request(
            self.port,
            "POST",
            f"/api/drawings/{meta['id']}/search",
            body=json.dumps({"query": "阀门"}).encode("utf-8"),
            headers={"Content-Type": "application/json"},
        )
        self.assertEqual(code, 200)
        sdata = json.loads(sraw.decode("utf-8"))
        self.assertGreater(sdata["hit_count"], 0)

    def test_05_pdf_upload_preview_and_ocr(self) -> None:
        pdf_bytes = _make_minimal_pdf_bytes()
        ctype, body = _build_multipart("file", "扫描蓝图示例.pdf", pdf_bytes, "application/pdf")
        code, _, raw = _http_request(self.port, "POST", "/api/drawings", body=body, headers={"Content-Type": ctype})
        self.assertEqual(code, 201, raw.decode("utf-8", errors="replace"))
        meta = json.loads(raw.decode("utf-8"))
        did = meta["id"]
        self.assertEqual(meta["file_type"], "pdf")
        self.assertEqual(meta["preview_mode"], "pdf")
        self.assertEqual(meta["pdf_info"]["page_count"], 1)

        # export.pdf returns original PDF inline for iframe
        code, hdrs, out_pdf = _http_request(self.port, "GET", f"/api/drawings/{did}/export.pdf")
        self.assertEqual(code, 200)
        self.assertEqual(hdrs.get("content-type"), "application/pdf")
        self.assertIn("inline", hdrs.get("content-disposition", ""))
        self.assertEqual(out_pdf, pdf_bytes)

        # Trigger OCR via mock scan_blueprint_parser.py
        code, _, ocr_raw = _http_request(
            self.port,
            "POST",
            f"/api/drawings/{did}/ocr",
            body=json.dumps({"backend": "ocr"}).encode("utf-8"),
            headers={"Content-Type": "application/json"},
        )
        self.assertEqual(code, 200, ocr_raw.decode("utf-8", errors="replace"))
        updated = json.loads(ocr_raw.decode("utf-8"))
        self.assertEqual(updated["ocr_status"], "completed")
        self.assertEqual(updated["inspect"]["title_block"]["drawing_no"], "202E63-04-06-04R")
        self.assertGreater(len(updated["inspect"]["design_notes"]), 0)
        self.assertGreater(len(updated["inspect"]["tables"]), 0)

        # Search extracted OCR text in PDF
        code, _, sraw = _http_request(
            self.port,
            "POST",
            f"/api/drawings/{did}/search",
            body=json.dumps({"query": "锚杆"}).encode("utf-8"),
            headers={"Content-Type": "application/json"},
        )
        self.assertEqual(code, 200)
        sdata = json.loads(sraw.decode("utf-8"))
        self.assertGreater(sdata["hit_count"], 0)

    def test_06_workspace_readonly_preview_endpoints(self) -> None:
        if not self.health.get("cadpeek_available") or not (self.ws_dir / "sample_arch.dwg").is_file():
            self.skipTest("cadpeek-rs or workspace sample not available")

        # Relative workspace path
        code, hdrs, svg = _http_request(self.port, "GET", "/api/workspace-svg?path=sample_arch.dwg&theme=dark")
        self.assertEqual(code, 200, svg[:200])
        self.assertIn("image/svg+xml", hdrs.get("content-type", ""))
        self.assertIn(b"<svg", svg[:300])

        code, _, ins_raw = _http_request(self.port, "GET", "/api/workspace-inspect?path=sample_arch.dwg")
        self.assertEqual(code, 200)
        ins = json.loads(ins_raw.decode("utf-8"))
        self.assertTrue(ins["ok"])
        self.assertEqual(ins["source"], "workspace")
        self.assertEqual(ins["filename"], "sample_arch.dwg")

        # Absolute path within allowed workspace root
        abs_q = urllib.parse.quote(str(self.ws_dir / "sample_master.dxf"), safe="")
        code, _, ins2_raw = _http_request(self.port, "GET", f"/api/workspace-inspect?path={abs_q}")
        self.assertEqual(code, 200)
        ins2 = json.loads(ins2_raw.decode("utf-8"))
        self.assertEqual(ins2["inspect"]["title_block"]["drawing_no"], "TEST-MASTER-001")

        # Workspace search
        code, _, ws_search_raw = _http_request(
            self.port,
            "POST",
            "/api/workspace-search",
            body=json.dumps({"path": "sample_arch.dwg", "query": "WALL"}).encode("utf-8"),
            headers={"Content-Type": "application/json"},
        )
        self.assertEqual(code, 200)
        self.assertGreater(json.loads(ws_search_raw.decode("utf-8"))["hit_count"], 0)

        # Reject non-CAD file in workspace
        (self.ws_dir / "secret.txt").write_text("do not serve", encoding="utf-8")
        code, _, _ = _http_request(self.port, "GET", "/api/workspace-svg?path=secret.txt")
        self.assertEqual(code, 400)


class TestCadViewerRasterFallback(unittest.TestCase):
    def test_svg_failure_falls_back_to_raster(self) -> None:
        run_dir = SCRATCH_BASE / f"fallback_{int(time.time())}_{secrets.token_hex(4)}"
        work_dir = run_dir / "work"
        work_dir.mkdir(parents=True, exist_ok=True)
        mock_bin = run_dir / "mock_cadpeek_fail_svg.py"
        _write_mock_cadpeek_svg_fail(mock_bin)

        port = _free_port()
        env = os.environ.copy()
        env["PORT"] = str(port)
        env["BIND"] = f"127.0.0.1:{port}"
        env["CAD_VIEWER_WORK_DIR"] = str(work_dir)
        env["CADPEEK_BIN"] = str(mock_bin)
        proc = subprocess.Popen(
            [str(LAUNCHER)],
            cwd=str(PLUGIN_DIR),
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        try:
            _wait_for_health(port)
            ctype, body = _build_multipart("file", "fallback_test.dwg", b"AC1032_DUMMY_CAD_BYTES")
            code, _, raw = _http_request(port, "POST", "/api/drawings", body=body, headers={"Content-Type": ctype})
            self.assertEqual(code, 201)
            meta = json.loads(raw.decode("utf-8"))
            self.assertEqual(meta["preview_mode"], "raster")
            self.assertTrue(meta["raster_ready"])
            self.assertEqual(meta["inspect"]["title_block"]["drawing_no"], "FALLBACK-01")

            code, hdrs, jpg = _http_request(port, "GET", f"/api/drawings/{meta['id']}/raster.jpg")
            self.assertEqual(code, 200)
            self.assertEqual(hdrs.get("content-type"), "image/jpeg")
            self.assertTrue(jpg.startswith(b"\xff\xd8"))
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.kill()


if __name__ == "__main__":
    unittest.main(verbosity=2)
