"""Generate `rust/stock-host/tests/fixtures/forecast_inputs/parity.json` from the Python originals.

What it observes (nothing here is hand-computed — memory `rust-python-parity-pitfalls`):

* ``regime``       — ``KospiRegimeFeed.get_regime`` (the legacy manage path's market regime) over
  synthetic KOSPI-like daily series, through its own ``bar_source`` seam and a real
  ``KrTradingCalendar`` over a scripted holiday table, then ``effective_manage_regime(state,
  volatility_state, None)``: the window (420 calendar days, today's bar dropped), the 21-bar floor,
  the stale rule (open days between the newest bar and today; the 11-day fallback when the
  calendar does not know a day), the trend and volatility labels and the manage regime the
  forecast reads. The bar source returns what the feed's KIS request would have
  (``FID_INPUT_DATE_1 = today − 420 days`` … ``FID_INPUT_DATE_2 = today``); the fixture keeps the
  whole series, so the Rust side applies the window itself.
* ``anticipatory`` — ``evaluate_anticipatory_exit`` (§7-1 ① 선제손절) over price paths: the
  ``below_streak`` before and after each observation — the exit forecast's thesis input.
* ``anticipatory_exit`` — the same function over (price, ``raw_rvol``) paths with the default
  ``AnticipatoryParams`` (3 polls, RVOL ≥ 1.5): ``should_exit`` and ``reason`` after each
  observation — the §7-1 ① exit itself.
* ``close_confirm`` — §7-1 ③ 종가확정 이탈 (``close_confirm_break.py``): ``close_confirm_window_due``
  at KST instants around 15:20, and ``decide_support_lost(support, price, 0.5)`` (the default
  ``CloseConfirmParams.break_buffer_pct``) around the ``support × (1 − 0.5 %)`` threshold.
* ``regime[*].python.realized_vol_annual_pct`` — the same feed's realized volatility (the §5-3
  ``vol_mult`` input the legacy entry passed as ``kospi_realized_vol_pct``) next to its trend label
  (the §3-4 ``regime_mult`` input).

Every float is written as ``repr`` text. Prices are integers at scale 2 (index points × 100).

The originals do not live at HEAD: ``kospi_regime_feed.py`` and ``anticipatory_exit.py`` were deleted
with the legacy runner in STR-25 S1 (``acdfdec0``). Run this file against the tree of its parent,
revision ``13dc15eb``, with the repo venv and an empty state directory:

    git archive -o <scratch>/13dc15eb.tar 13dc15eb stockbot
    tar -xf <scratch>/13dc15eb.tar -C <scratch>/tree
    .venv/Scripts/python.exe scripts/parity/gen_forecast_inputs_parity.py \\
        --tree <scratch>/tree --state-dir <scratch>/empty_state

Pure decisions only: no broker, no network, no state write.
"""
from __future__ import annotations

import argparse
import json
import os
import random
import sys
from datetime import date, datetime, timedelta, timezone
from pathlib import Path

REVISION = "13dc15eb"
OUT = Path(__file__).resolve().parents[2] / "rust" / "stock-host" / "tests" / "fixtures" / (
    "forecast_inputs"
) / "parity.json"
KST = timezone(timedelta(hours=9))


def _load(tree: str, state_dir: str) -> None:
    sys.path.insert(0, str(Path(tree).resolve()))
    os.environ["DATA_STATE_DIR"] = str(Path(state_dir).resolve())
    os.environ.pop("STOCKBOT_TRADING_AUTHORITY", None)
    global KospiRegimeFeed, IndexBar, KrTradingCalendar, effective_manage_regime
    global AnticipatoryParams, AnticipatoryState, evaluate_anticipatory_exit
    global CloseConfirmParams, close_confirm_window_due, decide_support_lost
    import stockbot  # noqa: PLC0415
    from stockbot.market_data.market_regime import effective_manage_regime  # noqa: PLC0415
    from stockbot.markets.kr.market_context.kis_index_records import IndexBar  # noqa: PLC0415
    from stockbot.markets.kr.market_context.kospi_regime_feed import (  # noqa: PLC0415
        KospiRegimeFeed,
    )
    from stockbot.position.anticipatory_exit import (  # noqa: PLC0415
        AnticipatoryParams,
        AnticipatoryState,
        evaluate_anticipatory_exit,
    )
    from stockbot.position.close_confirm_break import (  # noqa: PLC0415
        CloseConfirmParams,
        close_confirm_window_due,
    )
    from stockbot.shared.kis.holiday_calendar import KrTradingCalendar  # noqa: PLC0415
    from stockbot.shared.quant.limit_reaper import decide_support_lost  # noqa: PLC0415

    origin = Path(stockbot.__file__).resolve()
    if Path(tree).resolve() not in origin.parents:
        raise SystemExit(f"stockbot imported from {origin}, not from --tree {tree}")


