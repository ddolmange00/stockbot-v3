"""Generate `rust/stock-position/tests/fixtures/policy_parity.json` from the Python originals.

Every case runs the REAL Python function (stockbot.position.*) on integer-KRW inputs and records
what it returned, both as the raw float and as the KRX-tick-aligned integer the Rust port must
produce.  Nothing here is hand-computed: a value that is not in this file's `python` block was not
observed (memory `rust-python-parity-pitfalls`: hand-computed fixtures pass and then diverge).

Price contract for the fixture: KR, scale 0 (whole KRW).  Entry sits in the 1 KRW tick band
(< 2,000 KRW) so the tick grid does not swallow the differences under test.

Rounding the Rust port must reproduce (recorded here, asserted there):
  * stop prices      -> floor to tick  ("never tighter than the exact geometry")
  * take-profit limit -> ceil to tick  ("never a worse fill than the rule's level")

Run from the repo root:
    .venv/Scripts/python.exe scripts/parity/gen_policy_parity.py

FROZEN (STR-25 sweep, 2026-10-04): the Python originals this generator called — the
``stockbot.position`` manage policies (``take_profit_manager``, ``time_stop`` and ``trail_defer``
deleted in the STR-25 sweep, ``stop_manager`` with the ⑥.5 port — ``gen_manage_grid_parity.py``;
``dynamic_manage``, ``conviction_modulate`` and ``exit_forecast`` kept while the lever/TP-ladder
modulation awaits an owner decision) — are not imported from HEAD any more: they were deleted or may change without the
golden following them, and the committed ``rust/stock-position/tests/fixtures/policy_parity.json``
is the golden the Rust side is checked against. To regenerate, check revision ``e7229a5d`` (the one
that wrote the committed bytes; re-run there on 2026-10-04 it rewrites them byte for byte) out into
a scratch worktree (``git worktree add <dir> e7229a5d``) and run this file from that revision. This
file keeps the description of what each value came from; it imports nothing and no test runs it.
"""
from __future__ import annotations

import sys


def main() -> int:
    print(__doc__.strip().splitlines()[0] + " — FROZEN (STR-25 sweep); see the module docstring.",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
