"""Regenerate ``candidate_grade_parity.json`` — the legacy answers
``stock_data::screen`` and ``stock_strategy::candidate_grade`` are held to.

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-strategy/tests/fixtures/gen_candidate_grade_parity.py

Every legacy value comes from calling the real Python function; nothing is
re-implemented here:

* ``compute_trend_template`` — stockbot/strategies/signals/specialists/trend_template.py
* ``compute_trend_state`` — stockbot/strategies/signals/specialists/trend_state.py
* ``compute_weighted_return`` / ``compute_rs_ratings`` — stockbot/strategies/signals/factors/rs_rating.py
* ``compute_screener_cohorts(context=…, death_receipts=True)`` —
  stockbot/strategies/ranking/screeners.py, all 13 screeners with the numeric
  context (turnover floor, market-cap cap)
* ``score_playbook`` — stockbot/strategies/ranking/playbook_score.py, with the
  ``S04_swing_breakout`` axes, all eight (``sector_rs`` included since the
  runner has a sector RS producer, STR-25 2-E), the sector axis fed by
  ``sector_rs_vote`` (stockbot/strategies/signals/enrich/momentum.py) of a
  ``SectorRsSignal``
* ``SectorRsLookup`` — stockbot/market_data/sector_rs.py, read through
  ``sector_rs_vote`` (KR) and ``us_scan._build_sector_rs_pctiles`` (US) over
  small cross-sections (the percentile and tag each member carries)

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
from stockbot.strategies.ranking.screeners import (  # noqa: E402
    SCREENER_TAGS,
    ScreenerContext,
    compute_screener_cohorts,
)
from stockbot.strategies.signals.factors.rs_rating import (  # noqa: E402
    compute_rs_ratings,
    compute_weighted_return,
)
from stockbot.strategies.signals.specialists.trend_state import compute_trend_state  # noqa: E402
from stockbot.strategies.signals.specialists.trend_template import (  # noqa: E402
    compute_trend_template,
)
from stockbot.strategies.strategy_spec import resolve_strategy  # noqa: E402
from stockbot.market_data.sector_rs import (  # noqa: E402
    SectorMemberReturn,
    SectorRsLookup,
    SectorRsSignal,
)
from stockbot.markets.us.sources.us_sector_provider import UsSectorMap, UsSectorRow  # noqa: E402
from stockbot.strategies.signals.enrich.momentum import sector_rs_vote  # noqa: E402
from stockbot.strategies.us_scan import UsScanSummary, _build_sector_rs_pctiles  # noqa: E402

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
    "TREND_TEMPLATE_NEAR", "VCP_DETECTED", "MOMENTUM_52W_BREAKOUT_DETECTED",
    "VOLUME_MONEY_SURGE_DETECTED", "OVERHEAD_SUPPLY_CLEAR", "OVERHEAD_SUPPLY_LIGHT",
    "LIMIT_UP_FAR", "LIMIT_UP_MID", "LIMIT_UP_NEAR", "CLOSE_STRONG", "MPL_T1_DETECTED",
    "MPL_T2_DETECTED", "MPL_T3_DETECTED", "THEME_CLUSTER_MEMBER", "THEME_LEADER_CANDIDATE",
    "SUPPLY_FOREIGN_INST_STREAK", "SUPPLY_ACCELERATING", "SHORT_COVER_CANDIDATE",
    "SUE_EARNINGS_PREMIUM", "SECTOR_LEADING",
]
ALL_SCREENERS = tuple(SCREENER_TAGS)


def screener_cases() -> list[dict]:
    """All 13 screeners with the numeric context (turnover floor 50억, market
    cap cap 2조 — ``ScreenerThresholds()``)."""
    rng = Lcg(77)
    out = []
    sets = [[], list(SCREENER_INPUT_TAGS), ["TREND_TEMPLATE_PASS", "RS_LEADER"],
            ["TREND_TEMPLATE_PASS"], ["RS_LEADER"],
            ["TREND_TEMPLATE_PASS", "RS_LEADER", "MOMENTUM_52W_BREAKOUT_DETECTED",
             "VOLUME_MONEY_SURGE_DETECTED", "OVERHEAD_SUPPLY_LIGHT", "LIMIT_UP_MID"],
            ["STOCK_TREND_UPTREND", "LEVEL_CONFLUENCE_2", "VOLUME_DRYUP_PULLBACK_DETECTED",
             "FUND_QUALITY_STRONG", "REVERSAL_CANDLE_CONFIRMED", "RS_LEADER"],
            ["THEME_CLUSTER_MEMBER", "THEME_LEADER_CANDIDATE"],
            ["VOLUME_MONEY_SURGE_DETECTED", "CLOSE_STRONG", "OVERHEAD_SUPPLY_CLEAR",
             "LIMIT_UP_NEAR"]]
    for _ in range(120):
        sets.append([t for t in SCREENER_INPUT_TAGS if rng.next(3) != 0])
    turnovers = [None, 3e9, 6e9]
    caps = [0.0, 1e12, 3e12]
    for k, votes in enumerate(sets):
        turnover = turnovers[k % 3]
        cap = caps[(k // 3) % 3]
        ctx = ScreenerContext(turnover_krw=turnover, market_cap_krw=cap, rvol=1.0, atr_pct=0.02)
        tags = compute_screener_cohorts(votes, context=ctx, death_receipts=True)
        answers = {}
        for s in ALL_SCREENERS:
            if s in tags:
                answers[s] = "MATCH"
            else:
                died = [t for t in tags if t.startswith(s + "_DIED_AT_")]
                answers[s] = died[0][len(s) + len("_DIED_AT_"):] if died else None
        out.append({"votes": votes, "turnover": turnover, "market_cap": cap,
                    "answers": answers})
    return out


# A sector signal per playbook case: (rank, n_sectors, is_leading, is_lagging)
# as ``compute_sector_rs_map`` flags them (lead / lag cut max(1, round(n*0.33))
# from three ranked sectors), or ``None`` (the instrument's sector unranked).
SECTOR_SIGNALS = ((1, 12, True, False), (6, 12, False, False), (12, 12, False, True),
                  (1, 2, False, False), (1, 1, False, False), None)


def sector_signal(choice) -> SectorRsSignal | None:
    if choice is None:
        return None
    rank, n, leading, lagging = choice
    return SectorRsSignal(sector="S", cap_weighted_return_pct=1.0, market_return_pct=0.5,
                          rs_pct=0.5, rank=rank, n_sectors=n, member_count=5,
                          is_leading=leading, is_lagging=lagging)


def playbook_cases() -> list[dict]:
    """``score_playbook`` over all eight S04 axes; the sector axis reads the
    ``sector_rs_vote`` of a KR sector signal (its raw percentile and tags)."""
    spec = resolve_strategy("SWING_BREAKOUT")
    axes = tuple(ScoreAxis(a.name, a.weight) for a in spec.score_axes)
    rng = Lcg(5)
    choices = {
        "base": (("VCP_DETECTED",), ("CUP_HANDLE_DETECTED",),
                 ("MOMENTUM_52W_BREAKOUT_DETECTED",), (), ()),
        "rzone": (None, 2, 3),
        "tt": ("PASS", "NEAR", "FAIL", None),
        "rating": (99, 80, 50, 1, None),
        "rvol": (0.5, 2.0, 15.0, None),
        "dist": (0.0, 0.7, 2.5, None),
        "overhead": ("HEAVY", "LIGHT", "CLEAR", None),
    }

    def pick(key):
        values = choices[key]
        return values[rng.next(len(values))]

    out = []
    for _ in range(260):
        base, rzone, tt = pick("base"), pick("rzone"), pick("tt")
        rs, residual, dynamic = pick("rating"), pick("rating"), pick("rating")
        rvol, dist, overhead = pick("rvol"), pick("dist"), pick("overhead")
        sector = SECTOR_SIGNALS[rng.next(len(SECTOR_SIGNALS))]
        votes = set(base)
        if tt is not None:
            votes.add(f"TREND_TEMPLATE_{tt}")
        if overhead is not None:
            votes.add(f"OVERHEAD_SUPPLY_{overhead}")
        price, atr = 10_000.0, 250.0
        key_levels = {} if dist is None else {"resistance": price + dist * atr}
        raw = {}
        for key, value in (("rs_rating", rs), ("residual_mom_rating", residual),
                           ("dynamic_mom_rating", dynamic)):
            if value is not None:
                raw[key] = float(value)
        vote = sector_rs_vote(sector_signal(sector))
        if vote is not None:
            votes.update(vote.votes)
            raw.update(vote.raw_factors)
        res = score_playbook(axes, PlaybookScoreInput(
            playbook="SWING_BREAKOUT", archetype=spec.archetype, price=price, atr=atr,
            rvol=rvol, raw_factors=raw, votes=frozenset(votes), key_levels=key_levels,
            trigger_chain=spec.trigger_chain, resistance_zone_count=rzone,
        ))
        out.append({
            "base": list(base), "resistance_zone_count": rzone, "trend_template": tt,
            "rs_rating": rs, "residual_mom_rating": residual, "dynamic_mom_rating": dynamic,
            "rvol": rvol, "overhead": overhead, "price": price, "atr": atr,
            "sector": None if sector is None else list(sector),
            "trigger": None if dist is None else price + dist * atr,
            "score": res.score,
            "axes": [{"axis": a.axis, "score": a.score, "state": a.state} for a in res.axes],
        })
    return out


SECTOR_UNIVERSES = [
    # (symbol, sector, market cap, return %): sectors of 3+, one of 2 (dropped),
    # a member without a cap (left out), an unclassified one (left out).
    [("A1", "Tech", 3e12, 4.0), ("A2", "Tech", 1e12, 2.0), ("A3", "Tech", 5e11, -1.0),
     ("B1", "Bank", 2e12, 0.5), ("B2", "Bank", 2e12, 1.5), ("B3", "Bank", 1e12, -0.5),
     ("C1", "Bio", 4e11, -3.0), ("C2", "Bio", 6e11, -2.0), ("C3", "Bio", 2e11, 1.0),
     ("D1", "Auto", 9e11, 6.0), ("D2", "Auto", 3e11, 5.0),
     ("E1", "Chem", None, 2.0), ("E2", "Chem", 1e11, 1.0), ("E3", "Chem", 1e11, 3.0),
     ("F1", "", 1e12, 9.0)],
    # Two ranked sectors only: KR still carries a percentile, US none.
    [("A1", "Tech", 3e12, 4.0), ("A2", "Tech", 1e12, 2.0), ("A3", "Tech", 5e11, -1.0),
     ("B1", "Bank", 2e12, 0.5), ("B2", "Bank", 2e12, 1.5), ("B3", "Bank", 1e12, -0.5)],
]


def sector_cases() -> list[dict]:
    """Per member of a small cross-section: the KR ``sector_rs_vote`` (raw
    percentile, tags) over ``SectorRsLookup`` and the US
    ``_build_sector_rs_pctiles`` percentile. Members are given in symbol order
    (the order the runner hands them in); a blank sector or a missing cap is
    left out before the kernel, as both member builders do."""
    out = []
    for universe in SECTOR_UNIVERSES:
        usable = [SectorMemberReturn(sym, sec, cap, ret) for sym, sec, cap, ret in universe
                  if sec and cap is not None]
        lookup = SectorRsLookup(usable)
        rows = {sym: UsSectorRow(symbol=sym, sector=sec, market_cap_usd=cap, industry="")
                for sym, sec, cap, _ in universe}
        us = _build_sector_rs_pctiles(UsSectorMap(rows=rows),
                                      {sym: ret for sym, _, _, ret in universe}, UsScanSummary())
        members = []
        for sym, sec, cap, ret in universe:
            signal = lookup.get_sector_rs(sym)
            vote = sector_rs_vote(signal)
            members.append({
                "symbol": sym, "sector": sec, "cap": cap, "return_pct": ret,
                "rank": None if signal is None else signal.rank,
                "n_sectors": None if signal is None else signal.n_sectors,
                "is_leading": None if signal is None else signal.is_leading,
                "rs_pct": None if signal is None else _exact(signal.rs_pct),
                "kr_pctile": None if vote is None
                else _exact(vote.raw_factors.get("sector_rs_pctile")),
                "kr_tags": [] if vote is None else sorted(vote.votes),
                "us_pctile": _exact(us.get(sym)),
            })
        out.append({"members": members})
    return out


def main() -> None:
    doc = {
        "series": series_cases(),
        "rs": rs_case(),
        "screeners": screener_cases(),
        "playbook": playbook_cases(),
        "sector": sector_cases(),
    }
    OUT.write_text(json.dumps(doc, sort_keys=True, separators=(",", ":")) + "\n",
                   encoding="utf-8")


if __name__ == "__main__":
    main()
