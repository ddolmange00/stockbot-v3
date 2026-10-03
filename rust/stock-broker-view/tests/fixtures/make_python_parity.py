#!/usr/bin/env python3
"""Regenerates ``python_parity.json`` — the Python producer's own answers for the
inputs ``tests/parity.rs`` feeds the Rust port.

    <venv>/python rust/stock-broker-view/tests/fixtures/make_python_parity.py

Run from anywhere; it imports the repository's ``stockbot`` package and writes
only below a temporary directory and this fixture file. Every expected value
below comes from the Python functions the Toss poller and its consumer call
(``TossPositionSync.run``, ``write_daily_pnl_sample``, ``build_capital_snapshot``,
``detect_capital_flow``, ``record_capital_flow``, ``parse_toss_order``), never
from a hand-written literal.

FROZEN (STR-25 sweep, 2026-10-04): the Python originals this generator called — the Python Toss pair
``stockbot.integrations.toss.sync_positions`` and ``stockbot.portfolio.toss_account_ledger`` — the
first deleted in STR-25 S1 — are not imported from HEAD any more: they were deleted or may change
without the golden following them, and the committed ``python_parity.json`` is the golden the Rust
side is checked against. To regenerate, check revision ``fc28669f`` (the one that wrote the
committed bytes; re-run there on 2026-10-04 it rewrites them byte for byte) out into a scratch
worktree (``git worktree add <dir> fc28669f``) and run this file from that revision. This file keeps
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
