"""Tests for the KIS inquire-daily-itemchartprice parser + history paginator."""
from __future__ import annotations

from datetime import datetime, timedelta

import pytest

from stockbot.markets.kr.feed.kis_daily_records import (
    DAILY_PAGE_MAX_ROWS,
    build_daily_chart_params,
    fetch_daily_history,
    parse_daily_bars,
)


def _row(date, o="100", h="110", low="90", c="105", vol="1000"):
    return {
        "stck_bsop_date": date, "stck_oprc": o, "stck_hgpr": h,
        "stck_lwpr": low, "stck_clpr": c, "acml_vol": vol,
    }


def test_sorts_newest_first_to_chronological():
    # KIS returns output2 newest-first; parser must emit oldest-first.
    payload = {"output2": [_row("20260103"), _row("20260102"), _row("20260101")]}
    bars = parse_daily_bars(payload)
    assert [b.date for b in bars] == ["20260101", "20260102", "20260103"]
    assert bars[-1].close == 105.0


def test_empty_or_missing_output2():
    assert parse_daily_bars({}) == []
    assert parse_daily_bars({"output2": []}) == []
    assert parse_daily_bars({"output2": None}) == []
    assert parse_daily_bars({"output2": "garbage"}) == []


def test_skips_malformed_rows():
    payload = {"output2": [
        _row("20260101"),
        {"not": "a bar"},                       # missing fields
        _row("2026010", h="110"),               # bad date length
        _row("20260102", c="-nan"),             # unparseable close
        _row("20260103", vol="abc"),            # unparseable volume
        _row("20260104"),
    ]}
    bars = parse_daily_bars(payload)
    assert [b.date for b in bars] == ["20260101", "20260104"]


def test_zero_or_negative_price_skipped():
    payload = {"output2": [_row("20260101", c="0"), _row("20260102")]}
    bars = parse_daily_bars(payload)
    assert [b.date for b in bars] == ["20260102"]


def test_zero_volume_is_kept():
    # Volume may legitimately be 0 (a halted day); only negative/non-finite is rejected.
    payload = {"output2": [_row("20260101", vol="0")]}
    bars = parse_daily_bars(payload)
    assert len(bars) == 1 and bars[0].volume == 0.0


def test_impossible_ohlc_range_is_rejected_with_reason(caplog):
    payload = {"output2": [
        _row("20260101", o="100", h="101", low="99", c="102"),
        _row("20260102"),
    ]}

    bars = parse_daily_bars(payload)

    assert [bar.date for bar in bars] == ["20260102"]
    assert "OHLC_RANGE_IMPOSSIBLE" in caplog.text


def test_duplicate_trading_day_collapses_to_first_occurrence():
    # Concatenated pages can repeat a boundary day; ChartSeries requires strict chronology.
    payload = {"output2": [_row("20260102", c="105"), _row("20260102", c="999"), _row("20260101")]}
    bars = parse_daily_bars(payload)
    assert [b.date for b in bars] == ["20260101", "20260102"]
    assert bars[-1].close == 105.0


# -- fetch_daily_history -------------------------------------------------------------


class _FakeDailyApi:
    """KIS-faithful stub: <=100 rows/call, newest-first, honours FID_INPUT_DATE_2.

    Behaviour mirrors scripts/probe_kis_daily_paging.py (2026-08-02, 005930): the record
    cap — not the requested span — bounds one call, and the end date is inclusive.
    """

    def __init__(self, *, listed_from: str = "20200101", page_rows: int = DAILY_PAGE_MAX_ROWS):
        self.listed_from = listed_from
        self.page_rows = page_rows
        self.calls: list[tuple[str, str]] = []

    def __call__(self, start: str, end: str) -> dict:
        self.calls.append((start, end))
        rows = []
        day = datetime.strptime(end, "%Y%m%d")
        floor = max(datetime.strptime(start, "%Y%m%d"), datetime.strptime(self.listed_from, "%Y%m%d"))
        while len(rows) < self.page_rows and day >= floor:
            if day.weekday() < 5:  # 주말 제외 — 거래일만
                rows.append(_row(day.strftime("%Y%m%d")))
            day -= timedelta(days=1)
        return {"output2": rows}


def test_pages_backwards_until_target_reached():
    api = _FakeDailyApi()
    bars = fetch_daily_history(
        api, start_yyyymmdd="20220101", end_yyyymmdd="20260731", target_bars=750
    )
    assert len(bars) == 750
    dates = [b.date for b in bars]
    assert dates == sorted(dates) and len(set(dates)) == 750
    assert dates[-1] == "20260731"
    assert len(api.calls) == 8  # 100행/콜 캡 -> ceil(750/100)
    # 커서는 직전 페이지 최고일-1D 로 내려간다(경계 제외 = 중복 0).
    assert api.calls[0][1] == "20260731"
    assert api.calls[1][1] < api.calls[0][1]


