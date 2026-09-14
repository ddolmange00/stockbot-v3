"""A-scout (prior-first) — 구조 근접 후보의 완화 RVOL floor(structural rescue) 검증.

정책: 비구조 후보는 min_rvol(1.5) floor · 구조 근접(level_score >= rescue_level_min) 후보는 완화된
rescue_rvol_min(1.0) floor. 둘 다 min_scout_score(40) 게이트 통과 필수. 하류 activation(rvol_confirm)이
진입 시 볼륨 확인 → recall만↑(나쁜 진입 0). 볼륨은 돌파에서 터진다(O'Neil/Minervini 베이스빌딩 prior).
"""
from __future__ import annotations

from stockbot.shared.contracts.scanner_models import BarData
from stockbot.strategies.signals.route.cheap_scout_runner import run_scout


def _bar(symbol: str, **over) -> BarData:
    d = {
        "symbol": symbol, "trading_date": "20260714",
        "open": 9900.0, "high": 10100.0, "low": 9800.0, "close": 10000.0,
        "volume": 1_000_000, "market_cap_krw": 200_000_000_000, "avg_volume_20": 125_000.0,
        "atr_14": 200.0, "rvol": 8.0,
        "prior_high": 10050.0, "prior_low": 9700.0, "vwap": 9990.0,  # vwap 밀착(구조)
    }
    d.update(over)
    return BarData(**d)


def _far():
    # 모든 레벨 >2ATR(=400) 원거리 → level_score 0(비구조).
    return {"prior_high": 11000.0, "prior_low": 9000.0, "vwap": 11000.0}


def test_structural_rescue_scouts_low_rvol():
    # rvol 1.0(< 1.5 floor) 이지만 vwap 밀착(level ~97) → structural rescue → scouted.
    res = run_scout({"S": _bar("S", rvol=1.0)})
    assert len(res) == 1 and res[0].symbol == "S"


def test_nonstructural_low_rvol_dropped():
    # rvol 1.0 + 레벨 원거리(level 0) → rescue 없음 → drop.
    assert run_scout({"S": _bar("S", rvol=1.0, **_far())}) == []


def test_structural_below_liquidity_floor_dropped():
    # 구조 근접이어도 rvol 0.5(< rescue_rvol_min 1.0) → 유동성 최소선 미달 → drop.
    assert run_scout({"S": _bar("S", rvol=0.5)}) == []


def test_rescue_disabled_when_floor_not_lowered():
    # rescue_rvol_min >= min_rvol → rescue 비활성(구 거동): 구조 저RVOL 후보도 drop.
    assert run_scout({"S": _bar("S", rvol=1.0)}, rescue_rvol_min=1.5) == []


def test_high_rvol_unaffected():
    # 기존 고RVOL 경로 무변경.
    res = run_scout({"S": _bar("S", rvol=8.0)})
    assert len(res) == 1


def test_rescue_needs_score_gate_too():
    # 구조 rescue 로 floor 통과해도 scout_score < min 이면 여전히 drop(품질 게이트 SSOT).
    # rvol 1.0(rvol_score 10)·level 97.5 → score 53.75. min_scout_score 60 이면 drop.
    assert run_scout({"S": _bar("S", rvol=1.0)}, min_scout_score=60.0) == []
