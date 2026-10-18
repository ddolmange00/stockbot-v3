"""`scripts/ops/session_daily_check` — Σ 정규장 분봉 ↔ 일봉 정규장 몫 (G2-T4 3, 리드 2026-10-19 ①): 같은 기준은 98 % 바닥,
다른 기준은 종목 자기 비율의 50 %, 판정할 수 없으면 원인과 함께 HEALTHY 아님. 읽기 함수는 주입한다(휠 없이)."""

from __future__ import annotations

import sys
from pathlib import Path

_REPO = Path(__file__).resolve().parents[2]
for _p in (_REPO / "python", _REPO / "scripts" / "ops"):
    if str(_p) not in sys.path:
        sys.path.insert(0, str(_p))

import session_daily_check as dc  # noqa: E402

BASES = {("KR", "krx_openapi"): "KRX_ONLY", ("US", "kis_overseas_dailyprice"): "CONSOLIDATED"}


def _key(iso: str) -> str:
    return iso.replace("-", "")


def _check(market: str, targets: list[str], history: list[str], daily: dict[str, dict[str, tuple[int, str]]],
           minutes: dict[str, dict[str, tuple[int | None, int | None, str | None]]]) -> tuple[dc.DailyCheck, list]:  # fmt: skip
    """``daily`` = 날 → 종목 → (일봉 거래량, 원천), ``minutes`` = 날 → 종목 → (정규장, 장후, 기준)."""
    reads: list[tuple] = []

    def panel(root, market_, start, end, *, known_at_ns):
        reads.append(("panel", start, end, known_at_ns))
        bars: dict[str, dict[str, list]] = {}
        for day in sorted(daily):
            if start <= day <= end:
                for ticker, (volume, source) in daily[day].items():
                    entry = bars.setdefault(ticker, {"days": [], "volume": [], "source": []})
                    entry["days"].append(_key(day))
                    entry["volume"].append(volume)
                    entry["source"].append(source)
        return {"bars": bars, "generations": [(f"market={market_}/tf=D1/period=2026-09", 7),
                                              (f"market={market_}/tf=D1/period=2026-10", 3)]}  # fmt: skip

    def minute_volume(root, market_, day):
        reads.append(("minutes", day))
        return {
            t: {"regular": r, "after": a, "basis": b}
            for t, (r, a, b) in minutes.get(day, {}).items()
        }

    def kr_share(day, daily_volume, after):
        # stock_data::volume_basis::kr_kernel_day with no regular minutes: before 09-14 the bar, then bar - after.
        if day < "2026-09-14":
            return daily_volume
        if after is None or daily_volume < after:
            return None
        return daily_volume - after

    check = dc.DailyCheck(Path("lake"), market, targets, history, 123, panel=panel, minute_volume=minute_volume,
                          basis_of=lambda m, s: BASES.get((m, s)), kr_share=kr_share)  # fmt: skip
    return check, reads


def test_same_basis_is_the_98_percent_floor_of_the_regular_share_and_over_102_is_only_counted() -> (
    None
):
    day = "2026-09-11"  # before the KRX after-market: the share is the bar itself
    check, reads = _check("KR", [day], [day], {day: dict.fromkeys(("A", "B", "C"), (1_000, "krx_openapi"))},
                          {day: dict.fromkeys(("A", "B", "C"), (1, 0, "KRX_ONLY"))})  # fmt: skip
    assert check.verdict(day, "A", 980) == dc.Verdict("COVERED", 980_000, 1_000)
    short = check.verdict(day, "B", 979)
    assert (short.code, short.healthy, short.ppm) == ("SHORT_OF_DAILY", False, 979_000)
    assert check.verdict(day, "C", 1_030).healthy
    report = check.report()
    assert report["counts"] == {"COVERED": 2, "SHORT_OF_DAILY": 1}
    assert report["over_daily"] == 1
    assert report["short"] == [{"day": day, "ticker": "B", "code": "SHORT_OF_DAILY", "ppm": 979_000, "share": 1_000,
                                "own_median_ppm": None}]  # fmt: skip
    # The daily panel is read once, at the run's instant.
    assert [r for r in reads if r[0] == "panel"] == [("panel", day, day, 123)]


