"""KrxBoardContextProvider — SH-8.11 KIS 지수 캐시 재사용 + KIS 1차 수급(KRX 폴백) (SH-8.16).

fetch 콜러블 주입으로 무네트워크 검증: 지수 캐시 read(완료봉 필터·look-ahead), 수급 KIS 1차·KRX
폴백(board 단위 전환), fail-soft + blank_reasons(레짐 사망 비침묵), lazy 1콜 캐시.
"""
from datetime import datetime, timedelta

import pytest
from trade.observe.providers.krx_board_context import (
    _FLOW_LOOKBACK_DAYS,
    KrxBoardContextProvider,
)
from trade.shared.contracts.daily_bar import DailyBar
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


# ── index bars (SH-8.11 KIS 캐시 READ) ────────────────────────────────────────

def test_index_reads_cache_per_board():
    calls = []

    def fake_index(board):
        calls.append(board)
        return (_bar("20260530"),)

    p = KrxBoardContextProvider(_LATEST, index_bars_fetch=fake_index)
    assert p.get_index_bars("KOSPI") == (_bar("20260530"),)
    assert p.get_index_bars("KOSDAQ") == (_bar("20260530"),)
    assert calls == ["KOSPI", "KOSDAQ"]  # board 단위 캐시 read


def test_index_drops_future_bars_lookahead_safe():
    def fake_index(board):
        # includes a bar dated AFTER the completed anchor (forming/clock-skew) → must be dropped
        return (_bar("20260529"), _bar("20260601"), _bar("20260602"))

    p = KrxBoardContextProvider(_LATEST, index_bars_fetch=fake_index)
    bars = p.get_index_bars("KOSPI")
    assert [b.date for b in bars] == ["20260529", "20260601"]  # <= latest only


def test_index_fetch_failure_fail_soft_none_with_reason():
    def boom(board):
        raise RuntimeError("cache read down")

    p = KrxBoardContextProvider(_LATEST, index_bars_fetch=boom)
    assert p.get_index_bars("KOSPI") is None  # honest None, never raises (scan survives)
    assert "KOSPI_index" in p.blank_reasons  # 레짐 사망 비침묵(SH-8.16)


def test_index_empty_yields_none_with_reason():
    p = KrxBoardContextProvider(_LATEST, index_bars_fetch=lambda b: ())
    assert p.get_index_bars("KOSPI") is None
    assert "KOSPI_index" in p.blank_reasons  # 캐시 미충전 사유


def test_index_unknown_board_none_no_fetch():
    calls = []
    p = KrxBoardContextProvider(_LATEST, index_bars_fetch=lambda b: calls.append(1) or ())
    assert p.get_index_bars("KONEX") is None
    assert calls == []  # unknown board → no fetch attempted


def test_index_cached_one_call_per_board():
    calls = []

    def fake_index(board):
        calls.append(board)
        return (_bar("20260530"),)

    p = KrxBoardContextProvider(_LATEST, index_bars_fetch=fake_index)
    p.get_index_bars("KOSPI")
    p.get_index_bars("KOSPI")  # cached — no 2nd read
    assert calls == ["KOSPI"]


def test_index_none_result_is_cached():
    calls = []

    def boom(board):
        calls.append(1)
        raise RuntimeError("x")

    p = KrxBoardContextProvider(_LATEST, index_bars_fetch=boom)
    assert p.get_index_bars("KOSPI") is None
    assert p.get_index_bars("KOSPI") is None
    assert calls == [1]  # failure cached too — still one read


def test_index_stale_series_still_returned_no_reason():
    # 캐시 최신봉이 anchor 미도달(전일) → soft 축이라 계속 쓰되 blank_reason 은 남기지 않는다.
    p = KrxBoardContextProvider(_LATEST, index_bars_fetch=lambda b: (_bar("20260528"),))
    bars = p.get_index_bars("KOSPI")
    assert [b.date for b in bars] == ["20260528"]
    assert "KOSPI_index" not in p.blank_reasons


