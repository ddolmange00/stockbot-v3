"""Regenerate ``key_levels_parity.json`` — the legacy values that
``stock_data::structure::key_levels`` must reproduce.

Run from the repository root with the project interpreter:

    .venv/bin/python rust/stock-data/tests/fixtures/gen_key_levels_parity.py

Every legacy value comes from calling the real Python function:

* ``aggregate_weekly`` — stockbot/strategies/signals/specialists/weekly_bars.py:102-163
* ``compute_weekly_levels`` — stockbot/structure/producers/weekly_levels.py:79-123
* ``compute_ma_levels`` — stockbot/structure/producers/ma_levels.py:69-117
* ``compute_trendlines`` — stockbot/structure/trendline.py:189
* ``compute_limit_up_distance`` (the legacy ``prior_close``) — stockbot/markets/kr/signals/limit_up.py:79-125
* ``wilder_atr`` — stockbot/market_data/indicators/daily_indicators.py:41
* ``detect_52w_breakout`` / ``detect_rectangle_breakout`` — the detector stamps
* ``nearest_support_zone_below`` — stockbot/structure/level_map.py:316
* ``resolve_structure_stop_floor`` with the SWING_BREAKOUT spec — stockbot/scenario/trade_plan.py:225-262

The only arithmetic done here is the Rust port's documented rounding of an
averaged level onto the whole-won grid (a moving-average support down and
resistance up, a trendline and a rectangle top to the nearest won, a rectangle
bottom down), so the level map can be run by the legacy code on exactly the
integer levels the port builds (``grid``) as well as on the legacy floats
(``legacy``).

Sections:

* ``d1`` — a seeded regime-switching series (the first sweep series of
  ``gen_breakout_parity.py``) on dated sessions with holidays;
* ``w1_all`` — the legacy weekly aggregation of the whole series; a window's
  weeks (the port's ``w1`` input) are its first ``w1_len`` rows, which the
  generator asserts;
* ``points`` — the assembled sources at several window ends and both base-low
  resolutions;
* ``weekly`` / ``ma`` / ``base_low`` — boundary cases fed straight to the
  sources.

Floats are written as their ``repr`` strings (``gen_breakout_parity.dump``).
Deterministic: re-running on an unchanged ``stockbot/`` rewrites the same bytes.

FROZEN (STR-25 sweep, 2026-10-04): the Python originals this generator called —
``stockbot.structure`` level producers, ``scenario.trade_plan`` and the breakout specialists (it
also imports the sibling ``gen_breakout_parity`` of the same revision) — are not imported from HEAD
any more: they were deleted or may change without the golden following them, and the committed
``key_levels_parity.json`` is the golden the Rust side is checked against. To regenerate, check
revision ``ecfbff83`` (the one that wrote the committed bytes; re-run there on 2026-10-04 it
rewrites them byte for byte) out into a scratch worktree (``git worktree add <dir> ecfbff83``) and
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
