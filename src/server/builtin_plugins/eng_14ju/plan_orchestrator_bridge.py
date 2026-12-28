#!/usr/bin/env python3
"""Two-phase 10-chapter engineering plan orchestrator bridge for quickAgent `十四局工程.生成十章方案`.

Encapsulates 14ju-excavation-plan/2.1.31 (Phase 1 Ch1~3 + Confirm Card -> Phase 2 Ch4~10 ->
review-and-delivery + Shield V3 hard veto gate + zero-Docker host LibreOffice 3-round TOC refresh)
so quickAgent (9002) can complete the entire危大工程 workflow natively without old 8080 or Docker.
"""
from __future__ import annotations

import argparse
from contextlib import contextmanager
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path
from typing import Any


DEFAULT_PACKAGE_DIR = Path("/home/sunsun/work/v2-landing/agent-v5/packages/14ju-excavation-plan/2.1.31")
DEFAULT_DELIVERY_SCRIPT = Path("/home/sunsun/work/v2-landing/agent-v5/skills/document-renderer/scripts/delivery.py")

PHASE1_UNITS = ("context", "confirm-card", "chapter-overview", "chapter-basis", "chapter-construction-plan")
PHASE2_UNITS = (
    "chapter-process",
    "chapter-guarantee",
    "chapter-management",
    "chapter-acceptance",
    "chapter-emergency",
    "chapter-drawings",
    "chapter-mandatory",
)


def _resolve_package_dir(explicit: str | None) -> Path:
    candidates = []
    if explicit and explicit.strip():
        candidates.append(Path(explicit.strip()))
    env_dir = os.environ.get("ENG_14JU_PACKAGE_DIR", "").strip()
    if env_dir:
        candidates.append(Path(env_dir))
    candidates.append(DEFAULT_PACKAGE_DIR)
    for c in candidates:
        if (c / "skills" / "v5-autonomous-engine" / "scripts" / "run_workunit_v5.py").is_file():
            return c.resolve()
    raise FileNotFoundError(
        "2.1.31 package directory not found (checked --package-dir, ENG_14JU_PACKAGE_DIR, and default)"
    )


def _resolve_delivery_script(explicit: str | None, package_dir: Path) -> Path:
    candidates = []
    if explicit and explicit.strip():
        candidates.append(Path(explicit.strip()))
    env_sc = os.environ.get("DOCUMENT_RENDERER_SCRIPT", "").strip()
    if env_sc:
        candidates.append(Path(env_sc))
    candidates.append(package_dir.parents[2] / "skills" / "document-renderer" / "scripts" / "delivery.py")
    candidates.append(DEFAULT_DELIVERY_SCRIPT)
    for c in candidates:
        if c.is_file():
            return c.resolve()
    raise FileNotFoundError("document-renderer scripts/delivery.py not found")


def _run_workunit(
    python_exe: str,
    run_script: Path,
    unit_id: str,
    workspace: Path,
    *,
    mode: str = "run",
    timeout_secs: int = 300,
) -> dict[str, Any]:
    env = dict(os.environ)
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    cmd = [
        python_exe,
        "-B",
        str(run_script),
        "--unit",
        unit_id,
        "--workspace",
        str(workspace),
        "--input-dir",
        "input",
        "--work-dir",
        "work",
        "--output-dir",
        "output",
        "--mode",
        mode,
    ]
    t0 = time.perf_counter()
    proc = subprocess.run(cmd, cwd=str(workspace), env=env, capture_output=True, text=True, timeout=timeout_secs)
    elapsed = round(time.perf_counter() - t0, 3)
    stdout = (proc.stdout or "").strip()
    stderr = (proc.stderr or "").strip()
    parsed: Any = None
    if stdout:
        try:
            parsed = json.loads(stdout)
        except json.JSONDecodeError:
            last_brace = stdout.rfind("{")
            if last_brace != -1:
                try:
                    parsed = json.loads(stdout[last_brace:])
                except json.JSONDecodeError:
                    parsed = None
    if proc.returncode != 0:
        raise RuntimeError(
            f"workUnit `{unit_id}` failed (rc={proc.returncode}, {elapsed}s): {(stderr or stdout)[-800:]}"
        )
    return {"unit": unit_id, "returncode": proc.returncode, "elapsed_s": elapsed, "result": parsed}


