"""Regenerate ``swing_ladder_parity.json`` — the legacy starter-and-ladder
answers ``stock_strategy::swing_ladder`` is held to.

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-strategy/tests/fixtures/gen_swing_ladder_parity.py

Every legacy value comes from calling the real Python function; nothing is
re-implemented here:

* ``place_dynamic_ladder`` — stockbot/scenario/trade_plan.py (default k1/k2/k3,
  retrace 0.59/0.67, min gap 0.25 ATR, no situation split)
* ``build_loose_tranche_plan`` — stockbot/entry/loose_entry.py (the starter and
  later-tranche quantities; it calls ``tranche_plan.build_tranche_plan``)
* ``decide_loose_entry`` — stockbot/entry/loose_entry.py (default
  ``LooseEntryParams``: grades A/B, first tranche 1/3)

Prices are whole KRW so every legacy float is exact to well under one
millionth. Deterministic: re-running on an unchanged ``stockbot/`` rewrites the
same bytes.

FROZEN (STR-25 sweep, 2026-10-04): the Python originals this generator called —
``stockbot.entry.loose_entry`` (deleted in the STR-25 sweep) and ``scenario.trade_plan`` — are not
imported from HEAD any more: they were deleted or may change without the golden following them, and
the committed ``swing_ladder_parity.json`` is the golden the Rust side is checked against. To
regenerate, check revision ``435e2669`` (the one that wrote the committed bytes; re-run there on
2026-10-04 it rewrites them byte for byte) out into a scratch worktree (``git worktree add <dir>
435e2669``) and run this file from that revision. This file keeps the description of what each value
came from; it imports nothing and no test runs it.
"""
from __future__ import annotations

import sys


def main() -> int:
    print(__doc__.strip().splitlines()[0] + " — FROZEN (STR-25 sweep); see the module docstring.",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
