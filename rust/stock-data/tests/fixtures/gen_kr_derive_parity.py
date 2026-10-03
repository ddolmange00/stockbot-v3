"""Regenerate ``kr_derive_parity.json`` — the two KR market-context derivations that
``stock_data::kr_derive`` must reproduce: the KOSPI 52-week new highs / new lows count
(``python/stockbot_io/derive/kr_highs_lows.py`` ``derive_rows``) and the KOSPI fear & greed index
(``python/stockbot_io/derive/kr_fear_greed.py`` ``derive``).

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-data/tests/fixtures/gen_kr_derive_parity.py

Every value comes from calling the real Python functions; nothing is re-implemented here. The
highs/lows scenarios commit a synthetic KR ``D1`` history into a temporary lake through
``stockcore.lake_commit_bars`` (so the derivation reads it the way the job does) and record, per
month partition, the rows and lineage the lake read back. The fear & greed scenarios are synthetic
``features`` rows over real XKRX sessions (gaps, late daily inputs, value-less rows, committed
versus incoming duplicates, live intraday rows). Session opens come from the exchange calendar and
are recorded beside each scenario. Floats are recorded as ``repr`` text so the Rust side compares
bit for bit. Deterministic: seeded generators, re-running on an unchanged tree rewrites the same
bytes.

FROZEN (STR-25 S6, 2026-10-04): the Python code this generator called (``derive/kr_highs_lows.py`` and ``derive/kr_fear_greed.py``)
now delegates to its Rust port, so re-running it would record Rust against itself; the committed
``kr_derive_parity.json`` is the golden the Rust side is checked against and no longer changes. To regenerate,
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