def _apply_overrides(
    python_exe: str,
    package_dir: Path,
    workspace: Path,
    overrides_path: Path,
    *,
    timeout_secs: int = 180,
) -> dict[str, Any]:
    apply_script = package_dir / "skills" / "v5-autonomous-engine" / "scripts" / "apply_confirm_card.py"
    if not apply_script.is_file():
        raise FileNotFoundError(f"apply_confirm_card.py missing at {apply_script}")
    raw_obj = json.loads(overrides_path.read_text(encoding="utf-8"))
    if isinstance(raw_obj, dict) and "entries" not in raw_obj:
        card_payload = {
            "entries": [
                {"key": str(k), "confirmed_value": v}
                for k, v in raw_obj.items()
                if v is not None
            ]
        }
        card_path = workspace / "work" / "quickagent_confirm_card.json"
        card_path.parent.mkdir(parents=True, exist_ok=True)
        card_path.write_text(json.dumps(card_payload, ensure_ascii=False, indent=2), encoding="utf-8")
    else:
        card_path = overrides_path
    env = dict(os.environ)
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    cmd = [
        python_exe,
        "-B",
        str(apply_script),
        "--workspace",
        str(workspace),
        "--card",
        str(card_path),
    ]
    t0 = time.perf_counter()
    proc = subprocess.run(cmd, cwd=str(workspace), env=env, capture_output=True, text=True, timeout=timeout_secs)
    elapsed = round(time.perf_counter() - t0, 3)
    stdout = (proc.stdout or "").strip()
    stderr = (proc.stderr or "").strip()
    if proc.returncode != 0:
        raise RuntimeError(f"apply_confirm_card failed (rc={proc.returncode}): {(stderr or stdout)[-800:]}")
    try:
        data = json.loads(stdout)
    except json.JSONDecodeError:
        data = {"raw_stdout": stdout[-500:]}
    return {"elapsed_s": elapsed, "applied": data}


def _render_docx_with_toc_refresh(
    delivery_script: Path,
    workspace: Path,
    *,
    toc_rounds: int = 3,
    skip_toc_refresh: bool = False,
) -> dict[str, Any]:
    for extra_bin in ("/opt/agent-joint-runtime", "/usr/local/bin", "/usr/bin"):
        if os.path.isdir(extra_bin) and extra_bin not in os.environ.get("PATH", "").split(":"):
            os.environ["PATH"] = f"{extra_bin}:{os.environ.get('PATH', '')}"
    output_dir = workspace / "output"
    work_dir = workspace / "work"
    req_path = output_dir / "delivery-request.json"
    plan_path = output_dir / "delivery-plan.json"
    if not req_path.is_file() or not plan_path.is_file():
        raise FileNotFoundError(
            f"delivery-request.json or delivery-plan.json missing under {output_dir} (run review-and-delivery first)"
        )

    scripts_dir = str(delivery_script.parent)
    if scripts_dir not in sys.path:
        sys.path.insert(0, scripts_dir)
    import delivery  # type: ignore  # noqa: PLC0415

    att_dir = work_dir / f"quickagent-deliver-{int(time.time() * 1000)}"
    att_dir.mkdir(parents=True, exist_ok=True)
    request, root, _ = delivery.load_request(req_path)
    parsed, inv = delivery.parse_inputs(request, root)
    plan = delivery.validate_plan(request, delivery.read_json(plan_path), inv, root)
    manifest = delivery.render_document(request, root, plan, parsed, att_dir)

    docx_att = att_dir / "document.docx"
    pdf_out = output_dir / "draft.pdf"
    toc_summary: dict[str, Any]
    if not skip_toc_refresh and delivery._libreoffice_writer_available():
        toc_summary = delivery.refresh_toc_three_rounds(
            docx_att,
            max_rounds=toc_rounds,
            work_dir=att_dir / "toc-refresh",
            pdf_out=pdf_out,
            manifest=manifest,
        )
    else:
        ooxml_chk = delivery.verify_docx_ooxml_and_headers(docx_att)
        toc_summary = {
            "status": "skipped",
            "reason": "skip_toc_refresh requested" if skip_toc_refresh else "libreoffice-writer unavailable",
            "ooxmlVerification": ooxml_chk,
        }

    draft_docx = output_dir / "draft.docx"
    shutil.copy2(docx_att, draft_docx)
    return {
        "draft_docx": str(draft_docx),
        "draft_pdf": str(pdf_out) if pdf_out.is_file() else None,
        "toc_refresh": toc_summary,
    }


