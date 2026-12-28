#!/usr/bin/env python3
"""Dynamic verification suite for scripts/docx_adeu_adapter.py."""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import unittest
import zipfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from unittest import mock

from lxml import etree

SCRIPT_DIR = Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import docx_adeu_adapter as adapter  # noqa: E402
import docx_inspect  # noqa: E402
import docx_track_changes as dtc  # noqa: E402

W_NS = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
W = f"{{{W_NS}}}"
REAL_DOC01 = Path(
    os.environ.get(
        "ENG14JU_REAL_DOC01",
        str(SCRIPT_DIR.parents[4] / "outputs/bench50/01_支护结构应力监测施工工法_修订审稿版.docx"),
    )
)


def _sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _build_synthetic_docx(out_path: Path) -> None:
    content_types = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/>
  <Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/>
</Types>"""
    rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"""
    doc_rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings" Target="settings.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.org/spec" TargetMode="External"/>
</Relationships>"""
    settings = f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:settings xmlns:w="{W_NS}"/>'
    header = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:hdr xmlns:w="{W_NS}">
  <w:p><w:r><w:t>页眉依据：GB 50017-2003 钢结构设计规范</w:t></w:r></w:p>
</w:hdr>"""
    doc = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="{W_NS}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <w:body>
    <w:p><w:r><w:t>1. 编制依据：执行《钢结构设计规范》GB 50017-2003，重复提及 GB 50017-2003。</w:t></w:r></w:p>
    <w:p><w:r><w:t>2. 临时用电应符合</w:t></w:r><w:hyperlink r:id="rId3"><w:r><w:t>《施工现场临时用电安全技术规范》JGJ 46-2005</w:t></w:r></w:hyperlink><w:r><w:t>。</w:t></w:r></w:p>
    <w:p><w:r><w:t>\t5.施工工艺流程及操作要点</w:t></w:r><w:r><w:tab/><w:t>3</w:t></w:r></w:p>
    <w:p>
      <w:r><w:t>3. 既有修订：</w:t></w:r>
      <w:del w:id="90" w:author="Prev" w:date="2026-12-01T00:00:00Z"><w:r><w:delText>旧灌浆压力</w:delText></w:r></w:del>
      <w:ins w:id="91" w:author="Prev" w:date="2026-12-01T00:00:00Z"><w:r><w:t>新灌浆压力与注入率的关系按 GB 175-2007 控制</w:t></w:r></w:ins>
      <w:r><w:t>。</w:t></w:r>
    </w:p>
    <w:tbl>
      <w:tr>
        <w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>合并单元格依据：SL 62-94</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr>
        <w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>纵向合并</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>常规格 GB 175-2007</w:t></w:r></w:p></w:tc>
      </w:tr>
    </w:tbl>
    <w:sectPr><w:headerReference w:type="default" r:id="rId1"/></w:sectPr>
  </w:body>
