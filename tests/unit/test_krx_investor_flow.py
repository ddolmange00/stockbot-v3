"""KRX 투자자 순매수 어댑터 테스트 (Phase 1-B P2).

순수 파서만 테스트(네트워크 없음, 주입 DataFrame). 라이브 컬럼은 2026-05-31 authed
probe 로 실측 확정: ['기관합계','기타법인','개인','외국인합계','전체'], index=날짜.

분기 테이블(원칙 H):
- 정상 프레임 → 매핑·오름차순
- 필수 컬럼 부재 → KrxFlowParseError
- 빈 프레임 → []
- 미정렬 index → 정렬
- NaN 값 통과(supply_flow 가 처리)
- string index 포맷
- fetch_fn 주입 경로
- end-to-end: 어댑터 → supply_flow 시그널
"""
from __future__ import annotations

import math

import pandas as pd
import pytest
from trade.observe.providers.krx_investor_flow import (
    KrxFlowParseError,
    fetch_investor_flow,
    parse_investor_flow_frame,
)
from trade.strategy.signals.flow_signals.supply_flow import compute_supply_flow_signal


def _frame(rows: list[tuple[str, float, float]]) -> pd.DataFrame:
    """rows = [(date_str, 외국인합계, 기관합계)] → 실측 스키마 프레임."""
    idx = pd.to_datetime([r[0] for r in rows])
    return pd.DataFrame(
        {
            "기관합계": [r[2] for r in rows],
            "기타법인": [0 for _ in rows],
            "개인": [0 for _ in rows],
            "외국인합계": [r[1] for r in rows],
            "전체": [0 for _ in rows],
        },
        index=idx,
    )


def test_parse_maps_foreign_and_inst_ascending():
    df = _frame([
        ("2025-05-21", 100.0, 50.0),
        ("2025-05-22", 200.0, 60.0),
        ("2025-05-23", 300.0, 70.0),
    ])
    days = parse_investor_flow_frame(df)
    assert [d.date for d in days] == ["20250521", "20250522", "20250523"]
    assert days[-1].foreign_net == 300.0
    assert days[-1].inst_net == 70.0
    assert days[0].foreign_net == 100.0


def test_parse_missing_foreign_column_raises():
    df = _frame([("2025-05-23", 1.0, 1.0)]).drop(columns=["외국인합계"])
    with pytest.raises(KrxFlowParseError):
        parse_investor_flow_frame(df)


def test_parse_missing_inst_column_raises():
    df = _frame([("2025-05-23", 1.0, 1.0)]).drop(columns=["기관합계"])
    with pytest.raises(KrxFlowParseError):
        parse_investor_flow_frame(df)


def test_parse_empty_frame_returns_empty():
    assert parse_investor_flow_frame(pd.DataFrame()) == []


def test_parse_sorts_unsorted_index_ascending():
    # 최신이 먼저 오는(내림차순) 프레임도 오름차순으로 정규화
    df = _frame([
        ("2025-05-23", 300.0, 70.0),
        ("2025-05-21", 100.0, 50.0),
        ("2025-05-22", 200.0, 60.0),
    ])
    days = parse_investor_flow_frame(df)
    assert [d.date for d in days] == ["20250521", "20250522", "20250523"]
    assert days[-1].foreign_net == 300.0


def test_parse_nan_value_passes_through():
    df = _frame([("2025-05-23", float("nan"), 50.0)])
    days = parse_investor_flow_frame(df)
    assert math.isnan(days[0].foreign_net)
    assert days[0].inst_net == 50.0


def test_parse_string_index_formatted():
    df = pd.DataFrame(
        {"외국인합계": [10.0], "기관합계": [5.0]},
        index=["2025-05-23"],
    )
    days = parse_investor_flow_frame(df)
    assert days[0].date == "20250523"


def test_negative_net_preserved_sign():
    df = _frame([("2025-05-23", -173136697850.0, -113793149850.0)])
    days = parse_investor_flow_frame(df)
    assert days[0].foreign_net == -173136697850.0
    assert days[0].inst_net == -113793149850.0


def test_fetch_investor_flow_injected_fetch():
    captured = {}

    def fake_fetch(fd: str, td: str, tk: str):
        captured["args"] = (fd, td, tk)
        return _frame([
            ("2025-05-22", 10.0, 10.0),
            ("2025-05-23", 20.0, 20.0),
        ])

    days = fetch_investor_flow("005930", "20250522", "20250523", fetch_fn=fake_fetch)
    assert captured["args"] == ("20250522", "20250523", "005930")
    assert len(days) == 2
    assert days[-1].foreign_net == 20.0


def test_fetch_empty_frame_returns_empty():
    days = fetch_investor_flow(
        "005930", "20250522", "20250523", fetch_fn=lambda *_: pd.DataFrame()
    )
    assert days == []


def test_end_to_end_adapter_to_supply_signal():
    # 3일 외인+기관 동반 순매수(가속) → supply_flow 시그널
    df = _frame([
        ("2025-05-21", 10.0, 10.0),
        ("2025-05-22", 20.0, 20.0),
        ("2025-05-23", 30.0, 30.0),
    ])
    days = fetch_investor_flow("005930", "x", "y", fetch_fn=lambda *_: df)
    sig = compute_supply_flow_signal(days)
    assert sig.combined_streak == 3
    assert sig.qualifies is True
    assert sig.accelerating is True