def _run_shield_v3_gate(package_dir: Path, workspace: Path, draft_docx: Path) -> dict[str, Any]:
    engine_root = package_dir / "skills" / "v5-autonomous-engine"
    for p in (str(engine_root / "tools"), str(engine_root / "scripts"), str(engine_root)):
        if p in sys.path:
            sys.path.remove(p)
        sys.path.insert(0, p)
    mod_existing = sys.modules.get("v5_engine")
    if mod_existing is not None and not hasattr(mod_existing, "__path__"):
        sys.modules.pop("v5_engine", None)
    from v5_engine.gates import run_shield_v3_veto_checks  # type: ignore  # noqa: PLC0415

    spec_path = workspace / "work" / "spec.json"
    spec = json.loads(spec_path.read_text(encoding="utf-8")) if spec_path.is_file() else {}
    chapters_text: dict[str, str] = {}
    ch_dir = workspace / "output" / "chapters"
    if ch_dir.is_dir():
        for md_p in sorted(ch_dir.glob("*.md")):
            chapters_text[md_p.stem] = md_p.read_text(encoding="utf-8")

    report = run_shield_v3_veto_checks(chapters_text, ir_dict=spec, docx_path=draft_docx)
    out_audit = workspace / "work" / "shield-v3-final-docx-audit.json"
    out_audit.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    hard_vetoes = list(report.get("hard_vetoes") or [])
    if hard_vetoes:
        summary = "; ".join(f"{v.get('rule_id')}: {v.get('title')}" for v in hard_vetoes[:5])
        raise RuntimeError(f"SHIELD_V3_HARD_VETO_BLOCKED (fail-closed): {summary}")
    return {
        "passed": bool(report.get("passed")),
        "hard_vetoes_count": len(hard_vetoes),
        "advisories_count": len(report.get("advisories") or []),
        "audit_path": str(out_audit),
    }


@contextmanager
def _project_environment(scope):
    values = {"PLAN_PROJECT_SCOPE": json.dumps(scope), "RAG_V2_DOMAIN": scope["industry"]}
    old = {key: os.environ.get(key) for key in values}
    os.environ.update(values)
    try:
        yield
    finally:
        for key, value in old.items():
            if value is None:
                os.environ.pop(key, None)
            else:
                os.environ[key] = value


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="quickAgent two-phase engineering plan builder & deliverer")
    parser.add_argument("--workspace", required=True, help="Plan workspace directory (contains input/, work/, output/)")
    parser.add_argument(
        "--stage",
        choices=["check", "phase1", "review", "apply_confirm", "approve", "phase2", "deliver", "full"],
        default="full",
        help="Execution stage",
    )
    parser.add_argument("--package-dir", default=None, help="Path to 14ju-excavation-plan/2.1.31 package")
    parser.add_argument("--project-scope")
    parser.add_argument("--delivery-script", default=None, help="Path to skills/document-renderer/scripts/delivery.py")
    parser.add_argument("--overrides-json", default=None, help="Optional path to chief-engineer overrides JSON for confirm-card lock")
    parser.add_argument("--toc-rounds", type=int, default=3, help="Max host LibreOffice TOC refresh rounds (default: 3)")
    parser.add_argument("--skip-toc-refresh", action="store_true", help="Skip LibreOffice TOC refresh")
    parser.add_argument("--timeout", type=int, default=300, help="Per-unit timeout seconds")
    args = parser.parse_args(argv)

    workspace = Path(args.workspace).resolve()
    workspace.mkdir(parents=True, exist_ok=True)
    for sub in ("input", "work", "output"):
        (workspace / sub).mkdir(parents=True, exist_ok=True)

    package_dir = _resolve_package_dir(args.package_dir)
    delivery_script = _resolve_delivery_script(args.delivery_script, package_dir)
    run_script = package_dir / "skills" / "v5-autonomous-engine" / "scripts" / "run_workunit_v5.py"
    python_exe = sys.executable

    t0 = time.perf_counter()
    executed_units: list[dict[str, Any]] = []

    if args.stage == "check":
        for uid in (*PHASE1_UNITS, *PHASE2_UNITS, "review-and-delivery"):
            executed_units.append(_run_workunit(python_exe, run_script, uid, workspace, mode="check", timeout_secs=60))
        payload = {
            "ok": True,
            "stage": "check",
            "workspace": str(workspace),
            "package_dir": str(package_dir),
            "delivery_script": str(delivery_script),
            "units_checked": len(executed_units),
            "elapsed_s": round(time.perf_counter() - t0, 3),
        }
        print(json.dumps(payload, ensure_ascii=False))
        return 0

    sys.path.insert(0, str(run_script.parent))
    import phase1_review as human
    import project_scope as project

    with human.exclusive(workspace):
        path = workspace / "work/project-scope.json"
        existing = project.validate(human.read(path)) if path.exists() else None
        selected = project.load_scope(args.project_scope) if args.project_scope is not None else existing
        if not selected:
            print(json.dumps({"ok": False, "status": "awaiting_project_scope",
                              "required": ["industry", "risk_level", "confirmed_by"]}))
            return 0
        if existing and selected != existing:
            raise ValueError("行业、等级或确认人变化，请在新工作区重新编制，保留本版人工审阅记录")
        if not existing:
            human.check_existing_scope(workspace, selected)
            human.write(path, json.dumps(selected, ensure_ascii=False))
        with _project_environment(selected):
            return _advance(args, workspace, package_dir, delivery_script, run_script, human, t0)


