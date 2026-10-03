"""Regenerate ``screen_engines_parity.json`` — the legacy daily engine layer
that ``stock_data::screen::engines`` (and the confluence / scan-bar helpers it
feeds) must reproduce.

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-data/tests/fixtures/gen_screen_engines_parity.py

Every legacy value comes from calling the real Python function; nothing is
re-implemented here:

* the engine adapters of ``stockbot/strategies/signals/specialists/adapters/``
  (``vcp_engine`` … ``limit_up_engine``) on a duck-typed candidate carrying
  ``completed_daily_history`` — their ``votes`` and ``key_levels``
  ``support`` / ``resistance``;
* ``compute_level_confluence`` — stockbot/structure/producers/level_confluence.py
  over the engines' ``support`` (and ``resistance``) levels at the scan bar's
  close and ATR, as ``candidate_ranker._tag_confluence_cohorts`` calls it;
* the scan bar of ``krx_bar_provider._build_bar`` (the last 25 sessions:
  ``wilder_atr(series, 14)``, RVOL over the 20 before the last) and
  ``classify`` (candidate_type_classifier.py) on the ``ScoutResult`` whose
  ``level_proximity_score`` is ``round(_level_proximity_score(bar), 2)``;
* ``compute_close_strength`` (flow_signals/close_strength.py).

Series are seeded regime-switching paths, KR whole-won (scale 0) and a
US-style four-decimal set (scale 4, Python receives ``raw / 10_000``), judged
at many as-of bars so the detectors meet patterns nobody placed by hand.
Deterministic: re-running on an unchanged ``stockbot/`` rewrites the same bytes.

FROZEN (STR-25 sweep, 2026-10-04): the Python originals this generator called — the KR screen
engines (``specialists``, ``cheap_scout_runner``, ``candidate_type_classifier``, ``close_strength``,
``level_confluence``) — are not imported from HEAD any more: they were deleted or may change without
the golden following them, and the committed ``screen_engines_parity.json`` is the golden the Rust
side is checked against. To regenerate, check revision ``d4daf073`` (the one that wrote the
committed bytes; re-run there on 2026-10-04 it rewrites them byte for byte) out into a scratch
worktree (``git worktree add <dir> d4daf073``) and run this file from that revision. This file keeps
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
