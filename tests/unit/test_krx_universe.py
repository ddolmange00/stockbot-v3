"""시총 universe 빌더 테스트 (Phase 1-B L1).

라이브 컬럼 실측 확정(2026-05-31 authed probe):
['종가','시가총액','거래량','거래대금','상장주식수'], index=티커.

분기 테이블(원칙 H): 매핑/필수컬럼/빈/임계값 경계/비유한 제외/래퍼/e2e.
"""
from __future__ import annotations

import pandas as pd
import pytest

from v3_discord.scanner.datasources.krx_universe import (
    KR_MIN_MARKET_CAP_KRW,
    KR_MIN_TURNOVER_KRW,
    KrxUniverseParseError,
    UniverseParams,
    UniverseRow,
    fetch_universe,
    filter_universe_rows,
    parse_market_cap_frame,
    passes_kr_universe,
)

_BIG_MCAP = KR_MIN_MARKET_CAP_KRW * 2
_BIG_TURNOVER = KR_MIN_TURNOVER_KRW * 2


def _frame(rows: list[tuple[str, float, float, float, float, float]]) -> pd.DataFrame:
    """rows = [(ticker, 종가, 시가총액, 거래량, 거래대금, 상장주식수)]."""
    return pd.DataFrame(
        {
            "종가": [r[1] for r in rows],
            "시가총액": [r[2] for r in rows],
            "거래량": [r[3] for r in rows],
            "거래대금": [r[4] for r in rows],
            "상장주식수": [r[5] for r in rows],
        },
        index=[r[0] for r in rows],
    )


# ── parser ────────────────────────────────────────────────────────────────
def test_parse_maps_columns():
    df = _frame([("005930", 55000.0, _BIG_MCAP, 1000.0, _BIG_TURNOVER, 5_900_000.0)])
    rows = parse_market_cap_frame(df)
    assert len(rows) == 1
    r = rows[0]
    assert r.ticker == "005930"
    assert r.close == 55000.0
    assert r.market_cap_krw == _BIG_MCAP
    assert r.turnover_krw == _BIG_TURNOVER
    assert r.volume == 1000.0
    assert r.shares == 5_900_000.0


def test_parse_missing_column_raises():
    df = _frame([("005930", 1.0, 1.0, 1.0, 1.0, 1.0)]).drop(columns=["시가총액"])
    with pytest.raises(KrxUniverseParseError):
        parse_market_cap_frame(df)


def test_parse_empty_returns_empty():
    assert parse_market_cap_frame(pd.DataFrame()) == []


def test_parse_preserves_nan():
    df = _frame([("000001", float("nan"), _BIG_MCAP, 0.0, 0.0, 100.0)])
    rows = parse_market_cap_frame(df)
    assert rows[0].turnover_krw == 0.0
    import math

    assert math.isnan(rows[0].close)


# ── predicate / filter ──────────────────────────────────────────────────────
def test_passes_typical_large_liquid():
    assert passes_kr_universe(
        market_cap_krw=_BIG_MCAP, close=10000.0, turnover_krw=_BIG_TURNOVER
    )


def test_fails_small_market_cap():
    assert not passes_kr_universe(
        market_cap_krw=KR_MIN_MARKET_CAP_KRW - 1, close=10000.0, turnover_krw=_BIG_TURNOVER
    )


def test_fails_low_turnover():
    assert not passes_kr_universe(
        market_cap_krw=_BIG_MCAP, close=10000.0, turnover_krw=KR_MIN_TURNOVER_KRW - 1
    )


def test_fails_price_below_floor():
    assert not passes_kr_universe(
        market_cap_krw=_BIG_MCAP, close=499.0, turnover_krw=_BIG_TURNOVER
    )


def test_fails_price_above_ceiling():
    assert not passes_kr_universe(
        market_cap_krw=_BIG_MCAP, close=500_001.0, turnover_krw=_BIG_TURNOVER
    )


def test_nan_market_cap_excluded():
    assert not passes_kr_universe(
        market_cap_krw=float("nan"), close=10000.0, turnover_krw=_BIG_TURNOVER
    )


def test_filter_rows_excludes_failing():
    rows = [
        UniverseRow("BIG", 10000.0, _BIG_MCAP, _BIG_TURNOVER),  # pass
        UniverseRow("SMALL", 10000.0, 1_000.0, _BIG_TURNOVER),  # 시총 미달
        UniverseRow("PENNY", 100.0, _BIG_MCAP, _BIG_TURNOVER),  # 가격 미달
        UniverseRow("ILLIQ", 10000.0, _BIG_MCAP, 1_000.0),  # 거래대금 미달
    ]
    kept = filter_universe_rows(rows)
    assert [r.ticker for r in kept] == ["BIG"]


def test_filter_custom_params_loosens():
    rows = [UniverseRow("MID", 10000.0, 1_000_000_000.0, 1_000_000.0)]
    assert filter_universe_rows(rows) == []  # default 1000억 미달
    loose = UniverseParams(min_market_cap=1_000_000.0, min_turnover=1_000.0)
    assert len(filter_universe_rows(rows, loose)) == 1


# ── fetch wrapper ───────────────────────────────────────────────────────────
def test_fetch_universe_injected():
    captured = {}

    def fake(date, market):
        captured["args"] = (date, market)
        return _frame([("005930", 55000.0, _BIG_MCAP, 1000.0, _BIG_TURNOVER, 5_900_000.0)])

    rows = fetch_universe("20250523", "KOSPI", fetch_fn=fake)
    assert captured["args"] == ("20250523", "KOSPI")
    assert rows[0].ticker == "005930"


def test_fetch_empty_returns_empty():
    rows = fetch_universe("20250523", "KOSPI", fetch_fn=lambda *_: pd.DataFrame())
    assert rows == []


def test_end_to_end_fetch_then_filter():
    df = _frame([
        ("BIG", 10000.0, _BIG_MCAP, 1000.0, _BIG_TURNOVER, 5_000_000.0),
        ("PENNY", 100.0, _BIG_MCAP, 1000.0, _BIG_TURNOVER, 5_000_000.0),
    ])
    rows = fetch_universe("x", "KOSPI", fetch_fn=lambda *_: df)
    kept = filter_universe_rows(rows)
    assert [r.ticker for r in kept] == ["BIG"]