# ── investor flow (KIS 1차 · KRX 폴백) ────────────────────────────────────────

def test_flow_kis_primary_used_and_window():
    kis_calls = []

    def fake_kis(board, start, end):
        kis_calls.append((board, start, end))
        return [_flow("20260530")]

    def fake_krx(board, start, end):
        raise AssertionError("KRX must not be called when KIS returns rows")

    p = KrxBoardContextProvider(_LATEST, kis_flow_fetch=fake_kis, krx_flow_fetch=fake_krx)
    assert p.get_investor_flow("KOSPI") == (_flow("20260530"),)
    assert p.provenance["KOSPI"] == "kis"

    expected_start = (datetime.strptime(_LATEST, "%Y%m%d")
                      - timedelta(days=_FLOW_LOOKBACK_DAYS)).strftime("%Y%m%d")
    assert kis_calls[0] == ("KOSPI", expected_start, _LATEST)


def test_flow_falls_back_to_krx_when_kis_empty():
    def fake_krx(board, start, end):
        return [_flow("20260530")]

    p = KrxBoardContextProvider(
        _LATEST, kis_flow_fetch=lambda b, s, e: [], krx_flow_fetch=fake_krx
    )
    assert p.get_investor_flow("KOSPI") == (_flow("20260530"),)
    assert p.provenance["KOSPI"] == "krx"  # board 단위 폴백(시리즈 혼합 없음)


def test_flow_falls_back_to_krx_when_kis_raises():
    def boom(board, start, end):
        raise RuntimeError("kis auth fail")

    p = KrxBoardContextProvider(
        _LATEST, kis_flow_fetch=boom, krx_flow_fetch=lambda b, s, e: [_flow("20260530")]
    )
    assert p.get_investor_flow("KOSPI") == (_flow("20260530"),)
    assert p.provenance["KOSPI"] == "krx"


def test_flow_both_sources_empty_none_with_reason():
    # SH-8.16 핵심: 두 소스 다 죽으면 껍데기(None 침묵)가 아니라 사유를 남긴다.
    p = KrxBoardContextProvider(
        _LATEST, kis_flow_fetch=lambda b, s, e: [], krx_flow_fetch=lambda b, s, e: []
    )
    assert p.get_investor_flow("KOSPI") is None
    assert "KOSPI_flow" in p.blank_reasons
    assert "KOSPI" not in p.provenance


def test_flow_drops_future_days():
    def fake_kis(board, start, end):
        return [_flow("20260529"), _flow("20260601"), _flow("20260603")]

    p = KrxBoardContextProvider(_LATEST, kis_flow_fetch=fake_kis, krx_flow_fetch=lambda b, s, e: [])
    days = p.get_investor_flow("KOSPI")
    assert [d.date for d in days] == ["20260529", "20260601"]


def test_flow_unknown_board_none_no_fetch():
    calls = []
    p = KrxBoardContextProvider(
        _LATEST, kis_flow_fetch=lambda b, s, e: calls.append(1) or [], krx_flow_fetch=lambda b, s, e: []
    )
    assert p.get_investor_flow("KONEX") is None
    assert calls == []


def test_flow_cached_one_call_per_board():
    calls = []

    def fake_kis(board, start, end):
        calls.append(board)
        return [_flow("20260530")]

    p = KrxBoardContextProvider(_LATEST, kis_flow_fetch=fake_kis, krx_flow_fetch=lambda b, s, e: [])
    p.get_investor_flow("KOSDAQ")
    p.get_investor_flow("KOSDAQ")
    assert calls == ["KOSDAQ"]


def test_no_kis_client_uses_krx_only():
    # kis_client=None → 기본 KIS fetch 는 빈 결과 → KRX 폴백(자격증명 부재 fail-soft 강등).
    p = KrxBoardContextProvider(_LATEST, krx_flow_fetch=lambda b, s, e: [_flow("20260530")])
    assert p.get_investor_flow("KOSPI") == (_flow("20260530"),)
    assert p.provenance["KOSPI"] == "krx"
