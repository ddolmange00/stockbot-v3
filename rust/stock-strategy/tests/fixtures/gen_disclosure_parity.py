"""Regenerate ``disclosure_parity.json`` — the legacy disclosure verdicts that
``stock_strategy::disclosure`` must reproduce.

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-strategy/tests/fixtures/gen_disclosure_parity.py

Every legacy value comes from calling the real Python function; nothing is
re-implemented here:

* ``classify_disclosure`` — stockbot/markets/kr/signals/dart_disclosure.py
  (default ``DartSeverityParams``: block -70, warn -40, max_age_days 90)
* ``assess_recent_disclosures`` — the same module, with ``as_of``
* ``evaluate_news_invalidation`` — the legacy stockbot/position/news_invalidation.py (deleted in
  STR-25 (C); its verdict is frozen verbatim in ``news_invalidation_reference.py``), with
  the legacy default exit list (nine categories) and with the seven of
  ``STRATEGY.md`` §7-1 ⑤ (``malaise_categories`` narrowed, everything else
  default)

Inputs: ``disclosure_parity_titles.json`` (DART report names the
``acc_inputs.v1`` KR snapshots of 2026-09-28..10-02 held — every one naming a
category keyword or a reversal term and every 20th other one — plus curated
keyword and reversal cases; its ``source`` says so) and the window cases below.
Deterministic: re-running on an unchanged ``stockbot/`` rewrites the same bytes.

FROZEN (STR-25 sweep, 2026-10-04): the Python originals this generator called —
``stockbot.markets.kr.signals.dart_disclosure`` (with the sibling
``news_invalidation_reference.py``) — are not imported from HEAD any more: they were deleted or may
change without the golden following them, and the committed ``disclosure_parity.json`` is the golden
the Rust side is checked against. To regenerate, check revision ``f0d07dd6`` (the one that wrote the
committed bytes; re-run there on 2026-10-04 it rewrites them byte for byte) out into a scratch
worktree (``git worktree add <dir> f0d07dd6``) and run this file from that revision. This file keeps
the description of what each value came from; it imports nothing and no test runs it.
"""
from __future__ import annotations

import sys


def main() -> int:
    print(__doc__.strip().splitlines()[0] + " — FROZEN (STR-25 sweep); see the module docstring.",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
