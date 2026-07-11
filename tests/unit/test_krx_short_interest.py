"""KRX 공매도 잔고 어댑터 테스트 (Phase 1-B P2).

순수 파서만(네트워크 없음). 라이브 컬럼 실측 확정(2026-05-31 authed probe):
['공매도잔고','상장주식수','공매도금액','시가총액','비중'], index=날짜.
"""
from __future__ import annotations

import math

import pandas as pd
import pytest
from trade.observe.providers.krx_short_interest import (
    KrxShortParseError,
    fetch_short_balance,
    parse_short_balance_frame,
)
from trade.strategy.signals.flow_signals.short_interest import compute_short_signal


def _frame(rows: list[tuple[str, float, float]]) -> pd.DataFrame:
    """rows = [(date, 비중, 공매도잔고)] → 실측 스키마 프레임."""
    idx = pd.to_datetime([r[0] for r in rows])
    return pd.DataFrame(
        {
            "공매도잔고": [r[2] for r in rows],
            "상장주식수": [1_000_000 for _ in rows],
            "공매도금액": [0 for _ in rows],
            "시가총액": [0 for _ in rows],
            "비중": [r[1] for r in rows],
        },
        index=idx,
    )


def test_parse_maps_ratio_and_balance_ascending():
    df = _frame([
        ("2025-05-21", 5.0, 5000.0),
        ("2025-05-22", 4.0, 4000.0),
        ("2025-05-23", 3.0, 3000.0),
    ])
    days = parse_short_balance_frame(df)
    assert [d.date for d in days] == ["20250521", "20250522", "20250523"]
    assert days[-1].short_ratio_pct == 3.0
    assert days[-1].balance_qty == 3000.0
    assert days[0].short_ratio_pct == 5.0


def test_parse_missing_ratio_column_raises():
    df = _frame([("2025-05-23", 3.0, 3000.0)]).drop(columns=["비중"])
    with pytest.raises(KrxShortParseError):
        parse_short_balance_frame(df)


def test_parse_missing_balance_column_raises():
    df = _frame([("2025-05-23", 3.0, 3000.0)]).drop(columns=["공매도잔고"])
    with pytest.raises(KrxShortParseError):
        parse_short_balance_frame(df)


def test_parse_empty_returns_empty():
    assert parse_short_balance_frame(pd.DataFrame()) == []


def test_parse_sorts_unsorted_ascending():
    df = _frame([
        ("2025-05-23", 3.0, 3000.0),
        ("2025-05-21", 5.0, 5000.0),
        ("2025-05-22", 4.0, 4000.0),
    ])
    days = parse_short_balance_frame(df)
    assert [d.date for d in days] == ["20250521", "20250522", "20250523"]


def test_parse_nan_ratio_passes_through():
    df = _frame([("2025-05-23", float("nan"), 3000.0)])
    days = parse_short_balance_frame(df)
    assert math.isnan(days[0].short_ratio_pct)


def test_parse_string_index():
    df = pd.DataFrame(
        {"비중": [3.0], "공매도잔고": [3000.0]},
        index=["2025-05-23"],
    )
    days = parse_short_balance_frame(df)
    assert days[0].date == "20250523"


def test_fetch_injected():
    captured = {}

    def fake(fd, td, tk):
        captured["args"] = (fd, td, tk)
        return _frame([("2025-05-22", 4.0, 4000.0), ("2025-05-23", 3.0, 3000.0)])

    days = fetch_short_balance("005930", "20250522", "20250523", fetch_fn=fake)
    assert captured["args"] == ("20250522", "20250523", "005930")
    assert len(days) == 2
    assert days[-1].short_ratio_pct == 3.0


def test_fetch_empty_returns_empty():
    days = fetch_short_balance(
        "005930", "20250522", "20250523", fetch_fn=lambda *_: pd.DataFrame()
    )
    assert days == []


def test_end_to_end_adapter_to_short_signal():
    # 잔고 비중 급감(커버) → cover_meets
    df = _frame([
        ("2025-05-16", 5.0, 5000.0),
        ("2025-05-19", 4.5, 4500.0),
        ("2025-05-20", 4.0, 4000.0),
        ("2025-05-21", 3.5, 3500.0),
        ("2025-05-22", 3.2, 3200.0),
        ("2025-05-23", 3.0, 3000.0),
    ])
    days = fetch_short_balance("005930", "x", "y", fetch_fn=lambda *_: df)
    sig = compute_short_signal(days)
    assert sig.cover_meets is True
    assert sig.cover_drop == pytest.approx(0.40)
    assert sig.latest_balance_qty == 3000.0