def _advance(args, workspace, package_dir, delivery_script, run_script, human, t0):
    python_exe = sys.executable
    executed_units = []
    confirm_applied = delivery_out = shield_gate_out = None
    if args.overrides_json and args.stage not in ("review", "apply_confirm", "approve"):
        raise ValueError("Use review, apply_confirm or approve to submit changes separately")
    if args.stage in ("phase1", "full") and not (workspace / human.STATE).exists():
        present = [p.is_file() for p in human.chapters(workspace, human.FIRST)]
        if any(present) and not (workspace / "output/v5-ssot-bundle.json").is_file():
            raise ValueError("Existing chapters lack the project bundle. Restore it before resuming.")
        for uid in PHASE1_UNITS:
            if uid == "context" and any(present):
                continue
            if uid == "confirm-card" and any(present) and (workspace / human.CARD).is_file():
                continue
            if uid.startswith("chapter-") and present[human.FIRST.index(uid[8:])]:
                continue
            executed_units.append(
                _run_workunit(python_exe, run_script, uid, workspace, mode="run", timeout_secs=args.timeout)
            )

    review = human.Review(workspace)
    request = human.read(Path(args.overrides_json)) if args.overrides_json else None
    if args.stage == "review" and args.overrides_json:
        review.review(request)
    elif args.stage == "approve":
        review.approve(request)
    elif args.stage == "apply_confirm":
        def refresh(values):
            card = workspace / "work" / "review-values.json"
            human.write(card, json.dumps(values, ensure_ascii=False))
            applied = _apply_overrides(python_exe, package_dir, workspace, card, timeout_secs=args.timeout)
            if applied["applied"].get("result_status") != "ok":
                raise ValueError("Parameter refresh did not complete")
            executed_units.append(_run_workunit(python_exe, run_script, "confirm-card", workspace,
                                                mode="run", timeout_secs=args.timeout))
            return applied

        confirm_applied = review.parameters(request, refresh)

    approved = review.summary()["approved"]
    advance = args.stage == "full" and approved
    if args.stage == "phase2" or (advance and not review.state["generated"]):
        review.require()
        review.state["generated"] = None
        review.persist()

        for uid in PHASE2_UNITS:
            review.require()
            executed_units.append(
                _run_workunit(python_exe, run_script, uid, workspace, mode="run", timeout_secs=args.timeout)
            )
        review.require()
        review.state["generated"] = review.later_hash()
        review.state["parameter_impacts"] = {}
        review.persist()

    if args.stage == "deliver" or advance:
        review.require(delivery=True)
        with review.protect_reviewed_chapters():
            executed_units.append(
                _run_workunit(python_exe, run_script, "review-and-delivery", workspace, mode="run", timeout_secs=args.timeout)
            )
        review.require(delivery=True)
        delivery_out = _render_docx_with_toc_refresh(
            delivery_script,
            workspace,
            toc_rounds=args.toc_rounds,
            skip_toc_refresh=args.skip_toc_refresh,
        )
        shield_gate_out = _run_shield_v3_gate(package_dir, workspace, Path(delivery_out["draft_docx"]))

    confirm_card_path = workspace / human.CARD
    gate_report_path = workspace / "work" / "v5-gate-report.json"
    gate_report = json.loads(gate_report_path.read_text(encoding="utf-8")) if gate_report_path.is_file() else None

    result = {
        "ok": True,
        "stage": args.stage,
        "workspace": str(workspace),
        "package_dir": str(package_dir),
        "delivery_script": str(delivery_script),
        "elapsed_s": round(time.perf_counter() - t0, 3),
        "units_executed": executed_units,
        "status": ("awaiting_human_confirmation" if not approved else
                   "draft_ready" if delivery_out else "phase2_ready" if review.state["generated"]
                   else "phase1_approved"),
        "review": review.summary(),
        "project_scope": review.scope,
        "confirm_card_path": str(confirm_card_path) if confirm_card_path.is_file() else None,
        "confirm_applied": confirm_applied,
        "v5_gate_ok": bool(gate_report.get("ok")) if isinstance(gate_report, dict) else None,
        "v5_gate_report_path": str(gate_report_path) if gate_report_path.is_file() else None,
        "delivery": delivery_out,
        "shield_v3_gate": shield_gate_out,
        "professionalApproval": False,
    }
    print(json.dumps(result, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