def f(value: float | None) -> str | None:
    if value is None:
        return None
    return repr(float(value))


def ymd(day: date) -> str:
    return day.strftime("%Y%m%d")


# ── the market calendar ────────────────────────────────────────────────────────────────────────

# Weekday closures of the scripted calendar (one week of them around the case dates).
HOLIDAYS = {date(2026, 9, 24), date(2026, 9, 25), date(2026, 10, 5), date(2026, 10, 9)}
SERIES_START = date(2023, 6, 1)


def is_open(day: date) -> bool:
    return day.weekday() < 5 and day not in HOLIDAYS


def open_days(start: date, end: date) -> list[date]:
    out, day = [], start
    while day <= end:
        if is_open(day):
            out.append(day)
        day += timedelta(days=1)
    return out


class ScriptedHolidayClient:
    """`CTCA0903R` as KIS answers it — 24 rows from the base date — for the days in
    ``known``; a day outside it has no row (the calendar does not know it)."""

    def __init__(self, known: tuple[date, date]) -> None:
        self.known = known

    def query(self, *, tr_id: str, path: str, params: dict) -> dict:
        base = datetime.strptime(params["BASS_DT"], "%Y%m%d").date()
        rows = []
        for offset in range(24):
            day = base + timedelta(days=offset)
            if self.known[0] <= day <= self.known[1]:
                rows.append({"bass_dt": ymd(day), "opnd_yn": "Y" if is_open(day) else "N"})
        return {"rt_cd": "0", "output": rows}


# ── series ─────────────────────────────────────────────────────────────────────────────────────

def series(rng: random.Random, last: date, n: int, regimes: list[tuple[int, float, float]]) -> list:
    """``n`` open days ending at ``last``: (date, open, high, low, close) raw at scale 2. ``regimes``
    = (bars, drift, vol) segments, oldest first, covering ``n``."""
    days = open_days(SERIES_START, last)[-n:]
    assert len(days) == n, (len(days), n)
    plan = [(drift, vol) for count, drift, vol in regimes for _ in range(count)]
    assert len(plan) == n, (len(plan), n)
    out, close = [], 250_000
    for day, (drift, vol) in zip(days, plan, strict=True):
        open_ = max(10_000, round(close * (1.0 + rng.gauss(0.0, vol / 3.0))))
        close = max(10_000, round(close * (1.0 + drift + rng.gauss(0.0, vol))))
        high = max(open_, close) + round(abs(rng.gauss(0.0, vol)) * close)
        low = max(1, min(open_, close) - round(abs(rng.gauss(0.0, vol)) * close))
        out.append((day, open_, high, low, close))
    return out


def regime_case(name: str, today: date, bars: list, known: tuple[date, date]) -> dict:
    td = ymd(today)
    start = today - timedelta(days=420)

    def source(trading_date: str) -> list:
        assert trading_date == td
        return [
            IndexBar(date=ymd(d), open=o / 100, high=h / 100, low=lo / 100, close=c / 100, volume=0.0)
            for d, o, h, lo, c in bars
            if start <= d <= today
        ]

    now = datetime(today.year, today.month, today.day, 10, 0, tzinfo=KST)
    calendar = KrTradingCalendar(ScriptedHolidayClient(known), now_fn=lambda: now)
    feed = KospiRegimeFeed(bar_source=source, now_fn=lambda: now, calendar=calendar)
    regime = feed.get_regime()
    if regime is None:
        python = None
    else:
        python = {
            "state": regime.state.value if regime.state is not None else None,
            "volatility": regime.volatility_state,
            "effective": effective_manage_regime(
                regime.state.value if regime.state is not None else None,
                regime.volatility_state,
                None,
            ),
            "realized_vol_annual_pct": f(regime.realized_vol_annual_pct),
        }
    return {
        "name": name,
        "today": today.isoformat(),
        "calendar_known": [known[0].isoformat(), known[1].isoformat()],
        "bars": [[d.isoformat(), o, h, lo, c] for d, o, h, lo, c in bars],
        "python": python,
    }


