#!/usr/bin/env python3
"""Dynamic integration and security test suite for bundled_plugins/shield-review.

Runs against a real `bin/shield-review-server` subprocess and real `universal_shield_v3.py`.
Does not delete any files and does not embed any real secrets.
"""

from __future__ import annotations

import base64
import hashlib
import hmac
import http.client
import io
import json
import os
import secrets
import socket
import subprocess
import sys
import time
import unittest
import urllib.error
import urllib.request
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path

PLUGIN_DIR = Path(__file__).resolve().parents[1]
LAUNCHER = PLUGIN_DIR / "bin" / "shield-review-server"
MANIFEST_PATH = PLUGIN_DIR / "plugin.json"
SKILL_PATH = PLUGIN_DIR / "SKILL.md"
PAGE_PATH = PLUGIN_DIR / "page" / "index.html"

SCRATCH_BASE = Path(
    os.environ.get(
        "SHIELD_TEST_SCRATCH_DIR",
        "/home/sunsun/.gemini/antigravity-cli/brain/d83f3a20-b8d6-4841-baae-0fa0d073f528/scratch/shield-review-test-runs",
    )
)


def _free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def _make_sample_docx_bytes() -> bytes:
    """Create a valid minimal OOXML .docx with realistic engineering plan defects for Shield V3."""
    content_types = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
        '<Default Extension="xml" ContentType="application/xml"/>'
        '<Override PartName="/word/document.xml" '
        'ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>'
        '<Override PartName="/word/styles.xml" '
        'ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>'
        "</Types>"
    )
    root_rels = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
        '<Relationship Id="rId1" '
        'Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" '
        'Target="word/document.xml"/>'
        "</Relationships>"
    )
    doc_rels = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
        '<Relationship Id="rId1" '
        'Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" '
        'Target="styles.xml"/>'
        "</Relationships>"
    )
    styles_xml = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        '<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
        '<w:style w:type="paragraph" w:default="1" w:styleId="Normal">'
        '<w:name w:val="Normal"/>'
        "</w:style>"
        '<w:style w:type="paragraph" w:styleId="Heading1">'
        '<w:name w:val="heading 1"/>'
        '<w:pPr><w:outlineLvl w:val="0"/></w:pPr>'
        "</w:style>"
        "</w:styles>"
    )
    paragraphs = [
        ("Normal", "某抽水蓄能电站引水竖井开挖与支护专项施工方案"),
        ("Heading1", "1 编制依据"),
        (
            "Normal",
            "本专项施工方案编制依据包括：《水工建筑物地下工程开挖施工技术规范》（DL/T 5099-2011）、"
            "《施工现场临时用电安全技术规范》（JGJ 46-2005）、《水电水利工程施工安全防护设施技术规范》（DL/T 5162-2013）以及项目部自绘图纸。",
        ),
        ("Heading1", "2 工程概况与深竖井施工方法"),
        (
            "Normal",
            "本标段调压竖井井深 125m，开挖直径 12.3.4m，采用反井钻导井加全断面扩挖方案施工。",
        ),
        (
            "Normal",
            "竖井开挖期间人员上下井筒采用悬挂软梯和钢爬梯通行，未配置专用救援绞车与防坠吊笼。",
        ),
        ("Heading1", "3 应急联络与安全管理"),
        (
            "Normal",
            "现场应急总指挥联系电话：1380013800（10位错号），发生险情立即组织洞室及竖井作业人员撤离。",
        ),
    ]
    w_ns = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
    p_xml_parts = []
    for style_id, text in paragraphs:
        esc = (
            text.replace("&", "&amp;")
            .replace("<", "&lt;")
            .replace(">", "&gt;")
        )
        p_xml_parts.append(
            f'<w:p><w:pPr><w:pStyle w:val="{style_id}"/></w:pPr>'
            f'<w:r><w:t xml:space="preserve">{esc}</w:t></w:r></w:p>'
        )
    document_xml = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        f'<w:document xmlns:w="{w_ns}"><w:body>'
        + "".join(p_xml_parts)
        + "<w:sectPr/></w:body></w:document>"
    )

    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        zf.writestr("[Content_Types].xml", content_types.encode("utf-8"))
        zf.writestr("_rels/.rels", root_rels.encode("utf-8"))
        zf.writestr("word/_rels/document.xml.rels", doc_rels.encode("utf-8"))
        zf.writestr("word/styles.xml", styles_xml.encode("utf-8"))
        zf.writestr("word/document.xml", document_xml.encode("utf-8"))
    return buf.getvalue()


