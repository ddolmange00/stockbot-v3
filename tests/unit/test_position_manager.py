"""Tests for the position models (PositionManager: STR-25 S3, deleted).

``take_profit_manager`` and ``stop_manager`` were deleted in the STR-25 sweep; their math is Rust
``stock-position`` ``policies/{take_profit,breakeven,trail,pyramid}.rs`` (``tests/golden_policies.rs``,
``tests/golden_forecast_pyramid.rs``).

R = per_share_risk = entry - initial_stop. Fixture: entry 70,000 / initial_stop 69,000 ->
R = 1,000. TP1 (+1R) = 71,000, TP2 (+2R) = 72,000.
"""
from __future__ import annotations

import pytest

from stockbot.position.models import (
    Position,
    PositionError,
    PositionState,
)

_RUN = "run-2026-05-29-001"
_SYM = "005930"
_ENTRY = 70_000.0
_STOP0 = 69_000.0
_R = 1_000.0


def _pos(**over) -> Position:
    base = {
        "run_id": _RUN, "symbol": _SYM, "entry_price": _ENTRY, "initial_stop": _STOP0,
        "per_share_risk": _R, "qty_initial": 100, "qty_open": 100,
        "current_stop": _STOP0, "high_water_price": _ENTRY, "state": PositionState.INITIAL_RISK,
    }
    base.update(over)
    return Position(**base)




def test_position_rejects_lowered_current_stop():
    with pytest.raises(PositionError, match="raise-only"):
        _pos(current_stop=68_000.0)  # below initial_stop


def test_position_rejects_stop_at_or_above_entry():
    with pytest.raises(PositionError, match="below entry"):
        _pos(initial_stop=70_000.0, per_share_risk=1.0)


def test_position_rejects_per_share_risk_mismatch():
    # W1 guard: a fill-built Position that copies the pre-fill R instead of recomputing
    # entry-stop must be rejected loudly (entry 70,000 - stop 69,000 = 1,000, not 900).
    with pytest.raises(PositionError, match="entry_price - initial_stop"):
        _pos(per_share_risk=900.0)


def test_position_rejects_partial_originating_scenario_lineage():
    with pytest.raises(PositionError, match="all present or all absent"):
        _pos(originating_scenario_id="scenario-1")


def test_position_accepts_complete_originating_scenario_lineage():
    pos = _pos(
        originating_scenario_id="scenario-1",
        originating_scenario_revision="scenario.rev1",
        bar_revision="bars_aaaaaaaaaaaaaaaaaaaaaaaa",
    )
    assert pos.originating_scenario_revision == "scenario.rev1"


# --------------------------------------------------------------------------- #
# take-profit math
# --------------------------------------------------------------------------- #





# --------------------------------------------------------------------------- #
# precedence 1-2: exited / data
# --------------------------------------------------------------------------- #









def test_position_rejects_non_finite_fields():
    for bad in (float("nan"), float("inf")):
        with pytest.raises(PositionError, match="finite"):
            _pos(per_share_risk=bad)
        with pytest.raises(PositionError, match="finite"):
            _pos(high_water_price=bad)


# --------------------------------------------------------------------------- #
# precedence 3: protective stop
# --------------------------------------------------------------------------- #





# --------------------------------------------------------------------------- #
# precedence 4: TP1
# --------------------------------------------------------------------------- #







# --------------------------------------------------------------------------- #
# R2-c arm breakeven wiring (branch 3.5, INITIAL_RISK, pre-TP1)
# --------------------------------------------------------------------------- #





















# --------------------------------------------------------------------------- #
# precedence 5: TP2
# --------------------------------------------------------------------------- #





# --------------------------------------------------------------------------- #
# precedence 6: runner trailing
# --------------------------------------------------------------------------- #





# --------------------------------------------------------------------------- #
# M-L1 우선순위 lattice inversion 정정 (§W4): EXIT(P1) > TIGHTEN(P3)
# structure_lo_raise(TIGHTEN·SELL 없음)가 giveback/reverse_signal(EXIT) 을 선점하던 inversion 수정.
# --------------------------------------------------------------------------- #





# --------------------------------------------------------------------------- #
# W2-1 (2026-09-05 실측 환류): 진입 직후 구조 트레일이 계획 스톱을 무력화하던 결함.
# 좌표 = 9/4 KR 반사실 실체결 2건(realized_trades_evidence.json).
#   189300 사다리: entry 63,000 · 집행 stop 51,463.967(= 진입가 - 1.0xATR min-floor) ·
#           structure_lo 62,100(= 사다리 leg3 매수가) → +87초에 stop 62,037.9 로 raise → 20분 뒤 -0.082R
#   010950 단일: entry 160,700 · 집행 stop 151,196.409 · structure_lo 156,820 → +98초 raise → -0.480R
# 수리 前이면 아래 두 테스트의 첫 틱이 즉시 TRAIL(각각 62,037.9 / 156,663.18)을 냈다.
# --------------------------------------------------------------------------- #



















# --------------------------------------------------------------------------- #
# provenance
# --------------------------------------------------------------------------- #







# NB(2026-07-13): exit-forecast 소프트 청산 wire-in 은 대량표본 백테스트서 KR 롱 열위(-0.062R)로
# 폐기·되돌림. 다요인 엔진(exit_forecast.py·test_exit_forecast.py)은 보존하되 불타기 conviction 게이트로
# 재타깃 예정. 이 절의 soft-exit 브랜치 테스트는 브랜치 제거와 함께 삭제(엔진 단위테스트는 test_exit_forecast).


# ── 슬라이스 D: forecast_trace(표시 전용·실소비 attribution) ──────────────────────────────
