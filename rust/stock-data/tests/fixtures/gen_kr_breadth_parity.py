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

FROZEN (CLEAN-5, 2026-10-04): the commit that adds this file is the last one with the Python originals
(``krx_ohlcv_cache``, ``build_breadth_from_cache``); the next commits delete them. To regenerate, check
that commit out into a scratch worktree and run it there.
"""
from __future__ import annotations

import json
import math
import random
import sys
import tempfile
from dataclasses import asdict
from datetime import date, timedelta
from pathlib import Path

_REPO = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(_REPO))

from stockbot.market_data.breadth_internals import BreadthInternalsParams  # noqa: E402
from stockbot.market_data.market_context.market_breadth import (  # noqa: E402
    BreadthMember,
    MarketBreadthParams,
    compute_market_breadth,
)
from stockbot.markets.kr.sources import krx_breadth_provider as provider  # noqa: E402
from stockbot.markets.kr.sources.krx_ohlcv_cache import MarketOhlcvCache  # noqa: E402

OUT = Path(__file__).resolve().parent / "kr_breadth_parity.json"
NAN = float("nan")

#: Small windows so a 30-session fixture serves every axis (the arithmetic is the kernel's).
PARAMS = {
    "ma_windows": [5, 10],
    "high_low_window": 10,
    "ad_smoothing_sessions": 3,
    "min_members": 5,
    "min_window_coverage": 0.9,
}


def _cap(value: float) -> float | None:
    return None if not math.isfinite(value) else value


def _snapshot(members: list[tuple[float, float, float]]) -> dict | None:
    snap = compute_market_breadth(
        [BreadthMember(symbol=f"{i:06d}", open=o, close=c, market_cap_krw=cap)
         for i, (o, c, cap) in enumerate(members)],
        MarketBreadthParams(),
    )
    return None if snap is None else asdict(snap)


def market_cases(rng: random.Random) -> list[dict]:
    cases: list[tuple[str, list[tuple[float, float, float]]]] = []

    def mixed(n_adv: int, n_dec: int, n_unc: int, caps) -> list[tuple[float, float, float]]:
        rows = []
        for i in range(n_adv + n_dec + n_unc):
            o = float(rng.randint(1_000, 90_000))
            if i < n_adv:
                c = o + rng.randint(1, 900)
            elif i < n_adv + n_dec:
                c = o - rng.randint(1, 900)
            else:
                c = o
            rows.append((o, c, caps(i)))
        return rows

    cases.append(("normal_spread_caps", mixed(18, 12, 3, lambda i: float(rng.randint(10, 9_000)) * 1e8)))
    cases.append(("strong", mixed(26, 5, 1, lambda i: float(rng.randint(10, 9_000)) * 1e8)))
    cases.append(("weak", mixed(8, 20, 2, lambda i: float(rng.randint(10, 9_000)) * 1e8)))
    cases.append(("top_heavy", mixed(10, 12, 2, lambda i: 9e14 if i < 10 else 1e10)))
    cases.append(("no_decline", mixed(22, 0, 3, lambda i: float(rng.randint(10, 9_000)) * 1e8)))
    cases.append(("no_caps", mixed(15, 10, 0, lambda i: NAN)))
    cases.append(("some_caps_missing", mixed(14, 11, 1, lambda i: NAN if i % 3 == 0 else float(i + 1) * 3e11)))
    cases.append(("below_min_members", mixed(10, 8, 1, lambda i: 1e11)))
    cases.append(("all_flat", mixed(0, 0, 25, lambda i: 1e11)))
    bad = mixed(12, 9, 2, lambda i: float(i + 1) * 1e11)
    bad += [(NAN, 100.0, 5e13), (0.0, 100.0, 4e13), (100.0, -1.0, 3e13)]
    cases.append(("invalid_members_keep_caps", bad))
    return [
        {
            "name": name,
            "members": [[o if math.isfinite(o) else None, c, _cap(cap)] for o, c, cap in members],
            "expected": _snapshot(members),
        }
        for name, members in cases
    ]


def hhi_cases() -> list[dict]:
    lists = [
        [1e11, 2e11, 3e11],
        [5e12],
        [1e11, NAN, -3.0, 0.0, 4e11, 7.5e12],
        [NAN],
        [],
        [float(i * 7 + 1) * 1e9 for i in range(40)],
    ]
    return [
        {"caps": [_cap(c) for c in caps], "expected": provider._hhi(caps)}
        for caps in lists
    ]


def guard_cases() -> list[dict]:
    rows = [
        ("flat", "2026-06-01", [100.0, 101.0, 99.0], False),
        ("limit_up_2026", "2026-06-01", [1_000.0, 1_300.0], False),
        ("limit_down_2026", "2026-06-01", [1_000.0, 700.0], False),
        ("split_2026", "2026-06-01", [10_000.0, 5_000.0], True),
        ("between_limit_and_31_up", "2026-06-01", [10_000.0, 13_050.0], True),
        ("between_limit_and_31_down", "2026-06-01", [10_000.0, 6_950.0], True),
        ("pre_2015_20pct", "2014-03-03", [10_000.0, 12_000.0], True),
        ("pre_2015_14pct", "2014-03-03", [10_000.0, 11_400.0], False),
        ("zero_breaks_chain", "2026-06-01", [100.0, 0.0, 50.0], False),
    ]
    out = []
    for name, start, closes, dated in rows:
        first = date.fromisoformat(start)
        series = [((first + timedelta(days=i)).strftime("%Y%m%d"), c) for i, c in enumerate(closes)]
        out.append({
            "name": name,
            "series": [[f"{d[:4]}-{d[4:6]}-{d[6:]}", c] for d, c in series],
            "old": provider.kr_corporate_action_jump(series),
            "dated_spec": dated,
        })
    return out


def _sessions(n: int) -> list[str]:
    day = date(2026, 6, 1)
    out: list[str] = []
    while len(out) < n:
        if day.weekday() < 5:
            out.append(day.strftime("%Y%m%d"))
        day += timedelta(days=1)
    return out


def _panel(rng: random.Random, sessions: list[str], *, split: bool) -> dict[str, dict]:
    symbols: dict[str, dict] = {}

    def walk(code: str, board: str, cap_100m: int, *, drift: float, start_at: int = 0,
             skip: tuple[int, ...] = (), anchor: bool = True, official: bool = True,
             split_at: int | None = None) -> None:
        price = float(rng.randint(2_000, 60_000))
        bars = []
        for i, day in enumerate(sessions):
            step = 1.0 + drift + rng.uniform(-0.03, 0.03)
            price = max(100.0, round(price * step))
            if split_at is not None and i == split_at:
                price = round(price / 2)
            if i < start_at or i in skip or (not anchor and i == len(sessions) - 1):
                continue
            o = float(max(100.0, round(price * (1.0 + rng.uniform(-0.01, 0.01)))))
            c = float(price)
            h = float(max(o, c) + rng.randint(0, 50))
            lo = float(min(o, c) - rng.randint(0, 50))
            bars.append([day, o, h, lo, c, float(rng.randint(1_000, 900_000))])
        symbols[code] = {
            "board": board,
            "cap_100m": cap_100m,
            "official_cap": float(cap_100m) * 1.03e8 if official else None,
            "bars": bars,
        }

    for i in range(14):
        walk(f"0{10 + i:02d}000", "KOSPI", 500 + 37 * i, drift=0.004 if i % 3 else -0.004,
             official=i % 4 != 0)
    walk("019000", "KOSPI", 777, drift=0.0, anchor=False)              # halted on the anchor
    walk("019100", "KOSPI", 650, drift=0.002, skip=(14, 18, 22))       # holes in the 10-window
    walk("019200", "KOSPI", 300, drift=0.01, start_at=24)               # new listing (6 bars)
    for i in range(12):
        walk(f"2{10 + i:02d}000", "KOSDAQ", 200 + 11 * i, drift=-0.003 if i % 2 else 0.003,
             official=i % 5 != 0)
    if split:
        walk("019900", "KOSPI", 900, drift=0.003, split_at=20)
    symbols["019300"] = {"board": "KOSPI", "cap_100m": 410, "official_cap": None, "bars": []}
    return dict(sorted(symbols.items()))


class _Row:
    def __init__(self, market: str, cap_100m: int) -> None:
        self.market = market
        self.market_cap_100m = cap_100m


class _Master:
    def __init__(self, rows: dict[str, _Row]) -> None:
        self.rows = rows


def _write_cache(directory: Path, sessions: list[str], symbols: dict[str, dict]) -> None:
    anchor = sessions[-1]
    for day in sessions:
        bars = {}
        official = {}
        for code, spec in symbols.items():
            for row in spec["bars"]:
                if row[0] == day:
                    bars[code] = row[1:]
            if day == anchor and spec["official_cap"] is not None and code in bars:
                official[code] = [None, spec["official_cap"]]
        envelope = {
            "version": 2, "source": "KRX_OPENAPI", "price_basis": "raw",
            "symbol_count": len(bars), "coverage": None, "membership_as_of": None,
            "failed_symbol_count": 0, "failed_symbols": [], "non_trading_reason": None,
            "turnover_source": "krx_official_acc_trdval", "supplemented_symbols": 0,
            "basis_upgrade_refusal": None, "bars": bars, "official": official,
        }
        (directory / f"KR_{day}.json").write_text(json.dumps(envelope), encoding="utf-8")


def build_case(rng: random.Random, *, split: bool) -> dict:
    import stockbot.markets.kr.sources.kis_sector_master as master_mod

    sessions = _sessions(30)
    symbols = _panel(rng, sessions, split=split)
    master = _Master({code: _Row(spec["board"], spec["cap_100m"]) for code, spec in symbols.items()})
    original = master_mod.load_value_master_cache
    master_mod.load_value_master_cache = lambda _path: master
    try:
        with tempfile.TemporaryDirectory() as tmp:
            _write_cache(Path(tmp), sessions, symbols)
            cache = MarketOhlcvCache(Path(tmp), ("KR",), prefix="KR")
            build = provider.build_breadth_from_cache(
                sessions[-1],
                cache=cache,
                internals_params=BreadthInternalsParams(
                    ma_windows=tuple(PARAMS["ma_windows"]),
                    high_low_window=PARAMS["high_low_window"],
                    ad_smoothing_sessions=PARAMS["ad_smoothing_sessions"],
                    min_members=PARAMS["min_members"],
                    min_window_coverage=PARAMS["min_window_coverage"],
                ),
                lookback_sessions=len(sessions),
            )
    finally:
        master_mod.load_value_master_cache = original
    return {
        "sessions": sessions,
        "params": PARAMS,
        "symbols": symbols,
        "expected": {
            "effective_anchor": build.effective_anchor,
            "window_sessions": build.window_sessions,
            "symbols_scanned": build.symbols_scanned,
            "symbols_with_anchor_bar": build.symbols_with_anchor_bar,
            "blank_reason": build.provenance.blank_reason,
            "snapshot": None if build.snapshot is None else asdict(build.snapshot),
            "boards": {board: snap.to_dict() for board, snap in sorted(build.internals.items())},
            "hhi": dict(sorted(build.concentration_hhi.items())),
        },
    }


def main() -> int:
    rng = random.Random(20261004)
    document = {
        "generator": "rust/stock-data/tests/fixtures/gen_kr_breadth_parity.py",
        "market_breadth": market_cases(rng),
        "hhi": hhi_cases(),
        "ca_guard": guard_cases(),
        "build": build_case(rng, split=False),
        "build_split": build_case(rng, split=True),
    }
    OUT.write_text(json.dumps(document, indent=1, sort_keys=False) + "\n", encoding="utf-8")
    print(f"wrote {OUT}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