</w:document>"""
    with zipfile.ZipFile(out_path, "w", zipfile.ZIP_DEFLATED) as zf:
        zf.writestr("[Content_Types].xml", content_types)
        zf.writestr("_rels/.rels", rels)
        zf.writestr("word/_rels/document.xml.rels", doc_rels)
        zf.writestr("word/settings.xml", settings)
        zf.writestr("word/header1.xml", header)
        zf.writestr("word/document.xml", doc)


class TestDocxAdeuAdapter(unittest.TestCase):
    def test_synthetic_comprehensive_and_postprocessors(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            src = tmp / "src.docx"
            dst = tmp / "dst.docx"
            _build_synthetic_docx(src)
            items = [
                dtc.RevisionItem(old="GB 50017-2003", new="GB 50017-2017", replace_all=True, comment="已由2017版替代", para_hint=0),
                dtc.RevisionItem(old="JGJ 46-2005", new="JGJ/T 46-2024", comment="2025-01-01废止"),
                dtc.RevisionItem(old="5.施工工艺流程及操作要点", new=None, comment="目录章节批注"),
                dtc.RevisionItem(old="新灌浆压力与注入率的关系", new=None, comment="二次批注既有ins", author="复核专家"),
                dtc.RevisionItem(old="GB 175-2007", new="GB 175-2023", replace_all=True, comment="水泥新标"),
                dtc.RevisionItem(old="SL 62-94", new="SL/T 62-2020", comment="灌浆新标"),
                dtc.RevisionItem(old="NONEXISTENT_TOKEN_XYZ", new="SHOULD_NOT_APPLY", comment="缺失锚点"),
            ]
            rep = adapter.apply_track_changes_adeu(src, dst, items)
            print("SYNTH_REPORT:", json.dumps(rep, ensure_ascii=False))
            self.assertTrue(rep["written"])
            self.assertTrue(rep["verification_ok"])
            self.assertTrue(rep["all_accept_ok"])
            self.assertTrue(rep["all_reject_ok"])
            self.assertEqual(rep["strict_reject_mismatches"], 0)
            self.assertEqual(rep["dup_ids"], 0)
            self.assertEqual(rep["comment_id_overlaps"], 0)
            self.assertGreaterEqual(rep["dup_ids_fixed"], 0)
            self.assertEqual(
                rep["routed_to_fallback"],
                [{"index": 4, "old": "GB 175-2007", "reason": "targets_foreign_insertion"}],
            )
            self.assertTrue(rep["track_revisions_enabled"])
            self.assertEqual(rep["applied_count"], 6)
            self.assertEqual(rep["skipped_count"], 1)
            self.assertTrue(any(d["story"] == "header" for d in rep["dropped_comments"]))
            self.assertTrue(any(w["reason"] == "para_hint_unsupported" for w in rep["warnings"]))

            with zipfile.ZipFile(dst, "r") as zf:
                names = set(zf.namelist())
                self.assertIn("word/commentsExtended1.xml", names)
                self.assertIn("word/commentsIds1.xml", names)
                self.assertIn("word/commentsExtensible1.xml", names)
                hdr = etree.fromstring(zf.read("word/header1.xml"))
                hdr_acc = "".join(dtc._accept_text_recursive(p) for p in hdr.iter(f"{W}p"))
                hdr_rej = "".join(dtc._reject_text_recursive(p) for p in hdr.iter(f"{W}p"))
                self.assertIn("GB 50017-2017", hdr_acc)
                self.assertNotIn("GB 50017-2003", hdr_acc)
                self.assertIn("GB 50017-2003", hdr_rej)
                doc = etree.fromstring(zf.read("word/document.xml"))
                doc_acc = "\n".join(dtc._accept_text_recursive(p) for p in doc.iter(f"{W}p"))
                self.assertIn("\t5.施工工艺流程及操作要点\t3", doc_acc)
                self.assertIn("JGJ/T 46-2024", doc_acc)
                self.assertIn("SL/T 62-2020", doc_acc)
                self.assertEqual(doc_acc.count("GB 50017-2017"), 2)
                self.assertEqual(doc_acc.count("GB 175-2023"), 2)
                self.assertIn("新灌浆压力与注入率的关系按 GB 175-2023 控制", doc_acc)
                c_xml = etree.fromstring(zf.read("word/comments1.xml"))
                authors = {el.get(f"{W}author") for el in c_xml.findall(f"{W}comment")}
                self.assertIn("复核专家", authors)
                self.assertEqual(rep["xml_comment_count"], len(c_xml.findall(f"{W}comment")))
                self.assertGreater(rep["xml_del_count"], 0)
                self.assertGreater(rep["xml_ins_count"], 0)

    def test_real_doc01_readonly_copy(self) -> None:
        if not REAL_DOC01.exists():
            self.skipTest(f"optional local fixture missing: {REAL_DOC01}")
        orig_sha = _sha256(REAL_DOC01)
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            src = tmp / "doc01_copy.docx"
            dst = tmp / "doc01_out.docx"
            shutil.copy2(REAL_DOC01, src)
            items = [
                dtc.RevisionItem(old="SL 378-2007", new="SL/T 378-2024", comment="测试更新水利开挖规范"),
                dtc.RevisionItem(old="GB 50086-2015", new=None, comment="测试Doc01纯批注"),
                dtc.RevisionItem(old="GB 50026-2020", new=None, comment="测量标准核验"),
            ]
            rep = adapter.apply_track_changes_adeu(src, dst, items)
            print("DOC01_REPORT:", json.dumps(rep, ensure_ascii=False))
            self.assertTrue(rep["written"])
            self.assertTrue(rep["verification_ok"])
            self.assertEqual(rep["applied_count"], 3)
            self.assertEqual(rep["skipped_count"], 0)
            self.assertEqual(rep["dup_ids"], 0)
            self.assertEqual(rep["comment_id_overlaps"], 0)
            self.assertGreater(rep["comment_collisions_fixed"], 0)
            self.assertTrue(rep["track_revisions_enabled"])
            self.assertEqual(rep["strict_reject_mismatches"], 0)
            self.assertTrue(rep["all_accept_ok"])
            self.assertTrue(rep["all_reject_ok"])
            self.assertGreater(rep["bytes"], 1024 * 1024)
        self.assertEqual(_sha256(REAL_DOC01), orig_sha)

    def test_dry_run_and_fail_closed_and_guards(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            src = tmp / "src.docx"
            dst_dry = tmp / "dry.docx"
            dst_fail = tmp / "existing.docx"
            _build_synthetic_docx(src)
            items = [dtc.RevisionItem(old="SL 62-94", new="SL/T 62-2020", comment="dry run test")]

            rep_dry = adapter.apply_track_changes_adeu(src, dst_dry, items, dry_run=True)
            self.assertTrue(rep_dry["dry_run"])
            self.assertFalse(rep_dry["written"])
            self.assertEqual(rep_dry["bytes"], 0)
            self.assertTrue(rep_dry["verification_ok"])
            self.assertFalse(dst_dry.exists())

            sentinel = b"EXISTING_GOOD_DOCX"
            dst_fail.write_bytes(sentinel)
            bad_check = {
                "all_accept_ok": True,
                "all_reject_ok": False,
                "strict_reject_mismatches": 1,
                "track_revisions_enabled": True,
                "dup_ids": 0,
                "comment_id_overlaps": 0,
                "xml_comment_count": 0,
                "verification_ok": False,
            }
            with mock.patch.object(adapter, "_verify_entries", return_value=bad_check):
                rep_fail = adapter.apply_track_changes_adeu(src, dst_fail, items)
            self.assertFalse(rep_fail["written"])
            self.assertFalse(rep_fail["verification_ok"])
            self.assertEqual(dst_fail.read_bytes(), sentinel)
            self.assertEqual(list(tmp.glob("*.docx.tmp")), [])

            with self.assertRaises(ValueError):
                adapter.apply_track_changes_adeu(src, src, items)

    def test_cli_json_stdout_and_xxe_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            src = tmp / "src.docx"
            dst = tmp / "cli_out.docx"
            revs = tmp / "revs.json"
            _build_synthetic_docx(src)
            revs.write_text(
                json.dumps([{"old": "SL 62-94", "new": "SL/T 62-2020", "comment": "CLI测试"}], ensure_ascii=False),
                encoding="utf-8",
            )
            proc = subprocess.run(
                [sys.executable, str(SCRIPT_DIR / "docx_adeu_adapter.py"), str(src), str(dst), str(revs)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, msg=proc.stderr)
            parsed = json.loads(proc.stdout)
            self.assertTrue(parsed["written"])
            log_lines = [ln for ln in proc.stderr.splitlines() if ln.strip().startswith("{")]
            self.assertTrue(any(json.loads(ln).get("event") == "adeu_apply" for ln in log_lines), msg=proc.stderr)

            xxe = tmp / "xxe.docx"
            with zipfile.ZipFile(src, "r") as zin, zipfile.ZipFile(xxe, "w") as zout:
                for info in zin.infolist():
                    data = zin.read(info.filename)
                    if info.filename == "word/settings.xml":
                        data = b'<?xml version="1.0"?><!DOCTYPE x [<!ENTITY e SYSTEM "file:///etc/passwd">]><w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">&e;</w:settings>'
                    zout.writestr(info, data)
            with self.assertRaises(etree.XMLSyntaxError):
                adapter.apply_track_changes_adeu(xxe, tmp / "xxe_out.docx", [])

    def test_p0_2a_para_hint_targets_exact_paragraph_and_fails_closed(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            src = tmp / "dup_n30.docx"
            dst = tmp / "dup_n30_out.docx"
            body = """
              <w:p><w:r><w:t>1. 底板垫层采用混凝土强度等级 N30。</w:t></w:r></w:p>
              <w:p><w:r><w:t>2. 二衬拱墙采用混凝土强度等级 N30。</w:t></w:r></w:p>
              <w:p><w:r><w:t>3. 常规说明段不含目标牌号。</w:t></w:r></w:p>
              <w:sectPr/>
            """
            _write_custom_docx(src, body_xml=body)

            rep = adapter.apply_track_changes_adeu(
                src,
                dst,
                [dtc.RevisionItem(old="N30", new="N35", para_hint=1, replace_all=False, comment="二衬改为N35")],
            )
            self.assertTrue(rep["written"])
            self.assertTrue(rep["verification_ok"])
            self.assertEqual(rep["applied_count"], 1)
            self.assertEqual(rep["applied_items_count"], 1)
            self.assertEqual(rep["applied_occurrences_count"], 1)
            self.assertEqual(rep["skipped_count"], 0)
            with zipfile.ZipFile(dst, "r") as zf:
                doc = etree.fromstring(zf.read("word/document.xml"))
                paras = list(doc.iter(f"{W}p"))
                self.assertEqual(dtc._accept_text_recursive(paras[0]), "1. 底板垫层采用混凝土强度等级 N30。")
                self.assertEqual(dtc._accept_text_recursive(paras[1]), "2. 二衬拱墙采用混凝土强度等级 N35。")
                self.assertEqual(dtc._reject_text_recursive(paras[1]), "2. 二衬拱墙采用混凝土强度等级 N30。")
                self.assertIsNone(paras[0].find(f".//{W}commentRangeStart"))
                self.assertIsNotNone(paras[1].find(f".//{W}commentRangeStart"))

            dst_miss = tmp / "dup_n30_miss.docx"
            rep_miss = adapter.apply_track_changes_adeu(
                src,
                dst_miss,
                [
                    dtc.RevisionItem(old="N30", new="N35", para_hint=2, replace_all=False, comment="错段无目标"),
                    dtc.RevisionItem(old="N30", new="N35", para_hint=99, replace_all=False, comment="越界段号"),
                ],
            )
            self.assertTrue(rep_miss["verification_ok"])
            self.assertEqual(rep_miss["applied_count"], 0)
            self.assertEqual(rep_miss["applied_occurrences_count"], 0)
            self.assertEqual(rep_miss["skipped_count"], 2)
            self.assertEqual(
                [s["reason"] for s in rep_miss["skipped"]],
                ["target_not_found_in_para_hint", "para_hint_out_of_range"],
            )
            with zipfile.ZipFile(dst_miss, "r") as zf:
                doc = etree.fromstring(zf.read("word/document.xml"))
                paras = list(doc.iter(f"{W}p"))
                self.assertEqual(dtc._accept_text_recursive(paras[0]), "1. 底板垫层采用混凝土强度等级 N30。")
                self.assertEqual(dtc._accept_text_recursive(paras[1]), "2. 二衬拱墙采用混凝土强度等级 N30。")

    def test_p0_2b_header_and_textbox_pure_comments_skipped(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            src = tmp / "header_txbx.docx"
            dst = tmp / "header_txbx_out.docx"
            header = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:hdr xmlns:w="{W_NS}">
  <w:p><w:r><w:t>页眉过渡规范：DL/T 5099-2011</w:t></w:r></w:p>
</w:hdr>"""
            body = """
              <w:p>
                <w:r>
                  <w:t>正文依据：GB 50026-2020。</w:t>
                </w:r>
                <w:r>
                  <w:drawing>
                    <w:txbxContent>
                      <w:p><w:r><w:t>框图依据：SL 378-2007</w:t></w:r></w:p>
                    </w:txbxContent>
                  </w:drawing>
                </w:r>
              </w:p>
              <w:sectPr><w:headerReference w:type="default" r:id="rId1"/></w:sectPr>
            """
            _write_custom_docx(src, body_xml=body, header_xml=header)

            rep = adapter.apply_track_changes_adeu(
                src,
                dst,
                [
                    dtc.RevisionItem(old="DL/T 5099-2011", new=None, comment="页眉纯批注应扣减"),
                    dtc.RevisionItem(old="SL 378-2007", new=None, comment="文本框纯批注应扣减"),
                    dtc.RevisionItem(old="GB 50026-2020", new=None, comment="正文纯批注应生效"),
                ],
            )
            for field in (
                "engine",
                "warnings",
                "dropped_comments",
                "adeu_skipped_details",
                "dup_ids_fixed",
                "comment_collisions_fixed",
                "strict_reject_mismatches",
                "verification_ok",
                "xml_del_count",
                "xml_ins_count",
                "xml_comment_count",
                "applied_items_count",
                "applied_occurrences_count",
            ):
                self.assertIn(field, rep)
            self.assertTrue(rep["written"])
            self.assertTrue(rep["verification_ok"])
            self.assertEqual(rep["applied_count"], 1)
            self.assertEqual(rep["applied_items_count"], 1)
            self.assertEqual(rep["applied_occurrences_count"], 1)
            self.assertEqual(rep["skipped_count"], 2)
            self.assertEqual(rep["xml_comment_count"], 1)
            self.assertEqual(len(rep["dropped_comments"]), 2)
            self.assertEqual(
                {s["reason"] for s in rep["skipped"]},
                {"comment_outside_main_story"},
            )
            self.assertEqual(
                {s["story"] for s in rep["skipped"]},
                {"header", "textbox"},
            )

    def test_p0_2c_three_authors_same_batch_no_contamination(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            src = tmp / "multi_author.docx"
            dst = tmp / "multi_author_out.docx"
            body = """
              <w:p><w:r><w:t>1. 测量依据：GB 50026-2020。</w:t></w:r></w:p>
              <w:p><w:r><w:t>2. 洞内照明电压采用 48V。</w:t></w:r></w:p>
              <w:p><w:r><w:t>3. 衬砌混凝土等级采用 C30。</w:t></w:r></w:p>
              <w:sectPr/>
            """
            _write_custom_docx(src, body_xml=body)

            rep = adapter.apply_track_changes_adeu(
                src,
                dst,
                [
                    dtc.RevisionItem(old="GB 50026-2020", new=None, comment="核验测量依据", author="安全审查员甲"),
                    dtc.RevisionItem(old="48V", new="36V", comment="特低电压改为36V", author="机电总工乙"),
                    dtc.RevisionItem(old="C30", new="C35", comment="衬砌强度提高至C35", author="通风专家丙"),
                ],
            )
            self.assertTrue(rep["written"])
            self.assertTrue(rep["verification_ok"])
            self.assertEqual(rep["applied_count"], 3)
            self.assertEqual(rep["skipped_count"], 0)
            self.assertEqual(rep["xml_comment_count"], 3)
            self.assertEqual(
                rep["routed_to_fallback"],
                [{"index": 2, "old": "C30", "reason": "multi_author_edit"}],
            )
            with zipfile.ZipFile(dst, "r") as zf:
                doc = etree.fromstring(zf.read("word/document.xml"))
                paras = list(doc.iter(f"{W}p"))
                self.assertEqual(dtc._accept_text_recursive(paras[0]), "1. 测量依据：GB 50026-2020。")
                self.assertEqual(dtc._accept_text_recursive(paras[1]), "2. 洞内照明电压采用 36V。")
                self.assertEqual(dtc._reject_text_recursive(paras[1]), "2. 洞内照明电压采用 48V。")
                self.assertEqual(dtc._accept_text_recursive(paras[2]), "3. 衬砌混凝土等级采用 C35。")
                self.assertEqual(dtc._reject_text_recursive(paras[2]), "3. 衬砌混凝土等级采用 C30。")
                self.assertEqual([el.get(f"{W}author") for el in paras[0].iter(f"{W}del", f"{W}ins")], [])
                self.assertEqual({el.get(f"{W}author") for el in paras[1].iter(f"{W}del")}, {"机电总工乙"})
                self.assertEqual({el.get(f"{W}author") for el in paras[1].iter(f"{W}ins")}, {"机电总工乙"})
                self.assertEqual({el.get(f"{W}author") for el in paras[2].iter(f"{W}del")}, {"通风专家丙"})
                self.assertEqual({el.get(f"{W}author") for el in paras[2].iter(f"{W}ins")}, {"通风专家丙"})
                c_xml = etree.fromstring(zf.read("word/comments1.xml"))
                comment_authors = {
                    "".join(t.text or "" for t in c.iter(f"{W}t")): c.get(f"{W}author")
                    for c in c_xml.findall(f"{W}comment")
                }
                self.assertEqual(
                    comment_authors,
                    {
                        "核验测量依据": "安全审查员甲",
                        "特低电压改为36V": "机电总工乙",
                        "衬砌强度提高至C35": "通风专家丙",
                    },
                )

    def test_docx_inspect_revision_summary_and_cap(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            src = tmp / "rev_inspect_src.docx"
            dst = tmp / "rev_inspect_out.docx"
            paras = "".join(
                f"<w:p><w:r><w:t>条目{i}：参数值 V{i:02d}。</w:t></w:r></w:p>"
                for i in range(8)
            )
            _write_custom_docx(src, body_xml=paras + "<w:sectPr/>")
            revs = [
                dtc.RevisionItem(old=f"V{i:02d}", new=f"X{i:02d}", comment=f"修订{i}", author="审稿人")
                for i in range(8)
            ]
            rep = adapter.apply_track_changes_adeu(src, dst, revs)
            self.assertTrue(rep["written"])

            info = docx_inspect.inspect_docx(dst, include_tables=False, include_text=False)
            rs = info["revision_summary"]
            self.assertTrue(rs["has_track_changes"])
            self.assertEqual(rs["del_count"], info["stats"]["existing_del"])
            self.assertEqual(rs["ins_count"], info["stats"]["existing_ins"])
            self.assertEqual(rs["comment_count"], 8)
            self.assertEqual(rs["comment_parts"], ["word/comments1.xml"])
            self.assertEqual(len(rs["modified_preview"]), 10)
            self.assertTrue(all(set(e) == {"type", "id", "author", "text"} for e in rs["modified_preview"]))
            self.assertTrue(all(e["type"] in ("del", "ins") for e in rs["modified_preview"]))

            clean_info = docx_inspect.inspect_docx(src, include_tables=False, include_text=False)
            crs = clean_info["revision_summary"]
            self.assertFalse(crs["has_track_changes"])
            self.assertEqual(crs["del_count"], 0)
            self.assertEqual(crs["ins_count"], 0)
            self.assertEqual(crs["comment_count"], 0)
            self.assertEqual(crs["comment_parts"], [])
            self.assertEqual(crs["modified_preview"], [])

    def test_combined_existing_ins_three_authors_para_hint_replace_all_and_nonbody(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            src = tmp / "mega.docx"
            dst = tmp / "mega_out.docx"
            header = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:hdr xmlns:w="{W_NS}">
  <w:p><w:r><w:t>页眉：GB 50017-2003；纯批注锚点 DL/T 5099-2011</w:t></w:r></w:p>
</w:hdr>"""
            body = """
              <w:p><w:r><w:t>0. 首段：GB 50017-2003 与 N30。</w:t></w:r></w:p>
              <w:p><w:r><w:t>1. 次段：N30 需局部调整。</w:t></w:r></w:p>
              <w:p>
                <w:r><w:t>2. 既有插入：</w:t></w:r>
                <w:ins w:id="91" w:author="PrevAuthor" w:date="2026-12-01T00:00:00Z"><w:r><w:t>采用旧标准 GB 175-2007 拌制</w:t></w:r></w:ins>
                <w:r><w:t>。</w:t></w:r>
              </w:p>
              <w:p><w:r><w:t>3. 照明 48V。</w:t></w:r><w:r><w:drawing><w:txbxContent><w:p><w:r><w:t>框图：SL 378-2007</w:t></w:r></w:p></w:txbxContent></w:drawing></w:r></w:p>
              <w:p><w:r><w:t>4. 衬砌 C30，再提 GB 50017-2003。</w:t></w:r></w:p>
              <w:sectPr><w:headerReference w:type="default" r:id="rId1"/></w:sectPr>
            """
            _write_custom_docx(src, body_xml=body, header_xml=header)
            items = [
                dtc.RevisionItem(old="GB 50017-2003", new="GB 50017-2017", replace_all=True, comment="钢结构换版", author="主审甲"),
                dtc.RevisionItem(old="N30", new="N35", para_hint=1, replace_all=False, comment="次段N30改N35", author="主审甲"),
                dtc.RevisionItem(old="GB 175-2007", new="GB 175-2023", replace_all=True, comment="既有ins换版", author="主审甲"),
                dtc.RevisionItem(old="48V", new="36V", comment="照明降压", author="机电乙"),
                dtc.RevisionItem(old="C30", new=None, comment="衬砌等级复核", author="结构丙"),
                dtc.RevisionItem(old="DL/T 5099-2011", new=None, comment="页眉纯批注", author="主审甲"),
                dtc.RevisionItem(old="SL 378-2007", new=None, comment="框图纯批注", author="主审甲"),
                dtc.RevisionItem(old="NO_SUCH_ANCHOR", new="X", comment="缺失项", author="主审甲"),
            ]
            rep = adapter.apply_track_changes_adeu(src, dst, items)
            self.assertTrue(rep["written"])
            self.assertTrue(rep["verification_ok"])
            self.assertEqual(rep["dup_ids"], 0)
            self.assertEqual(rep["comment_id_overlaps"], 0)
            self.assertEqual(rep["strict_reject_mismatches"], 0)
            self.assertEqual(rep["applied_count"], 5)
            self.assertEqual(rep["skipped_count"], 3)
            self.assertEqual(rep["applied_occurrences_count"], 7)
            self.assertEqual(len(rep["dropped_comments"]), 3)
            self.assertEqual(
                {(r["index"], r["reason"]) for r in rep["routed_to_fallback"]},
                {(1, "para_hint_exact_pin"), (2, "targets_foreign_insertion"), (3, "multi_author_edit")},
            )
            with zipfile.ZipFile(dst, "r") as zf:
                doc = etree.fromstring(zf.read("word/document.xml"))
                paras = list(doc.iter(f"{W}p"))
                self.assertEqual(dtc._accept_text_recursive(paras[0]), "0. 首段：GB 50017-2017 与 N30。")
                self.assertEqual(dtc._accept_text_recursive(paras[1]), "1. 次段：N35 需局部调整。")
                self.assertEqual(dtc._reject_text_recursive(paras[1]), "1. 次段：N30 需局部调整。")
                self.assertIn("GB 175-2023", dtc._accept_text_recursive(paras[2]))
                self.assertEqual(dtc._reject_text_recursive(paras[2]), "2. 既有插入：。")
                nested_dels = [
                    "".join(t.text or "" for t in d.iter(f"{W}delText"))
                    for ins in paras[2].findall(f"{W}ins")
                    if ins.get(f"{W}author") == "PrevAuthor"
                    for d in ins.findall(f"{W}del")
                ]
                self.assertTrue("".join(nested_dels), msg="expected nested <w:ins><w:del> inside PrevAuthor insertion")
                self.assertIn("36V", dtc._accept_text_recursive(paras[3]))
                self.assertEqual({el.get(f"{W}author") for el in paras[1].iter(f"{W}del", f"{W}ins")}, {"主审甲"})
                self.assertEqual({el.get(f"{W}author") for el in paras[3].iter(f"{W}del", f"{W}ins")}, {"机电乙"})
                self.assertEqual(
                    {el.get(f"{W}author") for el in paras[2].iter(f"{W}del")},
                    {"主审甲"},
                )
                self.assertEqual(
                    {el.get(f"{W}author") for el in paras[2].iter(f"{W}ins")},
                    {"PrevAuthor", "主审甲"},
                )
                new_ins_authors = {
                    ins.get(f"{W}author")
                    for ins in paras[2].findall(f"{W}ins")
                    if "2023" in "".join(t.text or "" for t in ins.iter(f"{W}t"))
                    or "".join(t.text or "" for t in ins.iter(f"{W}t")).strip() == "23"
                    or "".join(t.text or "" for t in ins.iter(f"{W}t")).strip() == "3"
                }
                self.assertEqual(new_ins_authors, {"主审甲"})
                c_xml = etree.fromstring(zf.read("word/comments1.xml"))
                c_authors = {
                    "".join(t.text or "" for t in c.iter(f"{W}t")): c.get(f"{W}author")
                    for c in c_xml.findall(f"{W}comment")
                }
                self.assertEqual(c_authors.get("衬砌等级复核"), "结构丙")
                self.assertEqual(c_authors.get("照明降压"), "机电乙")
                self.assertEqual(c_authors.get("次段N30改N35"), "主审甲")
                self.assertEqual(c_authors.get("既有ins换版"), "主审甲")
                self.assertEqual(c_authors.get("钢结构换版"), "主审甲")
                self.assertEqual(rep["xml_comment_count"], len(c_xml.findall(f"{W}comment")))

    def test_renumber_duplicate_revision_ids_and_version_guard(self) -> None:
        doc_xml = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="{W_NS}">
  <w:body>
    <w:p>
      <w:del w:id="1" w:author="A"><w:r><w:delText>old1</w:delText></w:r></w:del>
      <w:ins w:id="1" w:author="A"><w:r><w:t>new1</w:t></w:r></w:ins>
      <w:ins w:id="2" w:author="A"><w:r><w:t>new2</w:t></w:r></w:ins>
    </w:p>
  </w:body>
</w:document>""".encode("utf-8")
        comments_xml = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:comments xmlns:w="{W_NS}">
  <w:comment w:id="2" w:author="A"><w:p><w:r><w:t>c</w:t></w:r></w:p></w:comment>
</w:comments>""".encode("utf-8")
        entries = {"word/document.xml": doc_xml, "word/comments1.xml": comments_xml}
        fixed = adapter.renumber_duplicate_revision_ids(entries)
        self.assertEqual(fixed, {"dup_ids_fixed": 1, "comment_collisions_fixed": 1})
        root = etree.fromstring(entries["word/document.xml"])
        ids = [el.get(f"{W}id") for el in root.iter(f"{W}del", f"{W}ins")]
        self.assertEqual(len(ids), len(set(ids)))
        self.assertNotIn("2", ids)

        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            src = tmp / "ver.docx"
            dst = tmp / "ver_out.docx"
            _write_custom_docx(src, body_xml='<w:p><w:r><w:t>值 V1。</w:t></w:r></w:p><w:sectPr/>')
            with mock.patch.object(adapter.adeu, "version", return_value="5.0.0"):
                rep = adapter.apply_track_changes_adeu(
                    src,
                    dst,
                    [dtc.RevisionItem(old="V1", new="V2", comment="版本兼容告警测试")],
                )
            self.assertEqual(rep["engine"], "adeu==5.0.0")
            self.assertTrue(rep["verification_ok"])
            self.assertIn(
                {
                    "reason": "adeu_major_version_incompatible",
                    "expected": adapter.PINNED_ADEU_VERSION,
                    "actual": "5.0.0",
                },
                rep["warnings"],
            )

    def test_bookmark_span_edit_routes_to_dtc_without_literal_marker_leak(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            src = tmp / "bm.docx"
            dst = tmp / "bm_out.docx"
            body = (
                '<w:p>'
                '<w:r><w:t>刀盘前方主导洞(DLI18+674.5～</w:t></w:r>'
                '<w:bookmarkStart w:id="7" w:name="OLE_LINK2"/>'
                '<w:r><w:t>DLI18+692.5)</w:t></w:r>'
                '<w:bookmarkEnd w:id="7"/>'
                '<w:r><w:t>空腔进行回填。</w:t></w:r>'
                '</w:p>'
                '<w:p><w:r><w:t>常规段落旧词替换。</w:t></w:r></w:p><w:sectPr/>'
            )
            _write_custom_docx(src, body_xml=body)
            rep = adapter.apply_track_changes_adeu(
                src,
                dst,
                [
                    dtc.RevisionItem(
                        old="刀盘前方主导洞(DLI18+674.5～DLI18+692.5)",
                        new="刀盘前方超前导洞(DLI18+674.5～DLI18+692.5)",
                        comment="修正导洞名称",
                    ),
                    dtc.RevisionItem(old="旧词", new="新词", comment="常规修改"),
                ],
            )
            self.assertTrue(rep["written"], msg=rep)
            self.assertTrue(rep["verification_ok"], msg=rep)
            self.assertTrue(rep["all_accept_ok"], msg=rep)
            self.assertTrue(rep["all_reject_ok"], msg=rep)
            self.assertEqual(rep["applied_count"], 2)
            self.assertEqual(rep["skipped_count"], 0)
            self.assertIn(
                "adeu_bookmark_span_guard",
                [r["reason"] for r in rep["routed_to_fallback"]],
            )
            with zipfile.ZipFile(dst) as zf:
                doc_xml = zf.read("word/document.xml").decode("utf-8")
            self.assertNotIn("{#OLE_LINK2}", doc_xml)
            self.assertIn('w:name="OLE_LINK2"', doc_xml)
            root = etree.fromstring(doc_xml.encode("utf-8"))
            acc_all = "\n".join(dtc._accept_text_recursive(p) for p in root.iter(f"{W}p"))
            self.assertIn("刀盘前方超前导洞(DLI18+674.5～DLI18+692.5)", acc_all)
            self.assertIn("常规段落新词替换。", acc_all)

    def test_duplicate_comment_text_honest_drop_accounting_and_structlog_restore(self) -> None:
        import structlog

        before_cfg = dict(structlog.get_config())
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            src = tmp / "dup_c.docx"
            dst = tmp / "dup_c_out.docx"
            header = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:hdr xmlns:w="{W_NS}">
  <w:p><w:r><w:t>页眉：GB 50017-2003 以及 DL/T 5099-2011</w:t></w:r></w:p>
</w:hdr>"""
            body = """
              <w:p><w:r><w:t>正文：GB 50017-2003。</w:t></w:r></w:p>
              <w:sectPr><w:headerReference w:type="default" r:id="rId1"/></w:sectPr>
            """
            _write_custom_docx(src, body_xml=body, header_xml=header)
            rep = adapter.apply_track_changes_adeu(
                src,
                dst,
                [
                    dtc.RevisionItem(old="GB 50017-2003", new="GB 50017-2017", replace_all=True, comment="统一批注"),
                    dtc.RevisionItem(old="DL/T 5099-2011", new=None, comment="统一批注"),
                ],
            )
            self.assertTrue(rep["written"])
            self.assertTrue(rep["verification_ok"])
            self.assertEqual(rep["applied_count"], 1)
            self.assertEqual(rep["skipped_count"], 1)
            self.assertEqual(rep["xml_comment_count"], 1)
            self.assertEqual(len(rep["dropped_comments"]), 2)
            self.assertEqual(
                rep["skipped"],
                [{"old": "DL/T 5099-2011", "reason": "comment_outside_main_story", "story": "header"}],
            )
        after_cfg = dict(structlog.get_config())
        self.assertEqual(before_cfg.get("processors"), after_cfg.get("processors"))

    def test_replace_all_collapses_duplicate_comment_bubbles_keeps_all_edits(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            src = tmp / "rep_all.docx"
            dst = tmp / "rep_all_out.docx"
            header = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:hdr xmlns:w="{W_NS}">
  <w:p><w:r><w:t>页眉：DL/T 5099-2011</w:t></w:r></w:p>
</w:hdr>"""
            body = """
              <w:p><w:r><w:t>1. 条文 DL/T 5099-2011 书名错。</w:t></w:r></w:p>
              <w:p><w:r><w:t>2. 表格 DL/T 5099-2011 重复。</w:t></w:r></w:p>
              <w:p><w:r><w:t>3. 结语 DL/T 5099-2011 末处。</w:t></w:r></w:p>
              <w:sectPr><w:headerReference w:type="default" r:id="rId1"/></w:sectPr>
            """
            _write_custom_docx(src, body_xml=body, header_xml=header)
            rep = adapter.apply_track_changes_adeu(
                src,
                dst,
                [
                    dtc.RevisionItem(
                        old="DL/T 5099-2011",
                        new="DL/T 5099-2011（核）",
                        replace_all=True,
                        comment="书名与年号错配",
                        author="主审甲",
                    )
                ],
            )
            self.assertTrue(rep["written"])
            self.assertTrue(rep["verification_ok"])
            self.assertTrue(rep["all_accept_ok"])
            self.assertTrue(rep["all_reject_ok"])
            self.assertEqual(rep["applied_count"], 1)
            # 1 header occurrence (comment dropped honestly) + 3 body occurrences = 4 edits.
            self.assertEqual(rep["applied_occurrences_count"], 4)
            self.assertEqual(rep["xml_comment_count"], 1)
            self.assertEqual(rep["deduped_comment_bubbles"], 2)
            self.assertEqual(rep["dup_ids"], 0)
            self.assertEqual(rep["comment_id_overlaps"], 0)
            self.assertEqual(len(rep["dropped_comments"]), 1)
            with zipfile.ZipFile(dst, "r") as zf:
                doc = etree.fromstring(zf.read("word/document.xml"))
                acc = "\n".join(dtc._accept_text_recursive(p) for p in doc.iter(f"{W}p"))
                self.assertEqual(acc.count("DL/T 5099-2011（核）"), 3)
                starts = [el.get(f"{W}id") for el in doc.iter(f"{W}commentRangeStart")]
                ends = [el.get(f"{W}id") for el in doc.iter(f"{W}commentRangeEnd")]
                refs = [el.get(f"{W}id") for el in doc.iter(f"{W}commentReference")]
                self.assertEqual(len(starts), 1)
                self.assertEqual(starts, ends)
                self.assertEqual(ends, refs)
                first_p_starts = [el.get(f"{W}id") for el in list(doc.iter(f"{W}p"))[0].iter(f"{W}commentRangeStart")]
                self.assertEqual(first_p_starts, starts)
                c_xml = etree.fromstring(zf.read("word/comments1.xml"))
                self.assertEqual(len(c_xml.findall(f"{W}comment")), 1)

    def test_cross_batch_dedup_seeds_from_existing_comments(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            src = tmp / "cb_src.docx"
            mid = tmp / "cb_mid.docx"
            dst = tmp / "cb_dst.docx"
            body = """
              <w:p><w:r><w:t>第一处 GB 50720-2011 需修正。</w:t></w:r></w:p>
              <w:p><w:r><w:t>第二处 GB 50720-2011 亦修正。</w:t></w:r></w:p>
              <w:p><w:r><w:t>第三处纯批注锚点。</w:t></w:r></w:p>
            """
            _write_custom_docx(src, body_xml=body)
            rep1 = adapter.apply_track_changes_adeu(
                src,
                mid,
                [
                    dtc.RevisionItem(
                        old="第一处 GB 50720-2011",
                        new="第一处 GB/T 50720-2011",
                        comment="消防规范已转推荐标",
                        author="主审甲",
                    )
                ],
            )
            self.assertTrue(rep1["written"])
            self.assertEqual(rep1["xml_comment_count"], 1)
            rep2 = adapter.apply_track_changes_adeu(
                mid,
                dst,
                [
                    dtc.RevisionItem(
                        old="第三处纯批注锚点",
                        new=None,
                        comment="消防规范已转推荐标",
                        author="主审甲",
                    ),
                    dtc.RevisionItem(
                        old="第二处 GB 50720-2011",
                        new="第二处 GB/T 50720-2011",
                        comment="消防规范已转推荐标",
                        author="主审甲",
                    ),
                ],
            )
            self.assertTrue(rep2["written"])
            self.assertTrue(rep2["verification_ok"])
            self.assertEqual(rep2["xml_comment_count"], 1)
            self.assertEqual(len(rep2["deduped_comments"]), 1)
            self.assertEqual(rep2["deduped_comment_bubbles"], 1)
            with zipfile.ZipFile(dst, "r") as zf:
                doc = etree.fromstring(zf.read("word/document.xml"))
                acc = "\n".join(dtc._accept_text_recursive(p) for p in doc.iter(f"{W}p"))
                self.assertIn("第一处 GB/T 50720-2011", acc)
                self.assertIn("第二处 GB/T 50720-2011", acc)


    def test_wrong_para_hint_does_not_steal_duplicate_comment(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            src = tmp / "ph_dup.docx"
            dst = tmp / "ph_dup_out.docx"
            body = """
              <w:p><w:r><w:t>0. 第一段：GB 50017-2003 规范。</w:t></w:r></w:p>
              <w:p><w:r><w:t>1. 第二段：无目标。</w:t></w:r></w:p>
            """
            _write_custom_docx(src, body_xml=body)
            rep = adapter.apply_track_changes_adeu(
                src,
                dst,
                [
                    dtc.RevisionItem(old="GB 50017-2003", new="GB 50017-2017", para_hint=99, comment="错段批注"),
                    dtc.RevisionItem(old="GB 50017-2003", new="GB 50017-2017", para_hint=0, comment="错段批注"),
                ],
            )
            self.assertTrue(rep["written"])
            self.assertTrue(rep["verification_ok"])
            self.assertEqual(rep["applied_count"], 1)
            self.assertEqual(rep["skipped_count"], 1)
            self.assertEqual(rep["xml_comment_count"], 1)
            self.assertEqual(rep["deduped_comment_bubbles"], 0)

    def test_dtc_same_para_replace_all_and_trailing_del_boundary(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            src = tmp / "dtc_multi.docx"
            dst = tmp / "dtc_multi_out.docx"
            body = """
              <w:p>
                <w:r><w:t>甲：GB 50017-2003</w:t></w:r>
                <w:del w:id="90" w:author="Old"><w:r><w:delText>旧删</w:delText></w:r></w:del>
                <w:r><w:t>；乙：GB 50017-2003 完毕。</w:t></w:r>
              </w:p>
            """
            _write_custom_docx(src, body_xml=body)
            rep = dtc.apply_track_changes(
                src,
                dst,
                [
                    dtc.RevisionItem(
                        old="GB 50017-2003",
                        new="GB 50017-2017",
                        replace_all=True,
                        comment="同段两处换版",
                    )
                ],
            )
            self.assertTrue(rep["written"])
            self.assertTrue(rep["all_accept_ok"])
            self.assertTrue(rep["all_reject_ok"])
            self.assertEqual(rep["applied_count"], 2)
            self.assertEqual(rep["xml_comment_count"], 1)
            self.assertEqual(rep["deduped_comment_bubbles"], 1)
            with zipfile.ZipFile(dst, "r") as zf:
                doc = etree.fromstring(zf.read("word/document.xml"))
                p = list(doc.iter(f"{W}p"))[0]
                self.assertEqual(dtc._accept_text_recursive(p), "甲：GB 50017-2017；乙：GB 50017-2017 完毕。")
                self.assertEqual(dtc._reject_text_recursive(p), "甲：GB 50017-2003旧删；乙：GB 50017-2003 完毕。")

    def test_para_hint_fails_closed_when_adeu_splits_paragraph(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            src = tmp / "split.docx"
            dst = tmp / "split_out.docx"
            body = """
              <w:p><w:r><w:t>首段 ALPHA 结束。</w:t></w:r></w:p>
              <w:p><w:r><w:t>次段 N30 结束。</w:t></w:r></w:p>
              <w:sectPr/>
            """
            _write_custom_docx(src, body_xml=body)
            rep = adapter.apply_track_changes_adeu(
                src,
                dst,
                [
                    dtc.RevisionItem(old="ALPHA", new="BETA\n\nGAMMA", comment="拆段测试"),
                    dtc.RevisionItem(old="N30", new="N35", para_hint=1, replace_all=False, comment="不应误改"),
                ],
            )
            self.assertFalse(rep["verification_ok"])
            self.assertFalse(rep["written"])
            self.assertFalse(dst.exists())
            self.assertEqual(rep["applied_count"], 1)
            self.assertEqual(rep["skipped_count"], 1)
            self.assertEqual(rep["skipped"][0]["reason"], "para_hint_shifted_after_adeu")

    def test_adeu_paragraph_replace_guard_routes_headings_and_block_markers(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            src = tmp / "headings.docx"
            dst = tmp / "headings_out.docx"
            styles_xml = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="{W_NS}">
  <w:style w:type="paragraph" w:styleId="Heading2">
    <w:name w:val="heading 2"/>
    <w:pPr><w:outlineLvl w:val="1"/></w:pPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="CustomSub">
    <w:name w:val="Custom Sub"/>
    <w:basedOn w:val="Heading2"/>
  </w:style>
</w:styles>"""
            body = """
              <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>9.2安全控制措施</w:t></w:r></w:p>
              <w:p><w:pPr><w:pStyle w:val="CustomSub"/></w:pPr><w:r><w:t>5.3 灌浆质量检查</w:t></w:r></w:p>
              <w:p><w:pPr><w:outlineLvl w:val="3"/></w:pPr><w:r><w:t>14.试验桔束</w:t></w:r></w:p>
              <w:p><w:r><w:t>普通条目文本</w:t></w:r></w:p>
              <w:p><w:pPr><w:outlineLvl w:val="9"/></w:pPr><w:r><w:t>正文GB 175-2007</w:t></w:r></w:p>
              <w:sectPr/>
            """
            _write_custom_docx(src, body_xml=body, styles_xml=styles_xml)
            items = [
                dtc.RevisionItem(old="9.2安全控制措施", new="9.2 环保控制措施", comment="标题修改"),
                dtc.RevisionItem(old="5.3 灌浆质量检查", new=None, comment="继承标题纯批注"),
                dtc.RevisionItem(old="14.试验桔束", new="16.试验结束", comment="outlineLvl标题修改"),
                dtc.RevisionItem(old="普通条目文本", new="- 新条目文本", comment="块标记替换"),
                dtc.RevisionItem(old="GB 175-2007", new="GB 175-2023", comment="正文普通行内替换"),
            ]
            rep = adapter.apply_track_changes_adeu(src, dst, items)
            self.assertTrue(rep["written"])
            self.assertTrue(rep["verification_ok"])
            self.assertTrue(rep["all_accept_ok"])
            self.assertTrue(rep["all_reject_ok"])
            self.assertEqual(rep["strict_reject_mismatches"], 0)
            self.assertEqual(rep["applied_count"], 5)
            self.assertEqual(rep["skipped_count"], 0)
            self.assertEqual(
                [(r["index"], r["reason"]) for r in rep["routed_to_fallback"]],
                [
                    (0, "adeu_heading_paragraph_replace_guard"),
                    (1, "adeu_heading_paragraph_replace_guard"),
                    (2, "adeu_heading_paragraph_replace_guard"),
                    (3, "adeu_block_marker_paragraph_replace_guard"),
                ],
            )
            with zipfile.ZipFile(dst, "r") as zf:
                doc = etree.fromstring(zf.read("word/document.xml"))
                paras = list(doc.iter(f"{W}p"))
                self.assertEqual(len(paras), 5)
                # Pure comment on inherited heading paragraph must not emit del/ins.
                self.assertIsNone(paras[1].find(f".//{W}del"))
                self.assertIsNone(paras[1].find(f".//{W}ins"))
                self.assertIsNotNone(paras[1].find(f".//{W}commentRangeStart"))
                self.assertEqual(dtc._accept_text_recursive(paras[0]), "9.2 环保控制措施")
                self.assertEqual(dtc._accept_text_recursive(paras[2]), "16.试验结束")
                self.assertEqual(dtc._accept_text_recursive(paras[4]), "正文GB 175-2023")

    def test_docx_inspect_media_ocr_and_closed_port_skip(self) -> None:
        img_bytes = b"\x89PNG\r\n\x1a\n" + (b"\x01" * 4500)
        img_sha = hashlib.sha256(img_bytes).hexdigest()

        class _OcrHandler(BaseHTTPRequestHandler):
            def log_message(self, fmt: str, *args: object) -> None:
                return

            def do_GET(self) -> None:
                if self.path == "/health":
                    body = b'{"status":"ok","pdf_backend":"glm_ocr"}'
                    self.send_response(200)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(body)))
                    self.end_headers()
                    self.wfile.write(body)
                else:
                    self.send_response(404)
                    self.end_headers()

            def do_POST(self) -> None:
                ln = int(self.headers.get("Content-Length") or "0")
                raw = self.rfile.read(ln)
                sha = hashlib.sha256(raw).hexdigest()
                if "backend=glm_ocr" in self.path:
                    resp = json.dumps(
                        {
                            "backend": "glm_ocr",
                            "text": "截图依据：JGJ 46-2005 临时用电规范",
                            "image": {"sha256": sha},
                        },
                        ensure_ascii=False,
                    ).encode("utf-8")
                    self.send_response(200)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(resp)))
                    self.end_headers()
                    self.wfile.write(resp)
                else:
                    self.send_response(404)
                    self.end_headers()

        srv = ThreadingHTTPServer(("127.0.0.1", 0), _OcrHandler)
        port = srv.server_address[1]
        th = threading.Thread(target=srv.serve_forever, daemon=True)
        th.start()
        try:
            with tempfile.TemporaryDirectory() as td:
                tmp = Path(td)
                src = tmp / "with_img.docx"
                _write_custom_docx(src, body_xml="<w:p><w:r><w:t>正文无标准号</w:t></w:r></w:p>")
                with zipfile.ZipFile(src, "a") as zf:
                    zf.writestr("word/media/image1.png", img_bytes)
                env_ok = {
                    "STD_ANYDOC_URL": f"http://127.0.0.1:{port}",
                    "DOCX_OCR_CACHE_DIR": str(tmp / "cache"),
                    "DOCX_MEDIA_OCR": "1",
                }
                with mock.patch.dict(os.environ, env_ok, clear=False):
                    out = docx_inspect.inspect_docx(src, with_std_texts=True)
                self.assertEqual(out["stats"]["media_ocr_count"], 1)
                self.assertEqual(out["media_ocr"][0]["sha256"], img_sha)
                self.assertTrue(any("JGJ 46-2005" in t for t in out["standard_scan_texts"]))

                sock = socket.socket()
                sock.bind(("127.0.0.1", 0))
                closed_port = sock.getsockname()[1]
                sock.close()
                env_closed = {
                    "STD_ANYDOC_URL": f"http://127.0.0.1:{closed_port}",
                    "DOCX_OCR_CACHE_DIR": str(tmp / "cache2"),
                    "DOCX_MEDIA_OCR": "1",
                }
                with mock.patch.dict(os.environ, env_closed, clear=False):
                    out_skip = docx_inspect.inspect_docx(src, with_std_texts=True)
                self.assertEqual(out_skip["stats"]["media_ocr_count"], 0)
                self.assertNotIn("media_ocr", out_skip)
        finally:
            srv.shutdown()
            srv.server_close()