def regime_cases() -> list[dict]:
    rng = random.Random(20261004)
    today = date(2026, 10, 6)        # Tuesday; Monday 10-05 is closed
    friday = date(2026, 10, 2)       # the last session before it
    known = (date(2026, 1, 1), date(2026, 12, 31))
    calm, rough = 0.008, 0.03
    cases = [
        regime_case("bull", today, series(rng, friday, 320, [(320, 0.0015, calm)]), known),
        regime_case("bear", today, series(rng, friday, 320, [(320, -0.0015, calm)]), known),
        regime_case("sideways", today, series(rng, friday, 320, [(320, 0.0, 0.012)]), known),
        # A bull trend whose last month turns violent: the volatility axis demotes it.
        regime_case("bull_then_panic", today,
                    series(rng, friday, 320, [(300, 0.002, calm), (20, 0.004, 0.035)]), known),
        # A bear trend in the same storm stays bear.
        regime_case("bear_in_panic", today,
                    series(rng, friday, 320, [(300, -0.002, calm), (20, -0.004, 0.035)]), known),
        # Too short for the trend label (264): the volatility falls back to KOSPI's absolute cuts.
        regime_case("short_200", today, series(rng, friday, 200, [(200, 0.0015, calm)]), known),
        regime_case("too_few_15", today, series(rng, friday, 15, [(15, 0.001, calm)]), known),
        # The window cuts a rough year off: the percentile reads 420 days, not the whole series.
        regime_case("window_cut", today,
                    series(rng, friday, 700, [(400, 0.0, rough), (300, 0.0015, calm)]), known),
        # Today's own bar is in the series and never read.
        regime_case("today_bar_dropped", today,
                    series(rng, today, 320, [(320, 0.0015, calm)]), known),
        # Missed sessions: one between the newest bar and today is fresh, two are stale.
        regime_case("one_session_missed", today,
                    series(rng, date(2026, 10, 1), 320, [(320, 0.0015, calm)]), known),
        regime_case("two_sessions_missed", today,
                    series(rng, date(2026, 9, 30), 320, [(320, 0.0015, calm)]), known),
        # A Saturday decision on Friday's bar: nothing missed.
        regime_case("weekend", date(2026, 10, 3),
                    series(rng, friday, 320, [(320, -0.0015, calm)]), known),
        # The calendar does not know the days in between: the 11-calendar-day fallback.
        regime_case("calendar_unknown_10_days", date(2026, 10, 12),
                    series(rng, friday, 320, [(320, 0.0015, calm)]),
                    (date(2026, 10, 10), date(2026, 12, 31))),
        regime_case("calendar_unknown_12_days", date(2026, 10, 14),
                    series(rng, friday, 320, [(320, 0.0015, calm)]),
                    (date(2026, 10, 12), date(2026, 12, 31))),
    ]
    return cases


# ── anticipatory streak ────────────────────────────────────────────────────────────────────────

def anticipatory_case(name: str, structure_lo: float, prices: list[float]) -> dict:
    params = AnticipatoryParams()
    state = AnticipatoryState()
    steps = []
    for price in prices:
        before = state.below_streak
        _, state, _ = evaluate_anticipatory_exit(
            state, price=price, structure_lo=structure_lo, raw_rvol=None, params=params,
        )
        steps.append({"price": f(price), "streak_before": before, "streak_after": state.below_streak})
    return {"name": name, "structure_lo": f(structure_lo), "steps": steps}


def anticipatory_cases() -> list[dict]:
    return [
        anticipatory_case("break_hold_break", 1450.0,
                          [1460.0, 1440.0, 1445.0, 1430.0, 1455.0, 1449.0, 1449.0, 1449.0, 1450.0,
                           1440.0]),
        anticipatory_case("at_the_level_is_held", 1450.0, [1450.0, 1449.0, 1450.0, 1449.0]),
    ]


