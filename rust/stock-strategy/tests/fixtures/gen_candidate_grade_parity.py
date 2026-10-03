"""Regenerate ``candidate_grade_parity.json`` — the legacy answers
``stock_data::screen`` and ``stock_strategy::candidate_grade`` are held to.

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-strategy/tests/fixtures/gen_candidate_grade_parity.py

Every legacy value comes from calling the real Python function; nothing is
re-implemented here:

* ``compute_trend_template`` — stockbot/strategies/signals/specialists/trend_template.py
* ``compute_trend_state`` — stockbot/strategies/signals/specialists/trend_state.py
* ``compute_weighted_return`` / ``compute_rs_ratings`` — stockbot/strategies/signals/factors/rs_rating.py
* ``compute_screener_cohorts(context=…, death_receipts=True)`` —
  stockbot/strategies/ranking/screeners.py, all 13 screeners with the numeric
  context (turnover floor, market-cap cap)
* ``score_playbook`` — stockbot/strategies/ranking/playbook_score.py, with the
  ``S04_swing_breakout`` axes, all eight (``sector_rs`` included since the
  runner has a sector RS producer, STR-25 2-E), the sector axis fed by
  ``sector_rs_vote`` (stockbot/strategies/signals/enrich/momentum.py) of a
  ``SectorRsSignal``
* ``SectorRsLookup`` — stockbot/market_data/sector_rs.py, read through
  ``sector_rs_vote`` (KR) and ``us_scan._build_sector_rs_pctiles`` (US) over
  small cross-sections (the percentile and tag each member carries)

Bars are whole KRW from a seeded integer walk, so every legacy float sum of
closes is exact. Deterministic: re-running on an unchanged ``stockbot/``
rewrites the same bytes.

FROZEN (STR-25 sweep, 2026-10-04): the Python originals this generator called — the grade producers
(``screeners``, ``playbook_score``, ``rs_rating``, ``trend_template``) and
``stockbot.strategies.us_scan`` (deleted in STR-25 S4) — are not imported from HEAD any more: they
were deleted or may change without the golden following them, and the committed
``candidate_grade_parity.json`` is the golden the Rust side is checked against. To regenerate, check
revision ``23b51243`` (the one that wrote the committed bytes; re-run there on 2026-10-04 it
rewrites them byte for byte) out into a scratch worktree (``git worktree add <dir> 23b51243``) and
run this file from that revision. This file keeps the description of what each value came from; it
imports nothing and no test runs it.
"""
from __future__ import annotations

import sys


def main() -> int:
    print(__doc__.strip().splitlines()[0] + " — FROZEN (STR-25 sweep); see the module docstring.",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