def _write_custom_docx(
    out_path: Path,
    body_xml: str,
    header_xml: str | None = None,
    styles_xml: str | None = None,
) -> None:
    ct_header = (
        '<Override PartName="/word/header1.xml" '
        'ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/>'
        if header_xml
        else ""
    )
    ct_styles = (
        '<Override PartName="/word/styles.xml" '
        'ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>'
        if styles_xml
        else ""
    )
    rel_header = (
        '<Relationship Id="rId1" '
        'Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" '
        'Target="header1.xml"/>'
        if header_xml
        else ""
    )
    rel_styles = (
        '<Relationship Id="rId3" '
        'Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" '
        'Target="styles.xml"/>'
        if styles_xml
        else ""
    )
    content_types = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  {ct_header}
  {ct_styles}
  <Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/>
</Types>"""
    rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"""
    doc_rels = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  {rel_header}
  {rel_styles}
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings" Target="settings.xml"/>
</Relationships>"""
    settings = f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:settings xmlns:w="{W_NS}"/>'
    doc = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="{W_NS}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <w:body>{body_xml}</w:body>
</w:document>"""
    with zipfile.ZipFile(out_path, "w", zipfile.ZIP_DEFLATED) as zf:
        zf.writestr("[Content_Types].xml", content_types)
        zf.writestr("_rels/.rels", rels)
        zf.writestr("word/_rels/document.xml.rels", doc_rels)
        zf.writestr("word/settings.xml", settings)
        if header_xml:
            zf.writestr("word/header1.xml", header_xml)
        if styles_xml:
            zf.writestr("word/styles.xml", styles_xml)
        zf.writestr("word/document.xml", doc)


if __name__ == "__main__":
    unittest.main(verbosity=2)
