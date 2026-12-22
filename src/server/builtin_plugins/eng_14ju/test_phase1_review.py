"""Offline integration checks. Run in v2-landing with Python unittest."""
import contextlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
PACKAGE = HERE.parents[4] / "agent-v5/packages/14ju-excavation-plan/2.1.31"
SCRIPTS = PACKAGE / "skills/v5-autonomous-engine/scripts"
sys.path[:0] = [str(HERE), str(SCRIPTS)]
import plan_orchestrator_bridge as bridge
import phase1_review as human


class TestReview(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.ws = Path(tmp.name)
        for folder in ("output/chapters", "work", "input"):
            (self.ws / folder).mkdir(parents=True)
        self.calls = []
        real = bridge._run_workunit

        def run(python, script, uid, ws, **kw):
            self.calls.append(uid)
            if uid == "confirm-card":
                return real(python, script, uid, ws, **kw)
            if uid == "context":
                (ws / "output/v5-ssot-bundle.json").write_text('{"spec":{}}')
                (ws / "work/spec.json").write_text("{}")
            elif uid.startswith("chapter-"):
                name = "support-process" if uid == "chapter-process" else uid[8:]
                human.chapters(ws, [name])[0].write_text("abc abc plan <!-- facts: F01 -->")
            return {"unit": uid}
        fake = patch.object(bridge, "_run_workunit", side_effect=run)
        fake.start()
        self.addCleanup(fake.stop)
        self.scope = {"industry":"municipal", "risk_level":"major", "confirmed_by":"manager"}
        self.payload = self.call("full", scope=self.scope)
        self.docs = human.chapters(self.ws, human.FIRST)

    def call(self, stage, request=None, scope=None):
        args = ["--package-dir", str(PACKAGE), "--workspace", str(self.ws), "--stage", stage]
        if scope is not None:
            args.extend(["--project-scope", json.dumps(scope)])
        if request is not None:
            path = self.ws / "request.json"
            path.write_text(json.dumps(request))
            args += ["--overrides-json", str(path)]
        stream = io.StringIO()
        with contextlib.redirect_stdout(stream):
            self.assertEqual(bridge.main(args), 0)
        return json.loads(stream.getvalue())

    def submit(self, stage="review", **data):
        rev = self.call("review")["review"]["revision"]
        return self.call(stage, {"reviewer":"engineer", "revision":rev, **data})

    def ready(self):
        path = self.ws / human.CARD
        card = human.read(path)
        for entry in card["entries"]:
            entry["required"] = False
            entry["status"] = "accepted"
        card["required_count"] = 0
        path.write_text(json.dumps(card))

    def test_pause(self):
        self.assertEqual(self.payload["status"], "awaiting_human_confirmation")
        self.assertGreater(len(self.payload["review"]["pending_fields"]), 0)
        self.assertTrue(Path(self.payload["confirm_card_path"]).is_file())
        self.assertEqual(tuple(self.calls), bridge.PHASE1_UNITS)
        for stage in ("phase2", "deliver"):
            with self.assertRaisesRegex(ValueError, "human review"):
                self.call(stage)
        with self.assertRaisesRegex(ValueError, "required fields"):
            self.submit("approve", approved=True)
        self.assertFalse(set(bridge.PHASE2_UNITS).intersection(self.calls))

    def test_scope_required_before_context(self):
        self.ws = self.ws / "fresh"
        self.calls.clear()
        self.assertEqual(self.call("full")["status"], "awaiting_project_scope")
        for change in ({"industry": "invalid"}, {"risk_level": "invalid"}, {"confirmed_by": " "}):
            with self.assertRaises(ValueError):
                self.call("phase1", scope={**self.scope, **change})
        self.assertEqual(self.calls, [])

    def test_scope_persists_across_resume(self):
        data = self.call("review")
        self.assertEqual(data["project_scope"], self.scope)
        self.assertIn("专家论证", data["review"]["review_checks"][-1])
        with self.assertRaisesRegex(ValueError, "重新编制"):
            self.call("full", scope={**self.scope, "industry":"transport"})
        self.assertEqual(self.call("review")["project_scope"], self.scope)

    def test_old_bundle_conflict(self):
        (self.ws / "output/v5-ssot-bundle.json").write_text('{"project_ir_v3":{"industry":"hydropower"}}')
        with self.assertRaisesRegex(ValueError, "冲突"):
            self.call("full")

    def test_rendered_scope(self):
        sys.path.insert(0, str(SCRIPTS.parent))
        from v5_engine.cards.domain_skeletons import render_domain_chapter
        from v5_engine.ir_schema import EngineeringProjectIR, SchemeDomain
        from project_scope import describe
        ir = EngineeringProjectIR(domain=SchemeDomain.D1_PIT_DEWATERING.value, industry="municipal")
        for level in ("normal", "high", "major"):
            label = describe({**self.scope, "risk_level":level})
            text = render_domain_chapter(ch_no=1, ir=ir, spec={"review_scope":label})
            self.assertIn(label, text)
            self.assertNotIn("通过专家组论证后", text)

    def test_industry_and_level(self):
        import project_scope
        import universal_shield_v3 as shield
        import v5_adapter_common as common
        import rag_v2_client
        from types import SimpleNamespace

        doc = SimpleNamespace(filename="水电站.docx", cover_title="水电站")
        with patch.dict(os.environ, {"RAG_V2_DOMAIN":"hydropower", "RAG_V2_DISABLED":""}):
            for industry in project_scope.INDUSTRIES:
                scope = {**self.scope, "industry":industry}
                self.assertEqual(shield._resolve_rag_v2_domain({"project_scope":scope}, doc), industry)
                with bridge._project_environment(scope), patch.object(rag_v2_client, "query_rag_v2", return_value={}) as query:
                    common._query_rag_v2_spear_enrichment("project", ["target"], set(), set())
                    self.assertEqual([c.kwargs["domain"] for c in query.call_args_list], [industry]*3)
                self.assertEqual(os.environ["RAG_V2_DOMAIN"], "hydropower")
        for level in ("normal", "high", "major"):
            text = project_scope.describe({**self.scope, "risk_level":level})
            self.assertEqual("专家论证" in text, level == "major")
            self.assertEqual("缺陷清单" in text, level != "normal")

    def test_direct_unit(self):
        for uid in ("chapter-process", "chapter-mandatory", "review-and-delivery"):
            with self.assertRaisesRegex(RuntimeError, "human review"):
                proc = subprocess.run([sys.executable, "-B", str(SCRIPTS/"run_workunit_v5.py"),
                                       "--workspace", str(self.ws), "--unit", uid, "--mode", "run"],
                                      capture_output=True, text=True, timeout=15)
                if proc.returncode:
                    raise RuntimeError(proc.stderr)

    def test_annotate_edit_resolve(self):
        self.ready()
        data = self.submit(chapter=3, quote="plan", comment="verify deadline", replacement="revised")
        note = data["review"]["notes"][0]
        self.assertIn("revised", self.docs[2].read_text())
        self.assertNotIn("deadline", self.docs[2].read_text())
        self.assertEqual(self.call("full")["review"]["open_count"], 1)
        self.assertIn("revised", self.docs[2].read_text())
        with self.assertRaisesRegex(ValueError, "Resolve comments"):
            self.submit("approve", approved=True)
        self.submit(resolve=note["id"], resolution="verified")
        self.submit("approve", approved=True)
        self.assertEqual(self.call("phase2")["status"], "phase2_ready")
        human.Review(self.ws).require(delivery=True)
        self.submit(chapter=1, quote="plan", replacement="new")
        self.submit("approve", approved=True)
        with self.assertRaisesRegex(ValueError, "Regenerate"):
            self.call("deliver")

    def test_stale_and_ambiguous(self):
        for text in ("missing", "abc", "F01"):
            with self.assertRaises(ValueError):
                self.submit(chapter=2, quote=text, replacement="new")
        self.submit(chapter=2, quote="plan", comment="new")
        with self.assertRaisesRegex(ValueError, "revision changed"):
            self.call("approve", dict(reviewer="x", revision=self.payload["review"]["revision"], approved=True))

    def test_external_edit(self):
        self.ready()
        self.submit("approve", approved=True)
        self.docs[0].write_text("revised directly")
        self.assertFalse(self.call("review")["review"]["approved"])
        self.submit("approve", approved=True)
        (self.ws/"work/spec.json").write_text('{"project_name":"other"}')
        with self.assertRaises(ValueError):
            self.call("phase2")

    def test_parameter_change(self):
        self.submit(chapter=2, quote="plan", replacement="manual")
        def apply(*args, **kwargs):
            self.docs[1].write_text("refreshed")
            return {"applied":{"result_status":"ok"}}
        with patch.object(bridge, "_apply_overrides", side_effect=apply):
            data = self.submit("apply_confirm", entries=[{"key":"crew_per_shift", "confirmed_value":12}])
        self.assertNotIn("crew_per_shift", data["review"]["pending_fields"])
        self.assertEqual(data["review"]["parameter_impacts"]["crew_per_shift"], [3, 5, 6, 8])
        self.assertEqual(data["review"]["rebuild_chapters"], list(range(4, 11)))
        old = self.ws / data["review"]["notes"][0]["original"]
        self.assertIn("manual", old.read_text())
        self.assertFalse(data["review"]["approved"])
        self.assertEqual(data["review"]["open_count"], 1)

    def test_failed_refresh(self):
        self.submit(chapter=1, quote="plan", replacement="manual")

        def fail(*args, **kwargs):
            self.docs[0].write_text("partial")
            raise RuntimeError("refresh failed")

        with patch.object(bridge, "_apply_overrides", side_effect=fail):
            with self.assertRaisesRegex(RuntimeError, "refresh failed"):
                self.submit("apply_confirm", entries=[{"key":"crew_per_shift", "confirmed_value":12}])
        self.assertIn("manual", self.docs[0].read_text())
        self.assertFalse(self.call("review")["review"]["approved"])

    def test_delivery_cannot_silently_rewrite(self):
        self.ready()
        self.submit("approve", approved=True)
        self.call("phase2")
        review = human.Review(self.ws)
        with review.protect_reviewed_chapters():
            self.docs[1].write_text("changed")
        current = self.call("review")["review"]
        self.assertFalse(current["approved"])
        self.assertIn("plan", (self.ws / current["notes"][0]["original"]).read_text())


if __name__ == "__main__":
    unittest.main()
