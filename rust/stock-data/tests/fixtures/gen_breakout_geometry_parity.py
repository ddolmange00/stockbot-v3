"""Regenerate ``breakout_geometry_parity.json`` — the legacy verdicts that
``stock_data::structure::breakout_geometry`` must reproduce.

Run from the repository root with the project interpreter:

    .venv/bin/python rust/stock-data/tests/fixtures/gen_breakout_geometry_parity.py

Every legacy verdict comes from calling the real Python function; nothing is
re-implemented here:

* ``LevelRespect.evaluate``, breakout branch (``candidate_type`` SWING_BREAKOUT,
  signals ``price`` + ``resistance``) — stockbot/entry/activation/conditions.py:196-252
* ``evaluate_invalidation`` for ``trigger_level_break_intraday``, with the
  queue's setup-phase guard ``evaluate_setup_phase_guard(archetype="breakout")``
  — stockbot/scenario/invalidation.py:240-283,577-598 and
  stockbot/entry/band_advance.py:134-181 (the queue passes the guard's
  ``suppressed_conditions`` at stockbot/scenario/scenario_queue.py:1849,1868)

``resistance_break`` has no pure legacy entry point: it is the first test of
``Watcher._breakout`` (``price < trigger`` → WATCH, stockbot/entry/watch/watcher.py:710),
which the generator evaluates as that comparison.

Prices are integers at a stated scale. Python receives ``raw / 10**scale`` as a
float, which is exactly what the legacy code multiplies; ``exact`` is the
decimal verdict (``fractions.Fraction``), the Rust contract. The curated cases
all have ``legacy == exact``; the scan below searches every exact boundary in a
price range for a float verdict that disagrees and records any it finds.
"""
from __future__ import annotations

import json
import sys
from fractions import Fraction
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[3]
sys.path.insert(0, str(REPO))

from stockbot.entry.activation.conditions import ActivationParams, LevelRespect  # noqa: E402
from stockbot.entry.activation.models import ActivationContext, ConditionOutcome  # noqa: E402
from stockbot.entry.band_advance import evaluate_setup_phase_guard  # noqa: E402
from stockbot.scenario.invalidation import (  # noqa: E402
    InvalidationParams,
    evaluate_invalidation,
)
from stockbot.shared.contracts.candidate_schema import KeyLevels  # noqa: E402

OUT = HERE / "breakout_geometry_parity.json"
TOKEN = "trigger_level_break_intraday"
LEVEL_RESPECT = LevelRespect(ActivationParams())
BUFFER_UP = Fraction(1) + Fraction(str(ActivationParams().level_breakout_buffer_pct)) / 100
BUFFER_DOWN = Fraction(1) - Fraction(str(InvalidationParams().trigger_break_buffer_pct)) / 100


def as_float(raw: int, scale: int) -> float:
    return raw / 10**scale


def fixed(raw: int, scale: int) -> dict:
    return {"raw": raw, "scale": scale}


def legacy_level_respect(close: float, trigger: float) -> bool:
    ctx = ActivationContext(
        symbol="PARITY",
        candidate_type="SWING_BREAKOUT",
        activation_required=("level_respect",),
        raw_rvol=None,
        signals={"price": close, "resistance": trigger},
    )
    outcome = LEVEL_RESPECT.evaluate(ctx)
    assert outcome in (ConditionOutcome.PASS, ConditionOutcome.FAIL), outcome
    return outcome is ConditionOutcome.PASS


def legacy_trigger_break(close: float, trigger: float, state: str, first_touch_at) -> bool:
    guard = evaluate_setup_phase_guard(
        archetype="breakout", current_state=state, first_touch_at=first_touch_at
    )
    report = evaluate_invalidation(
        (TOKEN,),
        price=close,
        key_levels=KeyLevels(),
        trigger_ref=trigger,
        suppressed_conditions=guard.suppressed_conditions,
    )
    return report.invalidated


def exact_level_respect(close: Fraction, trigger: Fraction) -> bool:
    return close >= trigger * BUFFER_UP


def exact_trigger_break(close: Fraction, trigger: Fraction, touched: bool) -> bool:
    return touched and close < trigger * BUFFER_DOWN


# (trigger_raw, close_raw, scale, note)
LEVEL_RESPECT_CASES = [
    (10_000, 10_010, 0, "close = trigger x 1.001 exactly"),
    (10_000, 10_009, 0, "one won under the boundary"),
    (12_345, 12_358, 0, "first integer above 12,357.345"),
    (12_345, 12_357, 0, "last integer below 12,357.345"),
    (1_000, 1_001, 0, "boundary 1,001"),
    (1_000, 1_000, 0, "at the trigger, not cleared"),
    (50_000, 50_050, 0, "boundary 50,050"),
    (50_000, 50_049, 0, "one won under"),
    (199_000, 199_199, 0, "boundary 199,199"),
    (199_000, 199_198, 0, "one won under"),
    (10_000, 10_010, 2, "100.00 -> 100.10 exactly"),
    (10_000, 10_009, 2, "one cent under"),
    (123_456, 123_580, 2, "1,234.56 x 1.001 = 1,235.79456 -> 1,235.80"),
    (123_456, 123_579, 2, "1,235.79 is under"),
    (10_000, 20_000, 0, "far above"),
    (10_000, 5_000, 0, "far below"),
]

RESISTANCE_BREAK_CASES = [
    (10_000, 10_000, 0, "at the trigger"),
    (10_000, 9_999, 0, "one won under"),
    (12_345, 12_346, 2, "one cent over"),
    (12_345, 12_344, 2, "one cent under"),
]