def test_from_the_after_market_the_share_is_the_bar_less_the_after_minutes_or_unjudged() -> None:
    day = "2026-10-16"
    daily = {
        day: {"A": (1_100, "krx_openapi"), "B": (1_100, "krx_openapi"), "C": (50, "krx_openapi")}
    }
    minutes = {day: {"A": (1_000, 100, "KRX_ONLY"), "B": (1_000, None, "KRX_ONLY"), "C": (10, 100, "KRX_ONLY"),
                     "D": (1_000, 0, "KRX_ONLY")}}  # fmt: skip
    check, _ = _check("KR", [day], [day], daily, minutes)
    assert check.verdict(day, "A", 1_000) == dc.Verdict("COVERED", 1_000_000, 1_000)
    # The regular minutes alone against the whole bar would be 90.9 % — short with nothing missing.
    assert check.verdict(day, "B", 1_000).code == "AFTER_MINUTES_UNKNOWN"
    assert check.verdict(day, "C", 10).code == "DAILY_SHARE_NOT_POSITIVE"
    # The evening run, before the session's bar lands: unjudged, rebuilt the next evening.
    assert check.verdict(day, "D", 1_000).code == "DAILY_ABSENT"
    assert not any(check.verdict(day, t, 1_000).healthy for t in ("B", "C", "D"))
    # Unjudged rows are counted, not listed as short.
    assert check.report()["short"] == []


def test_a_source_without_a_stated_basis_is_unjudged() -> None:
    day = "2026-09-11"
    daily = {
        day: {
            "A": (1_000, "kis_daily@membership=20260911_daily_history"),
            "B": (1_000, "krx_openapi"),
        }
    }
    check, _ = _check(
        "KR", [day], [day], daily, {day: {"A": (1_000, 0, "KRX_ONLY"), "B": (1_000, 0, None)}}
    )
    assert check.verdict(day, "A", 1_000).code == "BASIS_UNSTATED"
    assert check.verdict(day, "B", 1_000).code == "BASIS_UNSTATED"


def _us(n_history: int, today: int, odd_basis_day: bool = False):
    days = [
        *[f"2026-09-{d:02}" for d in range(1, 31)][: n_history + (1 if odd_basis_day else 0)],
        "2026-10-01",
    ]
    daily = {d: {"NVDA": (1_000, "kis_overseas_dailyprice")} for d in days}
    minutes = {d: {"NVDA": (500, None, "EXCHANGE_PRINTS_ONLY")} for d in days}
    if odd_basis_day:
        daily[days[-2]] = {"NVDA": (1_000, "tiingo_eod")}  # no stated basis: not in the own ratio
        minutes[days[-2]] = {"NVDA": (100, None, "EXCHANGE_PRINTS_ONLY")}
    minutes["2026-10-01"]["NVDA"] = (today, None, "EXCHANGE_PRINTS_ONLY")
    return _check("US", ["2026-10-01"], days, daily, minutes)[0]


def test_another_basis_is_judged_against_the_tickers_own_ratio_not_the_absolute_floor() -> None:
    # Exchange prints ≈ half the consolidated tape every day: the basis alone is no fault.
    ok = _us(20, 460).verdict("2026-10-01", "NVDA", 460)
    assert (ok.code, ok.healthy, ok.ppm, ok.own_median_ppm) == (
        "WITHIN_OWN_RATIO",
        True,
        460_000,
        500_000,
    )
    # 50 % of its own ratio is the floor (a half-day gap); 49.8 % is short.
    assert _us(20, 250).verdict("2026-10-01", "NVDA", 250).code == "WITHIN_OWN_RATIO"
    short = _us(20, 249)
    got = short.verdict("2026-10-01", "NVDA", 249)
    assert (got.code, got.healthy, got.own_median_ppm) == (
        "MINUTES_SHORT_VS_OWN_RATIO",
        False,
        500_000,
    )
    assert short.report()["short"][0]["code"] == "MINUTES_SHORT_VS_OWN_RATIO"
    # Fewer than 20 comparable sessions: unjudged, never HEALTHY.
    assert _us(19, 500).verdict("2026-10-01", "NVDA", 500).code == "OWN_RATIO_HISTORY_SHORT"
    # A session whose bar has another basis is not one of the 20.
    assert (
        _us(19, 500, odd_basis_day=True).verdict("2026-10-01", "NVDA", 500).code
        == "OWN_RATIO_HISTORY_SHORT"
    )


def test_the_rows_lineage_names_the_daily_read_and_creon_runs_are_counted_unjudged() -> None:
    day = "2026-10-16"
    check, _ = _check("KR", [day], [day], {}, {})
    assert check.lineage(day) == "D1 bars/market=KR/tf=D1/period=2026-10@gen-3"
    report = dc.unchecked_report(4)
    assert report["counts"] == {"BASIS_UNSTATED": 4} and report["rule"] == dc.DAILY_CHECK_RULE
