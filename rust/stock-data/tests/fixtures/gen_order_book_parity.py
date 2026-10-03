"""Regenerate ``order_book_parity.json`` — the order-book imbalance (OBI) verdicts that
``stock_data::order_book`` must reproduce.

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-data/tests/fixtures/gen_order_book_parity.py

Every value comes from calling the real Python function
``stockbot/strategies/signals/flow_signals/order_book_imbalance.py`` ``compute_obi`` (and the
``ObiParams`` validation); nothing is re-implemented here. Floats are recorded as ``repr`` text
so the Rust side compares bit for bit. The books are integer share counts (what KIS publishes
in ``bidp_rsqn{i}``/``askp_rsqn{i}`` and ``H0STASP0``), plus the malformed sizes the Python
refuses. Deterministic: re-running on an unchanged ``stockbot/`` rewrites the same bytes.

FROZEN (STR-25 (C), 2026-10-03): the Python originals this generator called (``order_book_imbalance.compute_obi``) were
deleted once their Rust ports landed; the committed ``order_book_parity.json`` is the golden the Rust side is
checked against and no longer changes. To regenerate, check the revision that ran it out into a
scratch worktree (``git worktree add <dir> 66fb5049``; the note once named ebb0c16a, a pre-rebase copy of that commit no branch keeps — 66fb5049 re-run 2026-10-04 rewrites the committed bytes) and run it there. This file keeps the
description of what each value came from; it imports nothing.
"""
from __future__ import annotations

import sys


def main() -> int:
    print(__doc__.strip().splitlines()[0] + " — FROZEN (STR-25 (C)); see the module docstring.",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
