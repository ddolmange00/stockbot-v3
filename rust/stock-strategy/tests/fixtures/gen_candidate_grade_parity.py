"""Regenerate ``candidate_grade_parity.json`` — the legacy answers
``stock_data::screen`` and ``stock_strategy::candidate_grade`` are held to.

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-strategy/tests/fixtures/gen_candidate_grade_parity.py

Every legacy value comes from calling the real Python function; nothing is
re-implemented here:

* ``compute_trend_template`` — stockbot/strategies/signals/specialists/trend_template.py
* ``compute_trend_state`` — stockbot/strategies/signals/specialists/trend_state.py
* ``compute_weighted_return`` / ``compute_rs_ratings`` — stockbot/strategies/signals/factors/rs_rating.py
* ``compute_screener_cohorts(death_receipts=True)`` — stockbot/strategies/ranking/screeners.py
* ``score_playbook`` — stockbot/strategies/ranking/playbook_score.py, with the
  ``S04_swing_breakout`` axes; an axis the Rust runner has no producer for is
  declared ``absent=True`` (the same exclusion from the denominator)

Bars are whole KRW from a seeded integer walk, so every legacy float sum of
closes is exact. Deterministic: re-running on an unchanged ``stockbot/``
rewrites the same bytes.
"""
from __future__ import annotations

import itertools
import json
import sys
from dataclasses import dataclass
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[3]
sys.path.insert(0, str(REPO))

from stockbot.strategies.ranking.playbook_score import (  # noqa: E402
    PlaybookScoreInput,
    ScoreAxis,
    score_playbook,
)
from stockbot.strategies.ranking.screeners import compute_screener_cohorts  # noqa: E402
from stockbot.strategies.signals.factors.rs_rating import (  # noqa: E402
    compute_rs_ratings,
    compute_weighted_return,
)
from stockbot.strategies.signals.specialists.trend_state import compute_trend_state  # noqa: E402
from stockbot.strategies.signals.specialists.trend_template import (  # noqa: E402
    compute_trend_template,
)
from stockbot.strategies.strategy_spec import resolve_strategy  # noqa: E402

OUT = HERE / "candidate_grade_parity.json"


@dataclass(frozen=True)
class B:
    open: float
    high: float
    low: float
    close: float
    volume: float


class Lcg:
    def __init__(self, seed: int) -> None:
        self.s = seed

    def next(self, n: int) -> int:
        self.s = (self.s * 6364136223846793005 + 1442695040888963407) % (1 << 64)
        return (self.s >> 33) % n