def anticipatory_exit_case(
    name: str, structure_lo: float, path: list[tuple[float, float | None]]
) -> dict:
    params = AnticipatoryParams()
    state = AnticipatoryState()
    steps = []
    for price, rvol in path:
        before = state.below_streak
        should_exit, state, reason = evaluate_anticipatory_exit(
            state, price=price, structure_lo=structure_lo, raw_rvol=rvol, params=params,
        )
        steps.append({
            "price": f(price),
            "rvol": f(rvol),
            "streak_before": before,
            "streak_after": state.below_streak,
            "should_exit": should_exit,
            "reason": reason,
        })
    return {
        "name": name,
        "structure_lo": f(structure_lo),
        "confirm_polls": params.confirm_polls,
        "rvol_min": f(params.rvol_min),
        "steps": steps,
    }


def anticipatory_exit_cases() -> list[dict]:
    return [
        # Three closes under the level on volume: the third exits.
        anticipatory_exit_case("sustained_break_on_volume", 1450.0,
                               [(1445.0, 2.0), (1440.0, 2.0), (1438.0, 2.0)]),
        # The RVOL gate exactly at 1.5 passes; just under it holds while the streak grows.
        anticipatory_exit_case("rvol_at_and_under_the_floor", 1450.0,
                               [(1445.0, 1.0), (1440.0, 1.0), (1438.0, 1.4999), (1437.0, 1.5)]),
        # An unknown RVOL never exits (the streak still counts).
        anticipatory_exit_case("rvol_unknown_holds", 1450.0,
                               [(1445.0, None), (1440.0, None), (1438.0, None), (1430.0, 3.0)]),
        # A close back at the level resets the streak; the count starts again.
        anticipatory_exit_case("defended_level_resets", 1450.0,
                               [(1445.0, 2.0), (1440.0, 2.0), (1450.0, 2.0), (1449.0, 2.0),
                                (1448.0, 2.0), (1447.0, 2.0)]),
    ]


def close_confirm_cases() -> dict:
    params = CloseConfirmParams()
    day = date(2026, 10, 6)
    instants = []
    for hms in ("15:19:59", "15:20:00", "15:25:00", "15:29:59", "15:30:00", "15:39:59", "09:00:00"):
        hh, mm, ss = (int(part) for part in hms.split(":"))
        now = datetime(day.year, day.month, day.day, hh, mm, ss, tzinfo=KST)
        instants.append({"kst": hms, "due": close_confirm_window_due(now, params)})
    support = []
    for level, price in (
        (1450.0, 1443.0),       # threshold 1442.75: above
        (1450.0, 1442.0),       # under it
        (10000.0, 9950.0),      # threshold exactly 9950: not lost
        (10000.0, 9949.0),
        (1450.0, 1450.0),
        (1450.0, 1500.0),
        (123.45, 122.82),       # threshold 122.83275: under
        (123.45, 122.84),
    ):
        decision = decide_support_lost(
            support_level=level, reference_price=price, buffer_pct=params.break_buffer_pct,
        )
        support.append({
            "support": f(level),
            "price": f(price),
            "should_reap": decision.should_reap,
            "detail": decision.detail,
        })
    return {
        "window": params.window.strftime("%H:%M"),
        "break_buffer_pct": f(params.break_buffer_pct),
        "instants": instants,
        "support_lost": support,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--tree", required=True, help="the stockbot tree of revision 13dc15eb")
    parser.add_argument("--state-dir", required=True, help="an empty DATA_STATE_DIR")
    args = parser.parse_args()
    _load(args.tree, args.state_dir)
    payload = {
        "generator": "scripts/parity/gen_forecast_inputs_parity.py",
        "revision": REVISION,
        "python": sys.version.split()[0],
        "holidays": sorted(day.isoformat() for day in HOLIDAYS),
        "regime": regime_cases(),
        "anticipatory": anticipatory_cases(),
        "anticipatory_exit": anticipatory_exit_cases(),
        "close_confirm": close_confirm_cases(),
    }
    OUT.parent.mkdir(parents=True, exist_ok=True)
    text = json.dumps(payload, ensure_ascii=False, indent=1, sort_keys=True) + "\n"
    OUT.write_text(text, encoding="utf-8", newline="\n")
    print(f"wrote {OUT} ({len(payload['regime'])} regime, "
          f"{len(payload['anticipatory'])} anticipatory)", file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
