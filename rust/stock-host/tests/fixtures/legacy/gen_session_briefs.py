"""Regenerate ``sources/session_briefs/`` — the per-market session briefs (``session_brief.v1``)
that ``ui.briefing.v1`` ``session_briefs`` reads (plan/UI.md §15 note 2026-09-27).

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-host/tests/fixtures/legacy/gen_session_briefs.py

The briefs are made by the real producer (``stockbot.analysis.session_brief.produce``) over the
synthetic world of ``tests/unit/test_session_brief.py`` (the same inputs the pytest checks), with
the deterministic stand-in LLM of that test — so the Rust goldens read exactly what the producer
writes. Writes only under ``sources/session_briefs`` next to this script (and a temporary directory
it removes); reads no repository data; nothing is fetched.

What the goldens see at ``now_a`` (2026-09-23T03:02Z = 12:02 KST):

* 국장 (session 2026-09-23): 장전 written while the LLM was down (explanation ``null`` + reason,
  stale — the open passed), 장중 produced and current (default phase);
* 미장 (session 2026-09-22 ET): 장전 · 장중 · 장마감 produced, 장마감 current (default);
* 통합 (session 2026-09-23): 장전 only — stale (the KR open passed) and still the default.
"""
from __future__ import annotations

import shutil
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[4]
sys.path[:0] = [str(REPO), str(REPO / "python")]

from tests.unit.test_session_brief import run  # noqa: E402


def _down(*_args):
    raise ConnectionError("ollama 연결 거부(생성기 — LLM 꺼짐 흉내)")


def main() -> int:
    target = HERE / "sources" / "session_briefs"
    with tempfile.TemporaryDirectory() as tmp:
        repo = Path(tmp)
        steps = [
            ("US", "PRE", "2026-09-22T13:00:00Z", None),
            ("US", "INTRADAY", "2026-09-22T16:00:00Z", None),
            ("US", "CLOSE", "2026-09-22T21:10:00Z", None),
            ("KR", "PRE", "2026-09-22T23:40:00Z", _down),
            ("ALL", "PRE", "2026-09-22T23:45:00Z", None),
            ("KR", "INTRADAY", "2026-09-23T02:00:00Z", None),
        ]
        for market, phase, now, chat in steps:
            kwargs = {"chat": chat} if chat else {}
            outcome = run(repo, market, phase, now, **kwargs)
            print(market, phase, outcome.status, outcome.path.relative_to(repo) if outcome.path else None)
            if outcome.path is None:
                raise SystemExit(f"{market} {phase}: nothing written ({outcome.status})")
        if target.exists():
            shutil.rmtree(target)
        shutil.copytree(repo / "data" / "state" / "session_briefs", target,
                        ignore=shutil.ignore_patterns(".*"))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