# (trigger_raw, close_raw, scale, queue state, first_touch_at, touched, note)
TRIGGER_BREAK_CASES = [
    (10_000, 9_950, 0, "TRIGGERED", None, True, "close = trigger x 0.995 exactly: not below"),
    (10_000, 9_949, 0, "TRIGGERED", None, True, "one won below the threshold"),
    (12_345, 12_284, 0, "TRIGGERED", None, True, "above 12,283.275"),
    (12_345, 12_283, 0, "TRIGGERED", None, True, "below 12,283.275"),
    (1_000, 995, 0, "RETEST_ARMED", None, True, "threshold 995 exactly"),
    (1_000, 994, 0, "RETEST_ARMED", None, True, "one won below"),
    (10_000, 9_950, 2, "TRIGGERED", None, True, "99.50 exactly"),
    (10_000, 9_949, 2, "TRIGGERED", None, True, "one cent below"),
    (10_000, 5_000, 0, "IN_BAND", "2026-09-22T10:15:00+09:00", True, "touch stamped"),
    (10_000, 5_000, 0, "WATCH", None, False, "pre-touch: suppressed"),
    (10_000, 9_949, 0, "APPROACH", None, False, "pre-touch: suppressed"),
    (10_000, 9_949, 0, "IN_BAND", None, False, "IN_BAND alone is not a touch"),
    (10_000, 10_000, 0, "WATCH", None, False, "pre-touch at the trigger"),
]


def level_respect_rows() -> list[dict]:
    rows = []
    for trigger, close, scale, note in LEVEL_RESPECT_CASES:
        legacy = legacy_level_respect(as_float(close, scale), as_float(trigger, scale))
        exact = exact_level_respect(Fraction(close, 10**scale), Fraction(trigger, 10**scale))
        assert legacy == exact, (trigger, close, scale)
        rows.append(
            {
                "trigger": fixed(trigger, scale),
                "close": fixed(close, scale),
                "legacy": legacy,
                "note": note,
            }
        )
    return rows


def resistance_break_rows() -> list[dict]:
    rows = []
    for trigger, close, scale, note in RESISTANCE_BREAK_CASES:
        watch = as_float(close, scale) < as_float(trigger, scale)  # watcher.py:710
        rows.append(
            {
                "trigger": fixed(trigger, scale),
                "close": fixed(close, scale),
                "legacy": not watch,
                "note": note,
            }
        )
    return rows


def trigger_break_rows() -> list[dict]:
    rows = []
    for trigger, close, scale, state, first_touch_at, touched, note in TRIGGER_BREAK_CASES:
        legacy = legacy_trigger_break(
            as_float(close, scale), as_float(trigger, scale), state, first_touch_at
        )
        exact = exact_trigger_break(
            Fraction(close, 10**scale), Fraction(trigger, 10**scale), touched
        )
        assert legacy == exact, (trigger, close, scale, state)
        rows.append(
            {
                "trigger": fixed(trigger, scale),
                "close": fixed(close, scale),
                "queue_state": state,
                "first_touch_at": first_touch_at,
                "touched": touched,
                "legacy": legacy,
                "note": note,
            }
        )
    return rows


def boundary_scan() -> dict:
    """Every trigger in the range whose exact boundary is a representable price:
    the legacy float verdict at that boundary against the exact one."""
    level = {"checked": 0, "divergent": []}
    brk = {"checked": 0, "divergent": []}
    for scale, triggers in ((0, range(1, 400_001)), (2, range(1, 400_001))):
        for trigger in triggers:
            t = Fraction(trigger, 10**scale)
            up = t * BUFFER_UP * 10**scale
            if up.denominator == 1:
                close = int(up)
                level["checked"] += 1
                legacy = legacy_level_respect(as_float(close, scale), as_float(trigger, scale))
                if legacy != exact_level_respect(Fraction(close, 10**scale), t):
                    level["divergent"].append(
                        {"trigger": fixed(trigger, scale), "close": fixed(close, scale),
                         "legacy": legacy}
                    )
            down = t * BUFFER_DOWN * 10**scale
            if down.denominator == 1:
                close = int(down)
                brk["checked"] += 1
                legacy = legacy_trigger_break(
                    as_float(close, scale), as_float(trigger, scale), "TRIGGERED", None
                )
                if legacy != exact_trigger_break(Fraction(close, 10**scale), t, True):
                    brk["divergent"].append(
                        {"trigger": fixed(trigger, scale), "close": fixed(close, scale),
                         "legacy": legacy}
                    )
    return {
        "range": "trigger raw 1..=400000 at scale 0 and at scale 2",
        "level_respect": level,
        "trigger_level_break": brk,
    }


def main() -> None:
    payload = {
        "generated_by": "rust/stock-data/tests/fixtures/gen_breakout_geometry_parity.py",
        "python_source": [
            "stockbot/entry/activation/conditions.py::LevelRespect.evaluate",
            "stockbot/entry/watch/watcher.py::Watcher._breakout (price < trigger)",
            "stockbot/scenario/invalidation.py::evaluate_invalidation",
            "stockbot/entry/band_advance.py::evaluate_setup_phase_guard",
        ],
        "level_buffer_pct": ActivationParams().level_breakout_buffer_pct,
        "trigger_break_buffer_pct": InvalidationParams().trigger_break_buffer_pct,
        "level_respect": level_respect_rows(),
        "resistance_break": resistance_break_rows(),
        "trigger_level_break": trigger_break_rows(),
        "boundary_scan": boundary_scan(),
    }
    OUT.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
    scan = payload["boundary_scan"]
    print(
        f"wrote {OUT.name}: level_respect scan {scan['level_respect']['checked']} "
        f"(divergent {len(scan['level_respect']['divergent'])}), trigger break scan "
        f"{scan['trigger_level_break']['checked']} "
        f"(divergent {len(scan['trigger_level_break']['divergent'])})"
    )


if __name__ == "__main__":
    main()
