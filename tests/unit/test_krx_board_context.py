"""KrxBoardContextProvider — KOSPI/KOSDAQ 지수 일봉 + 시장 투자자 순매수 (flow/03 F7-A 입력).

fetch 콜러블 주입으로 무네트워크 검증: board→ticker/윈도우 매핑, 완료봉 필터(look-ahead), fail-soft,
lazy 1콜 캐시. 실 파서 재사용(parse_ohlcv_history_frame / parse_investor_flow_frame)은 각 모듈 테스트가 커버.
"""
from datetime import datetime, timedelta

import pytest
from trade.observe.market_data.daily_bar import DailyBar
from trade.observe.providers.krx_board_context import (
    _FLOW_LOOKBACK_DAYS,
    _INDEX_LOOKBACK_DAYS,
    KrxBoardContextProvider,
)
from trade.strategy.signals.flow_signals.supply_flow import InvestorFlowDay

_LATEST = "20260601"


def _bar(date: str, close: float = 2000.0) -> DailyBar:
    return DailyBar(date=date, open=close, high=close * 1.01, low=close * 0.99,
                    close=close, volume=1_000_000.0)


def _flow(date: str, f: float = 1.0, i: float = 1.0) -> InvestorFlowDay:
    return InvestorFlowDay(date=date, foreign_net=f, inst_net=i)


# ── construction guards ──────────────────────────────────────────────────────

def test_bad_latest_date_raises():
    with pytest.raises(ValueError):
        KrxBoardContextProvider("2026-06-01")  # not YYYYMMDD


def test_non_kr_market_raises():
    with pytest.raises(ValueError):
        KrxBoardContextProvider(_LATEST, market="US")


# ── index bars ───────────────────────────────────────────────────────────────

def test_index_maps_board_to_ticker_and_window():
    calls = []

    def fake_index(start, end, ticker):
        calls.append((start, end, ticker))
        return (_bar("20260530"),)

    p = KrxBoardContextProvider(_LATEST, index_fetch=fake_index)
    assert p.get_index_bars("KOSPI") == (_bar("20260530"),)
    assert p.get_index_bars("KOSDAQ") == (_bar("20260530"),)

    expected_start = (datetime.strptime(_LATEST, "%Y%m%d")
                      - timedelta(days=_INDEX_LOOKBACK_DAYS)).strftime("%Y%m%d")
    assert calls[0] == (expected_start, _LATEST, "1001")   # KOSPI = 1001
    assert calls[1] == (expected_start, _LATEST, "2001")   # KOSDAQ = 2001


def test_index_drops_future_bars_lookahead_safe():
    def fake_index(start, end, ticker):
        # includes a bar dated AFTER the completed anchor (forming/clock-skew) → must be dropped
        return (_bar("20260529"), _bar("20260601"), _bar("20260602"))

    p = KrxBoardContextProvider(_LATEST, index_fetch=fake_index)
    bars = p.get_index_bars("KOSPI")
    assert [b.date for b in bars] == ["20260529", "20260601"]  # <= latest only


def test_index_fetch_failure_fail_soft_none():
    def boom(start, end, ticker):
        raise RuntimeError("krx down")

    p = KrxBoardContextProvider(_LATEST, index_fetch=boom)
    assert p.get_index_bars("KOSPI") is None  # honest None, never raises (scan survives)


def test_index_empty_yields_none():
    p = KrxBoardContextProvider(_LATEST, index_fetch=lambda s, e, t: ())
    assert p.get_index_bars("KOSPI") is None


def test_index_unknown_board_none_no_fetch():
    calls = []
    p = KrxBoardContextProvider(_LATEST, index_fetch=lambda s, e, t: calls.append(1) or ())
    assert p.get_index_bars("KONEX") is None
    assert calls == []  # unknown board → no fetch attempted


def test_index_cached_one_call_per_board():
    calls = []

    def fake_index(start, end, ticker):
        calls.append(ticker)
        return (_bar("20260530"),)

    p = KrxBoardContextProvider(_LATEST, index_fetch=fake_index)
    p.get_index_bars("KOSPI")
    p.get_index_bars("KOSPI")  # cached — no 2nd fetch
    assert calls == ["1001"]


def test_index_none_result_is_cached():
    calls = []

    def boom(start, end, ticker):
        calls.append(1)
        raise RuntimeError("x")

    p = KrxBoardContextProvider(_LATEST, index_fetch=boom)
    assert p.get_index_bars("KOSPI") is None
    assert p.get_index_bars("KOSPI") is None
    assert calls == [1]  # failure cached too — still one call


# ── investor flow ────────────────────────────────────────────────────────────

def test_flow_passes_board_and_window():
    calls = []

    def fake_flow(board, start, end):
        calls.append((board, start, end))
        return [_flow("20260530")]

    p = KrxBoardContextProvider(_LATEST, flow_fetch=fake_flow)
    assert p.get_investor_flow("KOSPI") == (_flow("20260530"),)

    expected_start = (datetime.strptime(_LATEST, "%Y%m%d")
                      - timedelta(days=_FLOW_LOOKBACK_DAYS)).strftime("%Y%m%d")
    assert calls[0] == ("KOSPI", expected_start, _LATEST)


def test_flow_drops_future_days():
    def fake_flow(board, start, end):
        return [_flow("20260529"), _flow("20260601"), _flow("20260603")]

    p = KrxBoardContextProvider(_LATEST, flow_fetch=fake_flow)
    days = p.get_investor_flow("KOSPI")
    assert [d.date for d in days] == ["20260529", "20260601"]


def test_flow_fetch_failure_fail_soft_none():
    def boom(board, start, end):
        raise RuntimeError("pykrx logout")

    p = KrxBoardContextProvider(_LATEST, flow_fetch=boom)
    assert p.get_investor_flow("KOSPI") is None


def test_flow_empty_none_and_unknown_board_none():
    p = KrxBoardContextProvider(_LATEST, flow_fetch=lambda b, s, e: [])
    assert p.get_investor_flow("KOSPI") is None

    calls = []
    p2 = KrxBoardContextProvider(_LATEST, flow_fetch=lambda b, s, e: calls.append(1) or [])
    assert p2.get_investor_flow("KONEX") is None
    assert calls == []


def test_flow_cached_one_call_per_board():
    calls = []

    def fake_flow(board, start, end):
        calls.append(board)
        return [_flow("20260530")]

    p = KrxBoardContextProvider(_LATEST, flow_fetch=fake_flow)
    p.get_investor_flow("KOSDAQ")
    p.get_investor_flow("KOSDAQ")
    assert calls == ["KOSDAQ"]
