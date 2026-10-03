"""Regenerate ``bars_scan_parity.json`` — the partition scans the backfill jobs plan with, which
``stock_data::bars_ingest::scan`` must reproduce: ``scripts/ops/backfill_minute_bars.py``
``top_turnover`` and ``held_symbols``, ``scripts/ops/backfill_us_daily.py`` ``other_source_last``
and the held-bar map its commit builds (``(instrument_id, ts_ns) → source_id``).

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-data/tests/fixtures/gen_bars_scan_parity.py

Every value comes from calling the real Python functions on a temporary lake committed through
``stockcore.lake_commit_bars`` (several sources, revisions, qualities, a missing turnover, a
non-symbol id); the rows the lake reads back are recorded in read order, because read order decides
the ties (the first of equal revisions, the last row of a bar). Floats are recorded as ``repr``
text. Deterministic: re-running on an unchanged tree rewrites the same bytes.

FROZEN (STR-25 S6, 2026-10-04): the Python code this generator called (``backfill_minute_bars.top_turnover``/``held_symbols`` and ``backfill_us_daily.other_source_last``)
now delegates to its Rust port, so re-running it would record Rust against itself; the committed
``bars_scan_parity.json`` is the golden the Rust side is checked against and no longer changes. To regenerate,
check the revision that ran it out into a scratch worktree (``git worktree add <dir> e08421b3``; the note once named 2944ffd9, a pre-rebase copy of that commit no branch keeps — e08421b3 re-run 2026-10-04 rewrites the committed bytes) and
run it there. This file keeps the description of what each value came from; it imports nothing.
"""
from __future__ import annotations

import sys


def main() -> int:
    print(__doc__.strip().splitlines()[0] + " — FROZEN (STR-25 S6); see the module docstring.",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
