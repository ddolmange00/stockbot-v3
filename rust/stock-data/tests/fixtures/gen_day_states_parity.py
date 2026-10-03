"""Regenerate ``day_states_parity.json`` — the two partition reads of the daily ingest jobs that
``stock_data::bars_ingest::scan`` must reproduce:

* ``scripts/ops/ingest_daily.py`` ``day_states`` — per session: are the stock bars in the lake (a row or a
  stock-source ``coverage:`` marker; the benchmark's row and marker do not count), which instruments to
  fetch again (``MISSING`` markers without a row, plus — with an explicit universe — members with neither a
  row nor ``NO_TRADE``), is the benchmark bar there;
* ``scripts/ops/backfill_krx_board.py`` ``held_bars`` — ``ts_ns`` → instrument → its highest revision row
  (the first read of equal revisions).

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-data/tests/fixtures/gen_day_states_parity.py

Every value comes from calling those Python functions on a temporary lake committed through
``stockcore.lake_commit_bars``; the rows (in the lake's read order) and the lineage of each partition
are recorded so the Rust side decides from the same committed state. Deterministic.

FROZEN (CLEAN-4, 2026-10-04): the Python code this generator called (``ingest_daily.day_states`` and ``backfill_krx_board.held_bars``)
now delegates to its Rust port, so re-running it would record Rust against itself; the committed
``day_states_parity.json`` is the golden the Rust side is checked against and no longer changes. To regenerate,
check the revision that ran it out into a scratch worktree (``git worktree add <dir> 4abb5334``; the note once named aa350644, a pre-rebase copy of that commit no branch keeps — 4abb5334 re-run 2026-10-04 rewrites the committed bytes) and
run it there. This file keeps the description of what each value came from; it imports nothing.
"""
from __future__ import annotations

import sys


def main() -> int:
    print(__doc__.strip().splitlines()[0] + " — FROZEN (CLEAN-4); see the module docstring.",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