def series(seed: int, n: int, start: int, drift: list[tuple[int, int]]) -> list[list[int]]:
    """``drift`` = [(bars, per-bar drift in KRW)], noise ±2 % of the start."""
    rng = Lcg(seed)
    out = []
    close = start
    noise = max(1, start // 50)
    plan = list(itertools.chain.from_iterable([d] * k for k, d in drift))
    plan = (plan + [plan[-1]] * n)[:n]
    for i in range(n):
        o = max(1, close + rng.next(2 * noise + 1) - noise)
        close = max(1, close + plan[i] + rng.next(2 * noise + 1) - noise)
        hi = max(o, close) + rng.next(noise + 1)
        lo = max(1, min(o, close) - rng.next(noise + 1))
        vol = 10_000 + rng.next(90_000)
        out.append([o, hi, lo, close, vol])
    return out


def _exact(value: float | None) -> str | None:
    """A float as its shortest round-trip text: the reader parses it with a
    correctly rounded parser, so no JSON number reader can move its last bit."""
    return None if value is None else repr(value)


def bars_of(rows: list[list[int]]) -> list[B]:
    """Rows are ``[open, high, low, close, volume]``."""
    return [B(float(r[0]), float(r[1]), float(r[2]), float(r[3]), float(r[4])) for r in rows]


SERIES = [
    ("steady_up", 1, 300, 10_000, [(300, 30)]),
    ("steady_down", 2, 300, 30_000, [(300, -40)]),
    ("flat", 3, 300, 20_000, [(300, 0)]),
    ("up_then_pullback", 4, 300, 10_000, [(240, 40), (60, -60)]),
    ("down_then_up", 5, 300, 20_000, [(150, -50), (150, 70)]),
    ("late_breakout", 6, 300, 15_000, [(260, 2), (40, 120)]),
    ("short_history", 7, 240, 10_000, [(240, 30)]),
    ("barely_252", 8, 252, 12_000, [(252, 20)]),
    ("choppy_up", 9, 280, 8_000, [(40, 60), (40, -40)] * 4),
    ("crash", 10, 300, 50_000, [(250, 20), (50, -400)]),
]


def series_cases() -> list[dict]:
    out = []
    for name, seed, n, start, drift in SERIES:
        rows = series(seed, n, start, drift)
        bars = bars_of(rows)
        tt = compute_trend_template(bars)
        ts = compute_trend_state(bars)
        out.append({
            "name": name,
            "bars": rows,
            "trend_template": None if tt is None else {
                "grade": tt.grade.value.upper(), "criteria_met": tt.criteria_met,
            },
            "trend_state": None if ts is None else ts.state.value.upper(),
            "weighted_return": _exact(compute_weighted_return([b.close for b in bars])),
        })
    return out


def rs_case() -> dict:
    universe = {}
    for i in range(30):
        drift = (i % 7 - 3) * 10
        rows = series(100 + i, 260 if i != 5 else 200, 10_000 + 300 * i, [(260, drift)])
        universe[f"S{i:02d}"] = [r[3] for r in rows]
    ratings = compute_rs_ratings({k: [float(c) for c in v] for k, v in universe.items()})
    return {
        "closes": universe,
        "ratings": {k: {"rating": v.rating, "weighted_score": _exact(v.weighted_score),
                        "is_leader": v.is_leader, "is_laggard": v.is_laggard}
                    for k, v in sorted(ratings.items())},
    }


SCREENER_INPUT_TAGS = [
    "STOCK_TREND_UPTREND", "LEVEL_CONFLUENCE_2", "VOLUME_DRYUP_PULLBACK_DETECTED",
    "FUND_QUALITY_STRONG", "REVERSAL_CANDLE_CONFIRMED", "RS_LEADER", "TREND_TEMPLATE_PASS",
    "VCP_DETECTED", "MOMENTUM_52W_BREAKOUT_DETECTED", "VOLUME_MONEY_SURGE_DETECTED",
    "OVERHEAD_SUPPLY_CLEAR", "OVERHEAD_SUPPLY_LIGHT", "LIMIT_UP_FAR", "LIMIT_UP_MID",
]
STARTER = ("SCREENER_SWING_QUALITY", "SCREENER_SEPA_STAGE2", "SCREENER_MEGA_MULTIDAY")


def screener_cases() -> list[dict]:
    rng = Lcg(77)
    out = []
    sets = [[], list(SCREENER_INPUT_TAGS), ["TREND_TEMPLATE_PASS", "RS_LEADER"],
            ["TREND_TEMPLATE_PASS"], ["RS_LEADER"],
            ["TREND_TEMPLATE_PASS", "RS_LEADER", "MOMENTUM_52W_BREAKOUT_DETECTED",
             "VOLUME_MONEY_SURGE_DETECTED", "OVERHEAD_SUPPLY_LIGHT", "LIMIT_UP_MID"],
            ["STOCK_TREND_UPTREND", "LEVEL_CONFLUENCE_2", "VOLUME_DRYUP_PULLBACK_DETECTED",
             "FUND_QUALITY_STRONG", "REVERSAL_CANDLE_CONFIRMED", "RS_LEADER"]]
    for _ in range(40):
        sets.append([t for t in SCREENER_INPUT_TAGS if rng.next(3) != 0])
    for votes in sets:
        tags = compute_screener_cohorts(votes, death_receipts=True)
        answers = {}
        for s in STARTER:
            if s in tags:
                answers[s] = "MATCH"
            else:
                died = [t for t in tags if t.startswith(s + "_DIED_AT_")]
                answers[s] = died[0][len(s) + len("_DIED_AT_"):] if died else None
        out.append({"votes": votes, "answers": answers})
    return out


# Rust-scored axes; the rest are absent producers in the runner.
RUST_SCORED = ("base_structure", "level_distance", "rvol", "trend_template", "leadership")


def playbook_cases() -> list[dict]:
    spec = resolve_strategy("SWING_BREAKOUT")
    out = []
    grid = []
    for fired, tt, rs, rvol, dist in itertools.product(
        (True, False, None), ("PASS", "NEAR", "FAIL", None), (99, 80, 50, 1, None),
        (0.5, 2.0, 15.0, None), (0.0, 0.7, 2.5, None),
    ):
        grid.append((fired, tt, rs, rvol, dist))
    rng = Lcg(5)
    picked = [grid[rng.next(len(grid))] for _ in range(120)] + grid[:20]
    for fired, tt, rs, rvol, dist in picked:
        votes = set()
        if fired:
            votes.add("MOMENTUM_52W_BREAKOUT_DETECTED")
        if tt is not None:
            votes.add(f"TREND_TEMPLATE_{tt}")
        price, atr = 10_000.0, 250.0
        key_levels = {} if dist is None else {"resistance": price + dist * atr}
        raw = {} if rs is None else {"rs_rating": float(rs)}
        scored = set(RUST_SCORED)
        if fired is not True:
            scored.discard("base_structure")  # Rust: absent unless the 52w detector fired
        axes = tuple(ScoreAxis(a.name, a.weight, absent=a.name not in scored)
                     for a in spec.score_axes)
        res = score_playbook(axes, PlaybookScoreInput(
            playbook="SWING_BREAKOUT", archetype=spec.archetype, price=price, atr=atr,
            rvol=rvol, raw_factors=raw, votes=frozenset(votes), key_levels=key_levels,
            trigger_chain=spec.trigger_chain,
        ))
        out.append({
            "momentum_52w": fired, "trend_template": tt, "rs_rating": rs, "rvol": rvol,
            "price": price, "atr": atr,
            "trigger": None if dist is None else price + dist * atr,
            "score": res.score,
            "axes": [{"axis": a.axis, "score": a.score,
                      "scored": a.state == "scored"} for a in res.axes],
        })
    return out


def main() -> None:
    doc = {
        "series": series_cases(),
        "rs": rs_case(),
        "screeners": screener_cases(),
        "playbook": playbook_cases(),
    }
    OUT.write_text(json.dumps(doc, sort_keys=True, separators=(",", ":")) + "\n",
                   encoding="utf-8")


if __name__ == "__main__":
    main()
