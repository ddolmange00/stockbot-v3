"""Parity fixture of `stock_data::screen::inputs` against the legacy producers.

Runs the legacy pure functions (no I/O) over seeded random and hand-picked inputs and records
their answers:

* ``stockbot/strategies/signals/fundamentals/sue_pead.py`` ``compute_sue``
* ``stockbot/strategies/signals/flow_signals/supply_flow.py`` ``compute_supply_flow_signal``
* ``stockbot/strategies/signals/flow_signals/short_interest.py`` ``compute_short_signal``

    PYTHONPATH=<worktree> .venv/Scripts/python.exe rust/stock-data/tests/fixtures/gen_screen_inputs_parity.py

writes ``screen_inputs_parity.json`` beside this file.
"""

from __future__ import annotations

import json
import random
from pathlib import Path

from stockbot.strategies.signals.flow_signals.short_interest import ShortBalanceDay, compute_short_signal
from stockbot.strategies.signals.flow_signals.supply_flow import InvestorFlowDay, compute_supply_flow_signal
from stockbot.strategies.signals.fundamentals.sue_pead import compute_sue

rng = random.Random(20261004)


def sue_cases() -> list[dict]:
    hand = [
        [],
        [1.0, 2.0],
        [3.0, 2.0, 1.0],  # 3 points: fallback only
        [5.0, 4.0, 3.0, 2.0],  # flat changes: std 0 -> fallback
        [10.0, 4.0, 3.0, 1.0, 0.5],
        [-2.0, 1.0, 1.5, 0.5, 1.0],
        [240.0, 261.0, 198.0, 150.0, 175.0],
        [1.0, float("nan"), 2.0, 3.0, 5.0],
    ]
    out = []
    for eps in hand:
        out.append(eps)
    for _ in range(300):
        n = rng.randint(3, 5)
        base = rng.uniform(-50, 500)
        out.append([round(base + rng.gauss(0, abs(base) * 0.3 + 1), rng.choice([0, 1, 2, 4])) for _ in range(n)])
    cases = []
    for eps in out:
        r = compute_sue(eps)
        cases.append({
            "eps": [e if e == e else "nan" for e in eps],
            "result": None if r is None else {
                "fallback": r.is_fallback,
                "grade": r.sue_grade,
                # unrounded SUE recomputed from the rounded fields is not exact; keep the rounded
                # value for a tolerance check and the grade for an exact one.
                "value_rounded4": r.sue_value,
                "latest_surprise_rounded4": r.latest_surprise,
                "points": r.n_quarters,
            },
        })
    return cases


def supply_cases() -> list[dict]:
    cases = []
    hands = [
        [],
        [(1, 1)],
        [(1, 1), (2, 2)],
        [(5, 5), (1, 1), (2, 2), (3, 3)],
        [(1, -1), (2, 3), (3, 4), (1, 1)],
        [(1, 1), (0, 5), (2, 2), (2, 2), (2, 2)],
        [(3, 3), (2, 2), (1, 1)],
    ]
    seqs = [[(float(f), float(i)) for f, i in h] for h in hands]
    for _ in range(300):
        n = rng.randint(0, 12)
        seqs.append([
            (float(rng.randint(-5000, 20000)), float(rng.randint(-3000, 9000))) for _ in range(n)
        ])
    for seq in seqs:
        days = [InvestorFlowDay(date=f"2026{(i // 28) + 1:02d}{(i % 28) + 1:02d}", foreign_net=f, inst_net=n)
                for i, (f, n) in enumerate(seq)]
        s = compute_supply_flow_signal(days)
        cases.append({
            "days": [[f, n] for f, n in seq],
            "combined_streak": s.combined_streak,
            "foreign_streak": s.foreign_streak,
            "inst_streak": s.inst_streak,
            "accelerating": s.accelerating,
            "qualifies": s.qualifies,
        })
    return cases


def short_cases() -> list[dict]:
    seqs = [[], [0.5], [0.0, 0.3], [1.0, 0.7], [1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.69]]
    for _ in range(300):
        n = rng.randint(0, 9)
        seqs.append([round(rng.uniform(0, 3), 2) for _ in range(n)])
    cases = []
    for seq in seqs:
        days = [ShortBalanceDay(date=f"202609{i + 1:02d}", short_ratio_pct=v) for i, v in enumerate(seq)]
        s = compute_short_signal(days)
        cases.append({
            "levels": seq,
            "rel_change": s.rel_change,
            "cover_meets": s.cover_meets,
            "surge_risk": s.surge_risk,
        })
    return cases


doc = {
    "generator": "gen_screen_inputs_parity.py",
    "sue": sue_cases(),
    "supply": supply_cases(),
    "short": short_cases(),
}
out = Path(__file__).with_name("screen_inputs_parity.json")
out.write_text(json.dumps(doc, indent=1, allow_nan=False) + "\n", encoding="utf-8")
print(f"wrote {out}: sue={len(doc['sue'])} supply={len(doc['supply'])} short={len(doc['short'])}")
