#!/usr/bin/env python3
"""Read-only 3-stage CONSTORY-CHECKER cross-chapter contradiction auditor (`arXiv:2603.05890`).

Stage 1 (deterministic Python): extracts headings, structured table rows, and entity/scope/elevation/schedule
claims with exact `{file, line, text}` provenance across assembled chapters.
Stage 2+3 (1 focused read-only LLM pass): pairs potentially conflicting spans against the authoritative
`shared_facts.json` (`equipment_ledger` + `scope_matrix` + `conflicts`) and outputs exact quote-backed
evidence chains. NEVER edits prose directly (prevents flattening genuine source conflicts).

Python 3.7+ compatible. Zero hardcoded project names, equipment names, or standard codes.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Any, Dict, List

SCRIPT_DIR = Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import run_ch4_v11_ab as base_runner  # noqa: E402

CLAIM_SIGNAL_RE = re.compile(
    r"(\d+(?:\.\d+)?\s*(?:m³/h|m3/h|m²|㎡|m³|mm|cm|m|kW|kPa|MPa|t/㎡|t|台|套|根|条|只|块|个|人|d|天|V|Hz))"
    r"|(?:界区|业主负责|本标|负责施工|由.+负责|待核|待设计确认)"
)


def extract_claims(chapters_dir: Path, max_lines_per_file: int = 0) -> List[Dict[str, Any]]:
    """Deterministically extract compact claim spans with file & line provenance across all chapters."""
    files = [fp for fp in sorted(chapters_dir.glob("*.md")) if re.match(r"^\d{2}-", fp.name)]
    if not files:
        return []
    per_file = max_lines_per_file if max_lines_per_file > 0 else max(45, min(120, 520 // len(files)))
    out: List[Dict[str, Any]] = []
    for fp in files:
        lines = fp.read_text(encoding="utf-8", errors="ignore").splitlines()
        kept = 0
        for ln_no, raw in enumerate(lines, 1):
            st = raw.strip()
            if not st or set(st.replace("|", "")) <= set("-: "):
                continue
            if st.startswith("#") or (st.startswith("|") and CLAIM_SIGNAL_RE.search(st)) or (
                not st.startswith("|") and len(st) <= 220 and CLAIM_SIGNAL_RE.search(st)
            ):
                out.append({"file": fp.name, "line": ln_no, "text": st[:180]})
                kept += 1
                if kept >= per_file:
                    break
    return out


def _extract_json(raw: str) -> Dict[str, Any]:
    s = raw.strip()
    m = re.search(r"```(?:json)?\s*(\{.*?\})\s*```", s, re.S)
    if m:
        s = m.group(1)
    elif not s.startswith("{"):
        i = s.find("{")
        j = s.rfind("}")
        if i != -1 and j != -1 and j > i:
            s = s[i : j + 1]
    return json.loads(s)


def run_cross_audit(
    chapters_dir: Path,
    shared_facts_path: Path,
    out_dir: Path,
    base_url: str,
    api_key: str,
    model: str,
) -> Dict[str, Any]:
    """Run read-only 3-stage cross-chapter contradiction detection and save JSON + Markdown report."""
    sf: Dict[str, Any] = {}
    if shared_facts_path and shared_facts_path.is_file():
        try:
            sf = json.loads(shared_facts_path.read_text(encoding="utf-8"))
        except Exception:
            sf = {}
    claims = extract_claims(chapters_dir)
    if not claims:
        return {"ok": True, "contradictions": [], "claims_scanned": 0}

    sys_p = (
        "你是总工级施工方案跨章节一致性审查专家（CONSTORY-CHECKER 只读模式，严禁改稿）。\n"
        "请对照「权威台账（facts/equipment_ledger/scope_matrix/conflicts）」和各章带行号摘录，"
        "按类别成对碰撞检测**真正互斥的硬矛盾**（不要把同一参数的正常补充说明误判为冲突）：\n"
        "1. scope（界区/责任冲突：例如某章写土建/接地由业主负责，另一章又写由本标施工）\n"
        "2. equipment（设备名/站别/台数冲突：例如不同功能设备凑总数、待核被擅自写死成确定台数、永久设备混入施工机械或材料表）\n"
        "3. geometry（标高/池深/尺寸冲突）\n"
        "4. schedule（总工期/起止日期/节点冲突）\n"
        "5. terminology（强度等级/水质指标/禁用词冲突）\n"
        "只输出一个合法 JSON 对象：\n"
        "{\n"
        '  "contradictions": [{"category": "scope|equipment|geometry|schedule|terminology", '
        '"severity": "严重|重要|一般", '
        '"claim_a": {"file": "文件名", "line": 行号整数, "quote": "原文短引"}, '
        '"claim_b": {"file": "文件名", "line": 行号整数, "quote": "原文短引"}, '
        '"reasoning": "为何两处互斥（≤80字）"}]\n'
        "}\n"
        "无硬矛盾时返回空数组；每条必须引用真实文件名与行号，严禁编造。"
    )
    ledger_txt = json.dumps(
        {
            "facts": (sf.get("facts") or [])[:20],
            "equipment_ledger": (sf.get("equipment_ledger") or [])[:30],
            "scope_matrix": (sf.get("scope_matrix") or [])[:12],
            "conflicts": (sf.get("conflicts") or [])[:12],
        },
        ensure_ascii=False,
    )[:8000]
    claims_txt = "\n".join(f"[{c['file']}:L{c['line']}] {c['text']}" for c in claims)[:48000]
    user_p = f"## 权威锁定台账\n{ledger_txt}\n\n## 各章带行号断言摘录（共 {len(claims)} 条）\n{claims_txt}\n"

    last_exc: Any = None
    for attempt in range(2):
        try:
            raw, usage = base_runner.call_llm(
                base_url, api_key, model, sys_p, user_p, max_tokens=24576, temperature=0.1, timeout=240, json_mode=True
            )
            obj = _extract_json(raw)
            contras = [c for c in (obj.get("contradictions") or []) if isinstance(c, dict) and c.get("claim_a") and c.get("claim_b")]
            report = {
                "ok": len([c for c in contras if c.get("severity") == "严重"]) == 0,
                "claims_scanned": len(claims),
                "contradictions_count": len(contras),
                "severe_count": sum(1 for c in contras if c.get("severity") == "严重"),
                "contradictions": contras,
                "elapsed_s": usage.get("elapsed_s"),
                "attempt": attempt + 1,
            }
            last_exc = None
            break
        except Exception as exc:
            last_exc = exc
            print(f"[CROSS_AUDIT_RETRY] attempt={attempt + 1} err={exc}", flush=True)
    if last_exc is not None:
        report = {"ok": False, "claims_scanned": len(claims), "contradictions": [], "error": str(last_exc)}

    out_dir.mkdir(parents=True, exist_ok=True)
    (out_dir / "cross_chapter_audit.json").write_text(
        json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    md_lines = [
        "# 跨章节一致性只读审计报告（CONSTORY-CHECKER）",
        "",
        f"- 扫描断言数：{report.get('claims_scanned', 0)}",
        f"- 检出矛盾数：{report.get('contradictions_count', 0)}（严重：{report.get('severe_count', 0)}）",
        "",
    ]
    for i, c in enumerate(report.get("contradictions") or [], 1):
        ca = c.get("claim_a") or {}
        cb = c.get("claim_b") or {}
        md_lines.append(
            f"{i}. **[{c.get('severity', '重要')}｜{c.get('category', '')}]** {c.get('reasoning', '')}\n"
            f"   - A：`{ca.get('file')}:L{ca.get('line')}` — {ca.get('quote', '')}\n"
            f"   - B：`{cb.get('file')}:L{cb.get('line')}` — {cb.get('quote', '')}"
        )
    if not report.get("contradictions"):
        md_lines.append("（未检出硬矛盾）")
    (out_dir / "cross_chapter_audit.md").write_text("\n".join(md_lines) + "\n", encoding="utf-8")
    return report


def main() -> int:
    ap = argparse.ArgumentParser(description="Run read-only CONSTORY-CHECKER cross-chapter contradiction audit.")
    ap.add_argument("--chapters-dir", required=True)
    ap.add_argument("--shared-facts", default="")
    ap.add_argument("--out-dir", required=True)
    ap.add_argument("--config-dir", default="/home/user10/v2-deploy/quickagent-web/isolated/config")
    args = ap.parse_args()
    base_url, api_key, model = base_runner.load_provider(Path(args.config_dir))
    rep = run_cross_audit(
        Path(args.chapters_dir),
        Path(args.shared_facts) if args.shared_facts else Path(""),
        Path(args.out_dir),
        base_url,
        api_key,
        model,
    )
    print(json.dumps(rep, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
