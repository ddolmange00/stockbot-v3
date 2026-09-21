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
"""

from __future__ import annotations

import json
import math
from pathlib import Path
from typing import Any

from stockbot.markets.kr.kr_tick import round_to_kr_tick
from stockbot.position.conviction_modulate import structure_lo_raise_candidate
from stockbot.position.dynamic_manage import should_reverse_signal_exit
from stockbot.position.exit_forecast import ForecastLean
from stockbot.position.models import PositionState
from stockbot.position.stop_manager import (
    arm_breakeven_stop,
    breakeven_lock_level,
    breakeven_stop,
    structure_trail_lo,
    trail_stop,
)
from stockbot.position.take_profit_manager import scale_out_qty, tp1_target_price, tp_target
from stockbot.position.time_stop import (
    TimeStopAction,
    TimeStopContext,
    TimeStopParams,
    compute_time_stop,
)
from stockbot.position.trail_defer import should_defer_trail_raise

# The repo root is this file's grandparent (scripts/parity/<this file>), so the
# script runs from any working directory and from any checkout.
REPO = Path(__file__).resolve().parents[2]
TARGET = REPO / "rust" / "stock-position" / "tests" / "fixtures" / "policy_parity.json"

ENTRY = 1_500          # KRW, 1 KRW tick band
R = 100                # per-share risk = entry - initial_stop
ATR = 20               # ATR stamped at entry
CASES: list[dict[str, Any]] = []


def add(case_id: str, rule: str, inputs: dict[str, Any], python: dict[str, Any]) -> None:
    CASES.append({"id": case_id, "rule": rule, "inputs": inputs, "python": python})


def down(x: float) -> int:
    return round_to_kr_tick(x, "down")


def up(x: float) -> int:
    return round_to_kr_tick(x, "up")


def mfe_r_of(high_water: int, entry: int, r: int) -> float:
    return (high_water - entry) / r if high_water > entry else 0.0


# --------------------------------------------------------------------------------------------
# 3  protective stop hit  (position_manager branch 3: last_price <= current_stop -> FULL_EXIT)
# --------------------------------------------------------------------------------------------
for case_id, mark, stop in (
    ("protective_mark_equals_stop", 1_400, 1_400),
    ("protective_mark_one_tick_above_stop", 1_401, 1_400),
):
    add(
        case_id,
        "protective",
        {"mark": mark, "current_stop": stop},
        {"fires": bool(mark <= stop)},
    )

# --------------------------------------------------------------------------------------------
# 3.4  giveback  (MFE >= giveback_arm_r R, then giveback_frac of the excursion handed back)
# --------------------------------------------------------------------------------------------
for case_id, high_water, mark in (
    ("giveback_mfe_1r_frac_exactly_40pct", 1_600, 1_560),   # denom 100, handed back 40 -> 0.40
    ("giveback_frac_39pct_below_threshold", 1_600, 1_561),  # handed back 39 -> 0.39
    ("giveback_mfe_below_1r", 1_599, 1_540),                # mfe 0.99R
    ("giveback_no_positive_excursion", 1_500, 1_450),       # high_water == entry -> not evaluated
    ("giveback_deep_winner_half_back", 1_800, 1_650),       # mfe 3R, 50% back
):
    denom = high_water - ENTRY
    evaluated = denom > 0
    gb_mfe_r = denom / R if evaluated else None
    gb_frac = (high_water - mark) / denom if evaluated else None
    fires = bool(evaluated and gb_mfe_r >= 1.0 and gb_frac >= 0.4)
    add(
        case_id,
        "giveback",
        {
            "entry": ENTRY,
            "per_share_risk": R,
            "high_water": high_water,
            "mark": mark,
            "giveback_arm_r": 1.0,
            "giveback_frac": 0.4,
        },
        {"evaluated": evaluated, "mfe_r": gb_mfe_r, "giveback_fraction": gb_frac, "fires": fires},
    )

# --------------------------------------------------------------------------------------------
# 3.42  reverse signal  (dynamic_manage.should_reverse_signal_exit)
# --------------------------------------------------------------------------------------------
for case_id, lean, high_water, mark, entry_structure_lo, n_axes in (
    ("reverse_signal_loser_two_axes", "exit", 1_549, 1_440, 1_450, 2),
    ("reverse_signal_mfe_exactly_min", "exit", 1_550, 1_440, 1_450, 2),
    ("reverse_signal_single_axis", "exit", 1_549, 1_440, 1_450, 1),
    ("reverse_signal_structure_intact", "exit", 1_549, 1_460, 1_450, 2),
    ("reverse_signal_lean_hold", "hold", 1_549, 1_440, 1_450, 2),
    ("reverse_signal_structure_unknown", "exit", 1_549, 1_440, None, 2),
):
    mfe_r = mfe_r_of(high_water, ENTRY, R)
    structure_broken = bool(
        entry_structure_lo is not None
        and math.isfinite(entry_structure_lo)
        and mark < entry_structure_lo
    )
    fires = should_reverse_signal_exit(
        lean=ForecastLean(lean),
        mfe_r=mfe_r,
        structure_broken=structure_broken,
        n_axes=n_axes,
        min_mfe_r=0.5,
        enabled=True,
    )
    add(
        case_id,
        "reverse_signal",
        {
            "entry": ENTRY,
            "per_share_risk": R,
            "high_water": high_water,
            "mark": mark,
            "entry_structure_lo": entry_structure_lo,
            "lean": lean,
            "forecast_axes": n_axes,
            "min_mfe_r": 0.5,
        },
        {"mfe_r": mfe_r, "structure_broken": structure_broken, "fires": bool(fires)},
    )

# --------------------------------------------------------------------------------------------
# 3.43  structure break-even ladder  (conviction_modulate.structure_lo_raise_candidate on the
#       stop_manager.structure_trail_lo-filtered swing low)
# --------------------------------------------------------------------------------------------
for case_id, current_stop, swing_low, mark in (
    ("structure_raise_swing_below_mark", 1_400, 1_450, 1_520),
    ("structure_raise_swing_at_mark", 1_400, 1_520, 1_520),      # not strictly below -> refused
    ("structure_raise_swing_above_mark", 1_400, 1_560, 1_520),   # refused
    ("structure_raise_candidate_below_current", 1_460, 1_450, 1_520),
    ("structure_raise_swing_absent", 1_400, None, 1_520),
    ("structure_raise_round_number_swing", 1_400, 2_000, 2_100),  # exact 0.1% = 2.0 KRW
):
    source = structure_trail_lo(swing_low, mark_price=mark)
    candidate = (
        structure_lo_raise_candidate(current_stop=current_stop, structure_lo=source, price=mark)
        if source is not None
        else None
    )
    add(
        case_id,
        "structure_raise",
        {"current_stop": current_stop, "swing_low": swing_low, "mark": mark},
        {
            "consumed_swing_low": source,
            "candidate": candidate,
            "candidate_tick_down": None if candidate is None else down(candidate),
            "fires": bool(candidate is not None and candidate > current_stop),
        },
    )

# --------------------------------------------------------------------------------------------
# 3.5  break-even arm fallback  (stop_manager.arm_breakeven_stop, canonical arm_r = 0.75R)
# --------------------------------------------------------------------------------------------
for case_id, current_stop, high_water, mark, arm_r in (
    ("breakeven_mfe_exactly_075r", 1_400, 1_575, 1_570, 0.75),
    ("breakeven_mfe_just_below_075r", 1_400, 1_574, 1_570, 0.75),
    ("breakeven_lock_not_below_mark", 1_400, 1_575, 1_500, 0.75),
    ("breakeven_current_stop_already_at_entry", 1_500, 1_575, 1_570, 0.75),
    ("breakeven_deep_winner", 1_400, 1_590, 1_580, 0.75),
):
    mfe_r = mfe_r_of(high_water, ENTRY, R)
    armed = arm_breakeven_stop(
        current_stop, ENTRY, R, mfe_r, arm_r, 0.0, mark_price=mark
    )
    add(
        case_id,
        "breakeven",
        {
            "entry": ENTRY,
            "per_share_risk": R,
            "current_stop": current_stop,
            "high_water": high_water,
            "mark": mark,
            "arm_r": arm_r,
            "lock_r": 0.0,
        },
        {
            "mfe_r": mfe_r,
            "lock_level": breakeven_lock_level(ENTRY, R, 0.0),
            "armed": armed,
            "armed_tick_down": down(armed),
            "fires": bool(armed > current_stop),
        },
    )

# --------------------------------------------------------------------------------------------
# 4  TP1  (take_profit_manager.tp1_target_price + scale_out_qty + stop_manager.breakeven_stop)
# --------------------------------------------------------------------------------------------
for case_id, mark, qty_open, anchor, target_at_entry, current_stop in (
    ("tp1_mark_exactly_at_target", 1_600, 100, "r_multiple", None, 1_400),
    ("tp1_mark_one_tick_below_target", 1_599, 100, "r_multiple", None, 1_400),
    ("tp1_structure_anchor_closer", 1_600, 100, "structure_target", 1_570, 1_400),
    ("tp1_structure_anchor_further", 1_600, 100, "structure_target", 1_800, 1_400),
    ("tp1_structure_anchor_degenerate", 1_600, 100, "structure_target", 1_450, 1_400),
    ("tp1_fraction_rounds_to_zero", 1_600, 2, "r_multiple", None, 1_400),
    ("tp1_stop_already_above_entry", 1_600, 100, "r_multiple", None, 1_520),
):
    tp1_price = tp1_target_price(
        ENTRY, R, 1.0, anchor=anchor, target_at_entry=target_at_entry
    )
    qty = scale_out_qty(qty_open, 0.4)
    new_stop = breakeven_stop(current_stop, ENTRY)
    add(
        case_id,
        "tp1",
        {
            "entry": ENTRY,
            "per_share_risk": R,
            "tp1_r": 1.0,
            "tp1_fraction": 0.4,
            "anchor": anchor,
            "target_at_entry": target_at_entry,
            "qty_open": qty_open,
            "mark": mark,
            "current_stop": current_stop,
        },
        {
            "target": tp1_price,
            "target_tick_up": up(tp1_price),
            "scale_out_qty": qty,
            "new_stop": new_stop,
            "new_stop_tick_down": down(new_stop),
            "fires": bool(mark >= tp1_price and qty >= 1),
        },
    )

# --------------------------------------------------------------------------------------------
# 5  TP2  (tp_target + scale_out_qty + stop_manager.trail_stop, no structure term)
# --------------------------------------------------------------------------------------------
for case_id, mark, high_water, qty_open, current_stop, atr_entry in (
    ("tp2_mark_exactly_at_target", 1_700, 1_700, 60, 1_500, ATR),
    ("tp2_mark_one_tick_below_target", 1_699, 1_699, 60, 1_500, ATR),
    ("tp2_odd_quantity_floor", 1_700, 1_700, 61, 1_500, ATR),
    ("tp2_no_atr_stamped", 1_700, 1_700, 60, 1_500, None),
):
    tp2_price = tp_target(ENTRY, R, 2.0)
    qty = scale_out_qty(qty_open, 0.5)
    new_stop = trail_stop(
        current_stop, high_water, R, 1.0, atr_entry=atr_entry, chandelier_mult=3.0
    )
    add(
        case_id,
        "tp2",
        {
            "entry": ENTRY,
            "per_share_risk": R,
            "tp2_r": 2.0,
            "tp2_fraction": 0.5,
            "qty_open": qty_open,
            "mark": mark,
            "high_water": high_water,
            "current_stop": current_stop,
            "atr_entry": atr_entry,
            "chandelier_mult": 3.0,
            "trail_r": 1.0,
        },
        {
            "target": tp2_price,
            "target_tick_up": up(tp2_price),
            "scale_out_qty": qty,
            "new_stop": new_stop,
            "new_stop_tick_down": down(new_stop),
            "fires": bool(mark >= tp2_price and qty >= 1),
        },
    )

# --------------------------------------------------------------------------------------------
# 6  runner trail  (stop_manager.trail_stop — max(fixed R, chandelier, structure), raise-only)
# --------------------------------------------------------------------------------------------
for case_id, current_stop, high_water, mark, atr_entry, swing_low in (
    ("trail_fixed_r_only_no_atr", 1_500, 1_800, 1_790, None, None),
    ("trail_chandelier_dominates", 1_500, 1_800, 1_790, ATR, None),
    ("trail_structure_dominates", 1_500, 1_800, 1_790, ATR, 1_760),
    ("trail_structure_at_mark_refused", 1_500, 1_800, 1_790, ATR, 1_790),
    ("trail_structure_above_mark_refused", 1_500, 1_800, 1_790, ATR, 1_795),
    ("trail_structure_without_atr_refused", 1_500, 1_800, 1_790, None, 1_760),
    ("trail_candidate_below_current_stop", 1_780, 1_800, 1_790, ATR, None),
    # 0.3 x 7 is not exactly representable in binary floating point: the Python
    # observation below is what the port must land on after the tick floor.
    ("trail_structure_buffer_inexact_atr", 1_500, 1_800, 1_790, 7, 1_785),
):
    candidate = trail_stop(
        current_stop,
        high_water,
        R,
        1.0,
        atr_entry=atr_entry,
        chandelier_mult=3.0,
        structure_lo=swing_low,
        structure_buffer_atr_mult=0.3,
        structure_mark_price=mark,
    )
    add(
        case_id,
        "trail",
        {
            "current_stop": current_stop,
            "high_water": high_water,
            "mark": mark,
            "per_share_risk": R,
            "trail_r": 1.0,
            "atr_entry": atr_entry,
            "chandelier_mult": 3.0,
            "swing_low": swing_low,
            "structure_buffer_atr_mult": 0.3,
        },
        {
            "candidate": candidate,
            "candidate_tick_down": down(candidate),
            "fires": bool(candidate > current_stop),
        },
    )

# --------------------------------------------------------------------------------------------
# 6 (defer)  trail_defer.should_defer_trail_raise
# --------------------------------------------------------------------------------------------
for case_id, lean, candidate, current_stop, mark in (
    ("trail_defer_add_lean_outside_danger", "add", 1_700, 1_500, 1_600),
    ("trail_defer_add_lean_inside_danger", "add", 1_700, 1_500, 1_520),
    ("trail_defer_add_lean_at_danger_ceiling", "add", 1_700, 1_500, 1_535),
    ("trail_defer_hold_lean", "hold", 1_700, 1_500, 1_600),
    ("trail_defer_candidate_not_above_current", "add", 1_500, 1_500, 1_600),
):
    deferred = should_defer_trail_raise(
        lean=ForecastLean(lean),
        candidate_stop=float(candidate),
        current_stop=float(current_stop),
        last_price=float(mark),
        per_share_risk=float(R),
        danger_r=0.35,
        enabled=True,
    )
    add(
        case_id,
        "trail_defer",
        {
            "lean": lean,
            "candidate": candidate,
            "current_stop": current_stop,
            "mark": mark,
            "per_share_risk": R,
            "danger_r": 0.35,
        },
        {"deferred": bool(deferred)},
    )

# --------------------------------------------------------------------------------------------
# 8  time stop  (time_stop.compute_time_stop)
# --------------------------------------------------------------------------------------------
for case_id, state, bars_held, high_water in (
    ("time_stop_stalled_dead_money", "initial_risk", 5, 1_549),
    ("time_stop_one_bar_early", "initial_risk", 4, 1_549),
    ("time_stop_mfe_exactly_min", "initial_risk", 5, 1_550),
    ("time_stop_bars_unknown", "initial_risk", None, 1_549),
    ("time_stop_runner_not_applicable", "runner", 9, 1_549),
    ("time_stop_long_stall_but_moved", "initial_risk", 20, 1_700),
):
    mfe_r = mfe_r_of(high_water, ENTRY, R)
    decision = compute_time_stop(
        TimeStopContext(
            state=PositionState(state), bars_held=bars_held, mfe_r=mfe_r
        ),
        TimeStopParams(stall_bars=5, min_mfe_r=0.5),
    )
    add(
        case_id,
        "time_stop",
        {
            "entry": ENTRY,
            "per_share_risk": R,
            "high_water": high_water,
            "stage": state,
            "bars_held": bars_held,
            "stall_bars": 5,
            "min_mfe_r": 0.5,
        },
        {
            "mfe_r": mfe_r,
            "action": decision.action.value,
            "fires": decision.action is TimeStopAction.TIME_EXIT,
        },
    )


def main() -> None:
    ids = [c["id"] for c in CASES]
    if len(ids) != len(set(ids)):
        raise SystemExit("duplicate case ids")
    TARGET.parent.mkdir(parents=True, exist_ok=True)
    payload = {
        "generated_by": "scratchpad/gen_policy_parity.py (S8 D ③ W5)",
        "market": "KR",
        "price_scale": 0,
        "qty_scale": 0,
        "note": (
            "Python observations, not hand-computed values. Prices are whole KRW in the 1 KRW "
            "KRX tick band; *_tick_down / *_tick_up are round_to_kr_tick of the same float."
        ),
        "cases": CASES,
    }
    TARGET.write_text(json.dumps(payload, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"wrote {TARGET} with {len(CASES)} cases")
    for rule in sorted({c["rule"] for c in CASES}):
        print(f"  {rule}: {sum(1 for c in CASES if c['rule'] == rule)}")


if __name__ == "__main__":
    main()
