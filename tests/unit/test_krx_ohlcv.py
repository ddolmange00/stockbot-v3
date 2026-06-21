"""KRX OHLCV 어댑터 테스트 (A-1).

라이브 실측 컬럼명으로 가짜 DataFrame을 만들어 순수 파서 + thin fetch_fn 래퍼를 검증.
네트워크 0 (pykrx 우회).
"""
from __future__ import annotations

import math

import pandas as pd
import pytest

from engine.shared.market_data.daily_bar import DailyBar
from v3_discord.scanner.datasources.krx_ohlcv import (
    KrxOhlcvParseError,
    OhlcvSnapshotRow,
    fetch_ohlcv_by_ticker,
    fetch_ohlcv_history,
    parse_ohlcv_by_ticker_frame,
    parse_ohlcv_history_frame,
)

_BY_TICKER_COLS = ["시가", "고가", "저가", "종가", "거래량", "거래대금", "등락률", "시가총액"]
_BY_DATE_COLS = ["시가", "고가", "저가", "종가", "거래량", "등락률"]


def _by_ticker_df(rows: dict[str, list]) -> pd.DataFrame:
    """index=티커, 라이브 실측 컬럼 8개."""
    return pd.DataFrame.from_dict(rows, orient="index", columns=_BY_TICKER_COLS)


def _by_date_df(index, rows: list[list]) -> pd.DataFrame:
    return pd.DataFrame(rows, index=index, columns=_BY_DATE_COLS)


# --------------------------------------------------------------------------- #
# parse_ohlcv_by_ticker_frame
# --------------------------------------------------------------------------- #

def test_by_ticker_parses_rows_with_market_cap():
    df = _by_ticker_df({
        "005930": [360500, 370000, 342000, 357500, 20745554, 7e12, 2.43, 213e12],
        "000660": [180000, 185000, 178000, 183000, 3_000_000, 5e11, 1.1, 130e12],
    })
    out = parse_ohlcv_by_ticker_frame(df)
    assert set(out) == {"005930", "000660"}
    r = out["005930"]
    assert isinstance(r, OhlcvSnapshotRow)
    assert r.open == 360500.0 and r.high == 370000.0 and r.low == 342000.0
    assert r.close == 357500.0 and r.volume == 20745554.0
    assert r.market_cap_krw == 213e12


def test_by_ticker_empty_frame_returns_empty():
    assert parse_ohlcv_by_ticker_frame(pd.DataFrame()) == {}


def test_by_ticker_missing_column_raises():
    bad = pd.DataFrame.from_dict(
        {"005930": [1, 2, 3, 4, 5]}, orient="index",
        columns=["시가", "고가", "저가", "종가", "거래량"],  # 시가총액 없음
    )
    with pytest.raises(KrxOhlcvParseError, match="시가총액"):
        parse_ohlcv_by_ticker_frame(bad)


def test_by_ticker_nan_cell_preserved_not_fabricated():
    df = _by_ticker_df({
        "HALT": [float("nan")] * 8,
    })
    r = parse_ohlcv_by_ticker_frame(df)["HALT"]
    assert math.isnan(r.close)  # 결손 보존(provider가 제외, 0 날조 아님)


# --------------------------------------------------------------------------- #
# parse_ohlcv_history_frame
# --------------------------------------------------------------------------- #

def test_history_parses_chronological_daily_bars():
    idx = pd.to_datetime(["2026-05-27", "2026-05-28", "2026-05-29"])
    df = _by_date_df(idx, [
        [100, 105, 99, 104, 1000, 1.0],
        [104, 108, 103, 107, 1200, 2.9],
        [107, 110, 106, 109, 900, 1.8],
    ])
    bars = parse_ohlcv_history_frame(df)
    assert len(bars) == 3
    assert all(isinstance(b, DailyBar) for b in bars)
    assert [b.date for b in bars] == ["20260527", "20260528", "20260529"]
    assert bars[0].open == 100.0 and bars[-1].close == 109.0


def test_history_empty_returns_empty_tuple():
    assert parse_ohlcv_history_frame(pd.DataFrame()) == ()


def test_history_missing_column_raises():
    bad = pd.DataFrame([[1, 2, 3]], index=pd.to_datetime(["2026-05-29"]),
                       columns=["시가", "고가", "저가"])
    with pytest.raises(KrxOhlcvParseError):
        parse_ohlcv_history_frame(bad)


def test_history_skips_broken_rows():
    idx = pd.to_datetime(["2026-05-27", "2026-05-28", "2026-05-29"])
    df = _by_date_df(idx, [
        [100, 105, 99, 104, 1000, 1.0],
        [0, 0, 0, 0, 0, 0.0],            # 0 가격 → skip
        [107, 110, 106, 109, float("nan"), 1.8],  # NaN volume → skip
    ])
    bars = parse_ohlcv_history_frame(df)
    assert [b.date for b in bars] == ["20260527"]


def test_history_sorts_unsorted_index():
    idx = pd.to_datetime(["2026-05-29", "2026-05-27", "2026-05-28"])
    df = _by_date_df(idx, [
        [107, 110, 106, 109, 900, 1.8],
        [100, 105, 99, 104, 1000, 1.0],
        [104, 108, 103, 107, 1200, 2.9],
    ])
    bars = parse_ohlcv_history_frame(df)
    assert [b.date for b in bars] == ["20260527", "20260528", "20260529"]


def test_history_string_index_yyyymmdd():
    df = _by_date_df(["20260527", "20260528"], [
        [100, 105, 99, 104, 1000, 1.0],
        [104, 108, 103, 107, 1200, 2.9],
    ])
    bars = parse_ohlcv_history_frame(df)
    assert [b.date for b in bars] == ["20260527", "20260528"]


# --------------------------------------------------------------------------- #
# thin fetchers (fetch_fn injection)
# --------------------------------------------------------------------------- #

def test_fetch_by_ticker_uses_injected_fn():
    captured = {}

    def fake(date, market):
        captured["args"] = (date, market)
        return _by_ticker_df({"005930": [1, 2, 1, 2, 100, 200, 0.0, 1e12]})

    out = fetch_ohlcv_by_ticker("20260602", "KOSPI", fetch_fn=fake)
    assert captured["args"] == ("20260602", "KOSPI")
    assert out["005930"].close == 2.0


def test_fetch_history_uses_injected_fn():
    captured = {}

    def fake(start, end, ticker):
        captured["args"] = (start, end, ticker)
        return _by_date_df(pd.to_datetime(["2026-05-29"]), [[100, 105, 99, 104, 1000, 1.0]])

    bars = fetch_ohlcv_history("20260101", "20260602", "005930", fetch_fn=fake)
    assert captured["args"] == ("20260101", "20260602", "005930")
    assert bars[0].date == "20260529"
