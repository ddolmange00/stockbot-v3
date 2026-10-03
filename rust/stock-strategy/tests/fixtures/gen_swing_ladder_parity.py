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
"""
from __future__ import annotations

import json
import sys
from datetime import datetime, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[3]
sys.path.insert(0, str(REPO))

from stockbot.entry.loose_entry import (  # noqa: E402
    ApproachSide,
    EntryGeometry,
    LooseEntryParams,
    build_loose_tranche_plan,
    decide_loose_entry,
)
from stockbot.scenario.trade_plan import place_dynamic_ladder  # noqa: E402

OUT = HERE / "swing_ladder_parity.json"

# (name, anchor, structures_below, atr, impulse)
PLACEMENTS = [
    ("structure_both", 10_000, [9_800, 9_500, 9_100], 400, None),
    ("structure_shallow_leg2_atr", 10_000, [9_900, 9_200], 400, None),
    ("struct1_below_atr_floor", 10_000, [9_700, 9_300], 400, None),
    ("single_structure", 10_000, [9_850], 400, None),
    ("no_structure_no_impulse", 10_000, [], 400, None),
    ("no_structure_impulse", 10_000, [], 400, (10_400, 9_000)),
    ("impulse_deepens_leg2", 10_000, [9_850, 9_700], 400, (10_500, 8_000)),
    ("impulse_invalidation_above_leg2", 10_000, [9_850, 9_700], 400, (10_100, 9_900)),
    ("gap_too_small", 10_000, [9_950, 9_920], 400, None),
    ("leg3_structure", 10_000, [9_850, 9_600, 9_450], 400, None),
    ("leg3_too_deep", 10_000, [9_850, 9_600, 9_300], 400, None),
    ("leg3_with_impulse", 50_000, [49_000, 47_500, 46_200], 1_500, (52_000, 44_000)),
    ("above_anchor_ignored", 10_000, [10_200, 9_800, 9_500], 400, None),
    ("duplicates_kept", 10_000, [9_800, 9_800, 9_500], 400, None),
    ("no_atr", 10_000, [9_800, 9_500], None, None),
    ("zero_atr", 10_000, [9_800, 9_500], 0, None),
    ("odd_atr_fraction", 71_500, [70_100, 69_000, 68_200], 1_337, None),
    ("large_cap", 512_000, [505_000, 498_000, 490_000], 9_000, None),
]

# planned shares the loose plan splits; each placed on a rich structure list.
SPLITS = [1, 2, 3, 4, 5, 6, 7, 10, 11, 13, 40, 41, 100, 101, 999]

# (name, grade, extension, price, anchor, side, band_pct)
DECISIONS = [
    ("a_breakout_inside_band", "A", 0, 9_800.0, 10_000.0, "below", 3.0),
    ("a_breakout_at_band_edge", "A", 0, 9_700.0, 10_000.0, "below", 3.0),
    ("a_breakout_outside_band", "A", 0, 9_699.0, 10_000.0, "below", 3.0),
    ("a_breakout_crossed", "A", 0, 10_000.0, 10_000.0, "below", 3.0),
    ("a_extended", "A", -1, 9_900.0, 10_000.0, "below", 3.0),
    ("b_breakout_inside_band", "B", 0, 9_800.0, 10_000.0, "below", 3.0),
    ("c_breakout_inside_band", "C", 0, 9_800.0, 10_000.0, "below", 3.0),
    ("a_pullback_above", "A", 0, 10_080.0, 10_000.0, "above", 1.0),
    ("a_pullback_below_anchor", "A", 0, 9_990.0, 10_000.0, "above", 1.0),
    ("a_pullback_far", "A", 0, 10_200.0, 10_000.0, "above", 1.0),
]

CREATED = datetime(2026, 10, 3, tzinfo=timezone.utc)


def placement(anchor, structures, atr, impulse):
    p = place_dynamic_ladder(
        anchor=float(anchor),
        structures_below=[float(s) for s in structures],
        atr=None if atr is None else float(atr),
        impulse=None if impulse is None else (float(impulse[0]), float(impulse[1])),
    )
    if p is None:
        return None
    return {
        "leg1": p.leg1,
        "leg1_source": p.leg1_source,
        "leg2": p.leg2,
        "leg2_source": p.leg2_source,
        "leg3": p.leg3,
        "invalidation": p.invalidation_price,
    }


def split(planned):
    plan = build_loose_tranche_plan(
        plan_id="parity",
        symbol="KRX:000000",
        entry_price=10_000.0,
        plan_stop=9_000.0,
        planned_qty=planned,
        tranche_fraction=1.0 / 3.0,
        structures_below=[9_800.0, 9_600.0, 9_400.0],
        account_equity=1e12,
        max_position_pct=100.0,
        created_at=CREATED,
    )
    if plan is None:
        return None
    return [leg.qty for leg in plan.legs]


def decision(grade, extension, price, anchor, side, band):
    d = decide_loose_entry(
        grade=grade,
        extension_input=extension,
        price=price,
        geometry=EntryGeometry(
            anchor=anchor,
            approach_side=ApproachSide.BELOW if side == "below" else ApproachSide.ABOVE,
            band_pct=band,
        ),
        params=LooseEntryParams(),
    )
    return {"loose": d.loose, "reason": d.reason}


def main() -> None:
    out = {
        "source": "gen_swing_ladder_parity.py over stockbot/ (place_dynamic_ladder, "
        "build_loose_tranche_plan, decide_loose_entry)",
        "placements": [
            {
                "name": name,
                "anchor": anchor,
                "structures_below": structures,
                "atr": atr,
                "impulse": None if impulse is None else list(impulse),
                "legacy": placement(anchor, structures, atr, impulse),
            }
            for name, anchor, structures, atr, impulse in PLACEMENTS
        ],
        "splits": [{"planned": q, "legacy": split(q)} for q in SPLITS],
        "decisions": [
            {
                "name": name,
                "grade": grade,
                "extension": extension,
                "price": int(price),
                "anchor": int(anchor),
                "side": side,
                "band_bp": int(round(band * 100)),
                "legacy": decision(grade, extension, price, anchor, side, band),
            }
            for name, grade, extension, price, anchor, side, band in DECISIONS
        ],
    }
    OUT.write_text(json.dumps(out, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
