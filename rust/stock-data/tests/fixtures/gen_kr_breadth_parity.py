"""Regenerate ``kr_breadth_parity.json`` — the KR market breadth of the per-date JSON ledger path
(``data/state/market_ohlcv_history/KR_<date>.json``), recorded from the Python originals before the
lake path replaced them (CLEAN-5, 2026-10-04):

* ``market_breadth`` — ``stockbot.market_data.market_context.market_breadth.compute_market_breadth``
  (A/D of open vs close, top-10 cap share, the four-level label) on member lists;
* ``hhi`` — ``krx_breadth_provider._hhi`` (cap Herfindahl, rounded to 6);
* ``ca_guard`` — ``krx_breadth_provider.kr_corporate_action_jump`` (the fixed ``±31 %`` ratio of
  ``krx_ohlcv_cache``) on close series, beside ``dated_spec`` — what the dated KRX limit
  (``stock_data::price_limit``: ±15 % before 2015-06-15, ±30 % since, whole-won slack) says. The
  ``dated_spec`` column is the stated rule, not a Python recording: the rows where it differs are the
  documented difference of the replacement;
* ``build`` / ``build_split`` — ``krx_breadth_provider.build_breadth_from_cache`` end to end over a
  real ``MarketOhlcvCache`` reading version-2 per-date files written here (bars + official cap) and a
  value-master membership: the KR-wide snapshot, the per-board internals (``to_dict``), the per-board
  HHI and the symbol counts. ``build_split`` adds one KOSPI symbol with a 2:1 split inside the window,
  which the JSON reader drops **entirely** (``history_fetch`` returns nothing for a series with a gap).

Run from the repository root with the project interpreter (the Python originals must still exist —
see FROZEN):

    .venv/Scripts/python.exe rust/stock-data/tests/fixtures/gen_kr_breadth_parity.py

Deterministic (``random.Random(20261004)``). Prices are whole won so the lake path reads the same
floats back from integer ticks; members are listed in symbol order (the order both paths sum in).

FROZEN (STR-25 sweep, 2026-10-04): the Python originals this generator called — ``krx_ohlcv_cache``
and ``krx_breadth_provider.build_breadth_from_cache`` (deleted in CLEAN-5c) — are not imported from
HEAD any more: they were deleted or may change without the golden following them, and the committed
``kr_breadth_parity.json`` is the golden the Rust side is checked against. To regenerate, check
revision ``1999e646`` (the one that wrote the committed bytes; re-run there on 2026-10-04 it
rewrites them byte for byte) out into a scratch worktree (``git worktree add <dir> 1999e646``) and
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