def _build_multipart(fields: dict[str, str], files: dict[str, tuple[str, bytes, str]]) -> tuple[str, bytes]:
    boundary = f"----ShieldBoundary{secrets.token_hex(8)}"
    parts: list[bytes] = []
    for k, v in fields.items():
        parts.append(
            f"--{boundary}\r\n"
            f'Content-Disposition: form-data; name="{k}"\r\n\r\n'
            f"{v}\r\n".encode("utf-8")
        )
    for k, (fname, data, ctype) in files.items():
        parts.append(
            f"--{boundary}\r\n"
            f'Content-Disposition: form-data; name="{k}"; filename="{fname}"\r\n'
            f"Content-Type: {ctype}\r\n\r\n".encode("utf-8")
            + data
            + b"\r\n"
        )
    parts.append(f"--{boundary}--\r\n".encode("utf-8"))
    return f"multipart/form-data; boundary={boundary}", b"".join(parts)


def _b64url_decode(segment: str) -> bytes:
    pad = "=" * ((4 - len(segment) % 4) % 4)
    return base64.urlsafe_b64decode(segment + pad)


class TestShieldReviewPlugin(unittest.TestCase):
    proc: subprocess.Popen[bytes] | None = None
    port: int = 0
    work_dir: Path
    jwt_secret: str = ""

    @classmethod
    def setUpClass(cls) -> None:
        run_tag = time.strftime("%Y%m%d_%H%M%S") + "_" + secrets.token_hex(3)
        cls.work_dir = SCRATCH_BASE / f"run_{run_tag}"
        cls.work_dir.mkdir(parents=True, exist_ok=True)
        cls.port = _free_port()
        # Generate ephemeral test secret at runtime (never hardcoded)
        cls.jwt_secret = "ephemeral-test-" + secrets.token_hex(12)

        env = os.environ.copy()
        env["PORT"] = str(cls.port)
        env["BIND"] = f"127.0.0.1:{cls.port}"
        env["SHIELD_V3_WORK_DIR"] = str(cls.work_dir)
        env["SHIELD_V3_L1_ONLY"] = "1"
        env["ONLYOFFICE_DOCUMENT_SERVER_URL"] = "http://10.83.252.3:18086"
        env["ONLYOFFICE_PUBLIC_BASE_URL"] = "http://10.83.252.3:9002"
        env["ONLYOFFICE_JWT_SECRET"] = cls.jwt_secret

        cls.proc = subprocess.Popen(
            [str(LAUNCHER)],
            cwd=str(PLUGIN_DIR),
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )

        deadline = time.time() + 10.0
        ready = False
        while time.time() < deadline:
            if cls.proc.poll() is not None:
                out, err = cls.proc.communicate(timeout=2)
                raise RuntimeError(
                    f"shield-review-server exited early rc={cls.proc.returncode}: "
                    f"{err.decode('utf-8', 'replace')} {out.decode('utf-8', 'replace')}"
                )
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{cls.port}/health", timeout=1.0) as resp:
                    if resp.status == 200:
                        ready = True
                        break
            except Exception:
                time.sleep(0.1)
        if not ready:
            raise RuntimeError("shield-review-server failed to listen within 10s")

    @classmethod
    def tearDownClass(cls) -> None:
        if cls.proc is not None:
            if cls.proc.poll() is None:
                cls.proc.terminate()
                try:
                    cls.proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    cls.proc.kill()
                    cls.proc.wait(timeout=5)
            if cls.proc.stdout:
                cls.proc.stdout.close()
            if cls.proc.stderr:
                cls.proc.stderr.close()

    def _raw_request(
        self,
        method: str,
        path: str,
        body: bytes | None = None,
        headers: dict[str, str] | None = None,
    ) -> tuple[int, dict[str, str], bytes]:
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=60)
        try:
            conn.request(method, path, body=body, headers=headers or {})
            resp = conn.getresponse()
            data = resp.read()
            hdrs = {k.lower(): v for k, v in resp.getheaders()}
            return resp.status, hdrs, data
        finally:
            conn.close()

    def test_01_manifest_and_skill_contract(self) -> None:
        manifest = json.loads(MANIFEST_PATH.read_text(encoding="utf-8"))
        allowed_keys = {
            "version",
            "id",
            "title",
            "enabled_by_default",
            "library",
            "skill",
            "inject",
            "tools",
            "command_tools",
            "pages",
            "attachment_extensions",
            "local_service",
            "prompt_profile",
            "host_libraries",
        }
        self.assertTrue(set(manifest.keys()).issubset(allowed_keys))
        self.assertEqual(manifest["version"], 1)
        self.assertEqual(manifest["id"], "shield-review")
        self.assertEqual(manifest["title"], "方案审稿（盾）")
        self.assertTrue(manifest["enabled_by_default"])
        self.assertEqual(manifest["local_service"]["program"], "bin/shield-review-server")
        self.assertTrue(os.access(LAUNCHER, os.X_OK))
        self.assertTrue(PAGE_PATH.is_file())
        self.assertEqual(manifest["pages"][0]["id"], "studio")
        self.assertEqual(manifest["pages"][0]["renderer"], "html")

        # Verify SKILL.md frontmatter satisfies quickAgent skill_packages.rs rules
        skill_raw = SKILL_PATH.read_text(encoding="utf-8")
        self.assertTrue(skill_raw.startswith("---\n"))
        fm = skill_raw.split("---\n", 2)[1]
        self.assertIn("name: shield-review", fm)
        self.assertIn("description:", fm)

        # Verify ID does not collide with OFFICE_SUITE_SLOTS so it renders as an independent card
        suite_ids = {"ppt", "word", "markdown", "excel", "pdf"}
        self.assertNotIn(manifest["id"], suite_ids)
        for prefix in suite_ids:
            self.assertFalse(manifest["id"].startswith(f"{prefix}-"))

    def test_02_health_and_static_page(self) -> None:
        status, _, raw = self._raw_request("GET", "/health")
        self.assertEqual(status, 200)
        data = json.loads(raw.decode("utf-8"))
        self.assertTrue(data["ok"])
        self.assertTrue(data["shield_script_available"])
        self.assertTrue(data["onlyoffice_enabled"])
        self.assertTrue(data["onlyoffice_jwt_enabled"])

        status_pg, hdrs_pg, raw_pg = self._raw_request("GET", "/")
        self.assertEqual(status_pg, 200)
        self.assertIn("text/html", hdrs_pg.get("content-type", ""))
        self.assertIn("方案审稿（盾）", raw_pg.decode("utf-8"))

    def test_03_non_docx_interception(self) -> None:
        # 1. Wrong extension (.txt)
        ctype, body = _build_multipart(
            {"engineering_type": "auto"},
            {"file": ("notes.txt", b"hello world", "text/plain")},
        )
        st, _, raw = self._raw_request("POST", "/api/reviews", body=body, headers={"Content-Type": ctype})
        self.assertEqual(st, 400)
        self.assertIn(".docx", json.loads(raw.decode("utf-8"))["error"])

        # 2. Disguised non-zip file named .docx
        ctype2, body2 = _build_multipart(
            {"engineering_type": "auto"},
            {"file": ("fake.docx", b"not a zip archive", "application/octet-stream")},
        )
        st2, _, raw2 = self._raw_request("POST", "/api/reviews", body=body2, headers={"Content-Type": ctype2})
        self.assertEqual(st2, 400)
        self.assertIn("OOXML", json.loads(raw2.decode("utf-8"))["error"])

        # 3. Valid ZIP missing word/document.xml
        zbuf = io.BytesIO()
        with zipfile.ZipFile(zbuf, "w") as zf:
            zf.writestr("hello.txt", b"not a word doc")
        payload_json = json.dumps(
            {
                "filename": "missing_doc_xml.docx",
                "content_base64": base64.b64encode(zbuf.getvalue()).decode("ascii"),
            }
        ).encode("utf-8")
        st3, _, raw3 = self._raw_request(
            "POST",
            "/api/reviews",
            body=payload_json,
            headers={"Content-Type": "application/json"},
        )
        self.assertEqual(st3, 400)
        self.assertIn("word/document.xml", json.loads(raw3.decode("utf-8"))["error"])

    def test_04_path_traversal_interception(self) -> None:
        bad_paths = [
            "/api/reviews/../../etc/passwd",
            "/api/reviews/..%2f..%2fetc%2fpasswd/annotated.docx",
            "/api/reviews/rev_bad..id/annotated.docx",
            "/api/reviews/rev_bad%5cid/onlyoffice-config",
            "/api/reviews/a/annotated.docx",
        ]
        for bp in bad_paths:
            st, _, _ = self._raw_request("GET", bp)
            self.assertEqual(st, 400, f"Expected 400 for traversal/invalid path: {bp}, got {st}")

        st_404, _, _ = self._raw_request("GET", "/api/reviews/rev_20261209_000000_deadbeef/annotated.docx")
        self.assertEqual(st_404, 404)

    def test_05_end_to_end_multipart_review_download_and_onlyoffice(self) -> None:
        docx_bytes = _make_sample_docx_bytes()
        ctype, body = _build_multipart(
            {"engineering_type": "DEEP_SHAFT", "mode": "l1_only"},
            {
                "file": (
                    "深竖井开挖支护专项施工方案.docx",
                    docx_bytes,
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                )
            },
        )
        st, _, raw = self._raw_request("POST", "/api/reviews", body=body, headers={"Content-Type": ctype})
        self.assertEqual(st, 200, raw.decode("utf-8", "replace"))
        report = json.loads(raw.decode("utf-8"))
        self.assertEqual(report["status"], "completed")
        self.assertEqual(report["engine"], "universal_shield_v3")
        self.assertTrue(report["annotated_ready"])

        # Should catch deterministic L1 defects (superseded DL/T 5099-2011, JGJ 46-2005, deep shaft ladder redline, malformed 12.3.4m, etc.)
        self.assertGreaterEqual(report["summary"]["total_findings"], 3)
        self.assertGreaterEqual(report["summary"]["redline_count"], 1)
        self.assertEqual(report["summary"]["verdict"], "BLOCKED")
        self.assertTrue(report["ooxml_verification"]["zip_testzip_ok"])
        self.assertEqual(
            report["ooxml_verification"]["injected_verified_exact"],
            report["ooxml_verification"]["injected_expected"],
        )

        review_id = report["review_id"]

        # GET /api/reviews/{id}
        st_get, _, raw_get = self._raw_request("GET", f"/api/reviews/{review_id}")
        self.assertEqual(st_get, 200)
        self.assertEqual(json.loads(raw_get.decode("utf-8"))["review_id"], review_id)

        # HEAD + GET /api/reviews/{id}/annotated.docx
        st_head, hdrs_head, _ = self._raw_request("HEAD", f"/api/reviews/{review_id}/annotated.docx")
        self.assertEqual(st_head, 200)
        self.assertIn("wordprocessingml.document", hdrs_head.get("content-type", ""))

        st_dl, hdrs_dl, dl_bytes = self._raw_request("GET", f"/api/reviews/{review_id}/annotated.docx")
        self.assertEqual(st_dl, 200)
        self.assertIn("attachment;", hdrs_dl.get("content-disposition", ""))
        self.assertTrue(dl_bytes.startswith(b"PK"))

        # Verify real OOXML comments inside downloaded .docx
        with zipfile.ZipFile(io.BytesIO(dl_bytes), "r") as zf:
            self.assertIsNone(zf.testzip())
            self.assertIn("word/comments.xml", zf.namelist())
            comments_root = ET.fromstring(zf.read("word/comments.xml"))
            w_ns = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
            comment_els = comments_root.findall(f"{w_ns}comment")
            self.assertEqual(len(comment_els), report["summary"]["total_findings"])

        # GET /api/reviews/{id}/onlyoffice-config (view mode + JWT verification)
        st_oo, _, raw_oo = self._raw_request("GET", f"/api/reviews/{review_id}/onlyoffice-config?mode=view")
        self.assertEqual(st_oo, 200)
        oo_data = json.loads(raw_oo.decode("utf-8"))
        self.assertTrue(oo_data["enabled"])
        self.assertTrue(oo_data["jwt_enabled"])
        self.assertEqual(
            oo_data["document_server_api_url"],
            "http://10.83.252.3:18086/web-apps/apps/api/documents/api.js",
        )
        cfg = oo_data["config"]
        self.assertEqual(cfg["documentType"], "word")
        self.assertEqual(cfg["document"]["fileType"], "docx")
        self.assertEqual(
            cfg["document"]["url"],
            f"http://10.83.252.3:9002/agent/skill-packages/shield-review/local-api/api/reviews/{review_id}/annotated.docx",
        )
        self.assertEqual(cfg["editorConfig"]["mode"], "view")
        self.assertTrue(cfg["editorConfig"]["customization"]["comments"])

        # Cryptographically verify HS256 JWT token
        token = cfg["token"]
        h_b64, p_b64, s_b64 = token.split(".")
        header_obj = json.loads(_b64url_decode(h_b64).decode("utf-8"))
        self.assertEqual(header_obj, {"alg": "HS256", "typ": "JWT"})
        expected_sig = hmac.new(
            self.jwt_secret.encode("utf-8"),
            f"{h_b64}.{p_b64}".encode("ascii"),
            hashlib.sha256,
        ).digest()
        self.assertTrue(hmac.compare_digest(_b64url_decode(s_b64), expected_sig))
        payload_obj = json.loads(_b64url_decode(p_b64).decode("utf-8"))
        self.assertEqual(payload_obj["document"]["url"], cfg["document"]["url"])
        self.assertEqual(payload_obj["document"]["key"], cfg["document"]["key"])

        # Review mode + callback check
        st_oo_rev, _, raw_oo_rev = self._raw_request("GET", f"/api/reviews/{review_id}/onlyoffice-config?mode=review")
        self.assertEqual(st_oo_rev, 200)
        oo_rev = json.loads(raw_oo_rev.decode("utf-8"))
        self.assertEqual(oo_rev["config"]["editorConfig"]["mode"], "edit")
        self.assertTrue(oo_rev["config"]["document"]["permissions"]["review"])
        self.assertIn("onlyoffice-callback", oo_rev["config"]["editorConfig"]["callbackUrl"])

        st_cb, _, raw_cb = self._raw_request(
            "POST",
            f"/api/reviews/{review_id}/onlyoffice-callback",
            body=b'{"status":1}',
            headers={"Content-Type": "application/json"},
        )
        self.assertEqual(st_cb, 200)
        self.assertEqual(json.loads(raw_cb.decode("utf-8"))["error"], 0)

    def test_06_async_base64_json_upload_and_history_list(self) -> None:
        docx_bytes = _make_sample_docx_bytes()
        payload = json.dumps(
            {
                "filename": "异步测试_隧洞开挖方案.docx",
                "content_base64": base64.b64encode(docx_bytes).decode("ascii"),
                "engineering_type": "UNDERGROUND_CAVERN",
                "mode": "l1_only",
                "async": True,
            },
            ensure_ascii=False,
        ).encode("utf-8")
        st, _, raw = self._raw_request(
            "POST",
            "/api/reviews",
            body=payload,
            headers={"Content-Type": "application/json"},
        )
        self.assertEqual(st, 202, raw.decode("utf-8", "replace"))
        created = json.loads(raw.decode("utf-8"))
        review_id = created["review_id"]

        deadline = time.time() + 30.0
        final_doc = None
        while time.time() < deadline:
            st_g, _, raw_g = self._raw_request("GET", f"/api/reviews/{review_id}")
            self.assertEqual(st_g, 200)
            doc = json.loads(raw_g.decode("utf-8"))
            if doc["status"] != "running":
                final_doc = doc
                break
            time.sleep(0.2)
        self.assertIsNotNone(final_doc)
        self.assertEqual(final_doc["status"], "completed")
        self.assertTrue(final_doc["annotated_ready"])

        # History list should include both reviews
        st_l, _, raw_l = self._raw_request("GET", "/api/reviews")
        self.assertEqual(st_l, 200)
        listing = json.loads(raw_l.decode("utf-8"))
        self.assertGreaterEqual(listing["total"], 2)
        ids = [r["review_id"] for r in listing["reviews"]]
        self.assertIn(review_id, ids)

    def test_07_unconfigured_onlyoffice_graceful_fallback(self) -> None:
        port2 = _free_port()
        env2 = os.environ.copy()
        env2["PORT"] = str(port2)
        env2["BIND"] = f"127.0.0.1:{port2}"
        env2["SHIELD_V3_WORK_DIR"] = str(self.work_dir)
        env2["SHIELD_V3_L1_ONLY"] = "1"
        for k in (
            "ONLYOFFICE_DOCUMENT_SERVER_URL",
            "ONLYOFFICE_SERVER_ADDRESS",
            "ONLYOFFICE_PUBLIC_BASE_URL",
            "ONLYOFFICE_JWT_SECRET",
        ):
            env2.pop(k, None)

        proc2 = subprocess.Popen(
            [str(LAUNCHER)],
            cwd=str(PLUGIN_DIR),
            env=env2,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        try:
            deadline = time.time() + 8.0
            while time.time() < deadline:
                try:
                    with urllib.request.urlopen(f"http://127.0.0.1:{port2}/health", timeout=1.0) as r:
                        if r.status == 200:
                            h = json.loads(r.read().decode("utf-8"))
                            self.assertFalse(h["onlyoffice_enabled"])
                            self.assertFalse(h["onlyoffice_jwt_enabled"])
                            break
                except Exception:
                    time.sleep(0.1)
            else:
                self.fail("Second server failed to start")

            # Fetch existing review ID from shared work_dir
            with urllib.request.urlopen(f"http://127.0.0.1:{port2}/api/reviews", timeout=5.0) as r:
                revs = json.loads(r.read().decode("utf-8"))["reviews"]
            self.assertGreaterEqual(len(revs), 1)
            rid = revs[0]["review_id"]

            with urllib.request.urlopen(
                f"http://127.0.0.1:{port2}/api/reviews/{rid}/onlyoffice-config",
                timeout=5.0,
            ) as r:
                oo = json.loads(r.read().decode("utf-8"))
            self.assertFalse(oo["enabled"])
            self.assertIn("ONLYOFFICE_DOCUMENT_SERVER_URL", oo["missing_env"])
            self.assertIsNone(oo["config"])
        finally:
            if proc2.poll() is None:
                proc2.terminate()
                proc2.wait(timeout=5)
            if proc2.stdout:
                proc2.stdout.close()
            if proc2.stderr:
                proc2.stderr.close()


if __name__ == "__main__":
    unittest.main(verbosity=2)
