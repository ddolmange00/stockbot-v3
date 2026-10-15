#!/usr/bin/env python3
"""Checks the documents ``stock-analysis company-us --out <dir>`` wrote against the Python contract.

    C:\\stock\\venv-dev\\Scripts\\python.exe scripts\\ops\\check_company_us_docs.py <dir>

For every ``<dir>/<TICKER>.json``: ``parse_company_analysis`` (every shape, pin and cross-check of the
contract), ``analysis_id`` recomputed by the Python rule from the document's own content, and the sections
the assembler left UNSUPPORTED for want of a source (``NOT_ASSEMBLED``) counted. One line per document, a
summary line, exit 1 when a document fails the contract (the rehearsal step before the assembler replaces the
Python producer — contract map 2026-10-15 §4). Read-only; nothing is written.
"""
from __future__ import annotations

import json
import sys
from collections import Counter
from pathlib import Path

_ROOT = Path(__file__).resolve().parents[2]
if str(_ROOT) not in sys.path:
    sys.path.insert(0, str(_ROOT))

from stockbot.analysis.build_company_analysis import content_analysis_id  # noqa: E402
from stockbot.shared.contracts.company_analysis import parse_company_analysis  # noqa: E402

NOT_ASSEMBLED = "Rust 조립기가 아직 이 구획을 채우지 않음"


def check(path: Path) -> tuple[bool, str, list[str]]:
    raw = json.loads(path.read_text(encoding="utf-8"))
    try:
        parse_company_analysis(raw)
    except Exception as exc:  # the contract's own error class and anything it raises
        return False, f"contract: {type(exc).__name__}: {str(exc)[:200]}", []
    content = {k: v for k, v in raw.items() if k not in {"schema_version", "analysis_id", "reprocessing"}}
    if content_analysis_id(content) != raw.get("analysis_id"):
        return False, "analysis_id differs from the Python rule", []
    pending = [
        section.get("section", "?") for section in raw["evidence"]["sections"]
        if str(section.get("blank_reason") or "").startswith(NOT_ASSEMBLED)
    ]
    components = ((raw.get("us_research") or {}).get("components")) or []
    pending += [
        f"us_research.{c.get('key')}" for c in components
        if str(c.get("blank_reason") or "").startswith(NOT_ASSEMBLED)
    ]
    return True, "ok", pending


def main(argv: list[str]) -> int:
    if len(argv) != 1:
        print(__doc__.split("\n\n")[1].strip(), file=sys.stderr)
        return 2
    folder = Path(argv[0])
    failed = 0
    pending_counts: Counter[str] = Counter()
    paths = sorted(folder.glob("*.json"))
    for path in paths:
        ok, why, pending = check(path)
        failed += 0 if ok else 1
        pending_counts.update(pending)
        print(f"{path.stem}: {why}" + (f" · not assembled {len(pending)}" if pending else ""))
    print(json.dumps({"documents": len(paths), "failed": failed,
                      "not_assembled": dict(sorted(pending_counts.items()))}, ensure_ascii=False))
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