def test_stops_when_history_runs_out_and_returns_what_exists():
    api = _FakeDailyApi(listed_from="20260601")
    bars = fetch_daily_history(
        api, start_yyyymmdd="20220101", end_yyyymmdd="20260731", target_bars=750
    )
    assert [b.date for b in bars] == sorted({b.date for b in bars})
    assert bars[0].date == "20260601"
    assert bars[-1].date == "20260731"
    assert len(api.calls) == 2  # 1페이지(43행) + 빈 페이지 1회로 종료


def test_first_page_failure_propagates():
    def boom(start: str, end: str) -> dict:
        raise RuntimeError("kis down")

    with pytest.raises(RuntimeError, match="kis down"):
        fetch_daily_history(
            boom, start_yyyymmdd="20220101", end_yyyymmdd="20260731", target_bars=750
        )


def test_later_page_failure_keeps_contiguous_recent_slice():
    api = _FakeDailyApi()
    calls: list[int] = []

    def flaky(start: str, end: str) -> dict:
        calls.append(1)
        if len(calls) >= 3:
            raise RuntimeError("rate limited")
        return api(start, end)

    bars = fetch_daily_history(
        flaky, start_yyyymmdd="20220101", end_yyyymmdd="20260731", target_bars=750
    )
    assert len(bars) == 200  # 2페이지분만 확보 — 최근 끝은 그대로
    assert bars[-1].date == "20260731"
    dates = [b.date for b in bars]
    assert dates == sorted(dates) and len(set(dates)) == len(dates)


def test_boundary_duplicate_rows_are_deduped_not_fatal():
    """KIS 경계가 포함형으로 바뀌어도(probe D-2a 형태) 중복 없는 시계열을 낸다."""
    pages = [
        {"output2": [_row("20260105"), _row("20260102")]},
        {"output2": [_row("20260102"), _row("20260101")]},  # 경계일 재등장
        {"output2": []},
    ]
    seen: list[tuple[str, str]] = []

    def fetch(start: str, end: str) -> dict:
        seen.append((start, end))
        return pages[min(len(seen) - 1, len(pages) - 1)]

    bars = fetch_daily_history(
        fetch, start_yyyymmdd="20251201", end_yyyymmdd="20260105", target_bars=750
    )
    assert [b.date for b in bars] == ["20260101", "20260102", "20260105"]


def test_page_without_parseable_date_stops_pagination():
    pages = [
        {"output2": [_row("20260105"), _row("20260102")]},
        {"output2": [{"junk": "1"}]},
    ]
    index = {"n": 0}

    def fetch(start: str, end: str) -> dict:
        page = pages[min(index["n"], len(pages) - 1)]
        index["n"] += 1
        return page

    bars = fetch_daily_history(
        fetch, start_yyyymmdd="20251201", end_yyyymmdd="20260105", target_bars=750
    )
    assert [b.date for b in bars] == ["20260102", "20260105"]
    assert index["n"] == 2


def test_max_pages_bounds_the_call_budget():
    api = _FakeDailyApi()
    fetch_daily_history(
        api, start_yyyymmdd="20220101", end_yyyymmdd="20260731",
        target_bars=750, max_pages=3,
    )
    assert len(api.calls) == 3


def test_rejects_invalid_bounds():
    api = _FakeDailyApi()
    with pytest.raises(ValueError, match="YYYYMMDD"):
        fetch_daily_history(api, start_yyyymmdd="2022", end_yyyymmdd="20260731", target_bars=10)
    with pytest.raises(ValueError, match="not a real date"):
        fetch_daily_history(
            api, start_yyyymmdd="20220231", end_yyyymmdd="20260731", target_bars=10
        )
    with pytest.raises(ValueError, match="must not be after"):
        fetch_daily_history(
            api, start_yyyymmdd="20260801", end_yyyymmdd="20260731", target_bars=10
        )
    with pytest.raises(ValueError, match="target_bars"):
        fetch_daily_history(api, start_yyyymmdd="20220101", end_yyyymmdd="20260731", target_bars=0)
    with pytest.raises(ValueError, match="max_pages"):
        fetch_daily_history(
            api, start_yyyymmdd="20220101", end_yyyymmdd="20260731", target_bars=10, max_pages=0
        )


def test_build_daily_chart_params_matches_live_key_set():
    params = build_daily_chart_params(
        "005930", start_yyyymmdd="20220101", end_yyyymmdd="20260731"
    )
    assert params == {
        "FID_COND_MRKT_DIV_CODE": "J",
        "FID_INPUT_ISCD": "005930",
        "FID_INPUT_DATE_1": "20220101",
        "FID_INPUT_DATE_2": "20260731",
        "FID_PERIOD_DIV_CODE": "D",
        "FID_ORG_ADJ_PRC": "0",
    }
