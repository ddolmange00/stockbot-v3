"""Tests for the position models + stop_manager + take_profit_manager (PositionManager: STR-25, deleted).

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
from stockbot.position.stop_manager import (
    breakeven_stop,
    raise_only,
    structure_trail_lo,
    trail_stop,
)
from stockbot.position.take_profit_manager import scale_out_qty, tp_target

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




# --------------------------------------------------------------------------- #
# raise-only stop invariant (the safety-critical rule)
# --------------------------------------------------------------------------- #

def test_raise_only_never_lowers():
    assert raise_only(69_500.0, 69_000.0) == 69_500.0  # candidate lower -> keep current
    assert raise_only(69_500.0, 70_000.0) == 70_000.0  # candidate higher -> raise


def test_breakeven_only_raises():
    assert breakeven_stop(69_500.0, 70_000.0) == 70_000.0
    assert breakeven_stop(70_500.0, 70_000.0) == 70_500.0  # already above entry -> unchanged


def test_trail_stop_clamps_to_raise_only():
    # high_water 72,000, trail 1R -> candidate 71,000; current 70,500 -> raises to 71,000
    assert trail_stop(70_500.0, 72_000.0, _R, 1.0) == 71_000.0
    # falling high-water cannot drag the stop down
    assert trail_stop(71_000.0, 71_200.0, _R, 1.0) == 71_000.0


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

def test_tp_targets():
    assert tp_target(_ENTRY, _R, 1.0) == 71_000.0
    assert tp_target(_ENTRY, _R, 2.0) == 72_000.0


def test_scale_out_floors_and_caps():
    assert scale_out_qty(100, 0.4) == 40
    assert scale_out_qty(1, 0.4) == 0       # floors to nothing
    assert scale_out_qty(100, 1.5) == 100   # caps at open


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


# --------------------------------------------------------------------------- #
# DK-18 S1 후속 L1 — 구조 트레일도 마크 위에 스톱을 세우지 않는다 (US us_shadow_book 파리티)
# --------------------------------------------------------------------------- #

def test_structure_trail_lo_refuses_a_swing_low_at_or_above_the_mark():
    # 마크 아래만 소비. 경계(== 마크)와 마크 위는 거부하고, 마크 미상/비유한은 fail-closed.
    assert structure_trail_lo(126.0, mark_price=130.0) == 126.0
    assert structure_trail_lo(126.0, mark_price=126.0) is None
    assert structure_trail_lo(126.0, mark_price=125.0) is None
    assert structure_trail_lo(None, mark_price=130.0) is None
    assert structure_trail_lo(0.0, mark_price=130.0) is None
    assert structure_trail_lo(126.0, mark_price=None) is None
    assert structure_trail_lo(126.0, mark_price=float("nan")) is None


def test_trail_stop_structure_term_is_skipped_when_not_below_the_mark():
    """재현: swing_low 126 · buffer 0.3xATR2 → 구조 후보 125.4 가 마크 125.0 **위**였다.

    구 코드는 그 125.4 로 스톱을 올려 다음 틱에 시장가보다 나쁜 가격의 강제청산을 예약했다(본전 arm
    가드와 같은 기하). 마크를 넘기면 구조항이 미평가되고 fixed-R/샹들리에 트레일만 남는다 —
    스톱 인하가 아니다(124 는 기존 current_stop 124 유지 = raise-only 불변).
    """
    unguarded = trail_stop(124.0, 130.0, 10.0, 1.0, atr_entry=2.0, chandelier_mult=3.0,
                           structure_lo=126.0, structure_buffer_atr_mult=0.3)
    assert unguarded == 125.4                       # 마크 미인지(구 거동) — 125.0 위
    guarded = trail_stop(124.0, 130.0, 10.0, 1.0, atr_entry=2.0, chandelier_mult=3.0,
                         structure_lo=126.0, structure_buffer_atr_mult=0.3,
                         structure_mark_price=125.0)
    assert guarded == 124.0                         # 샹들리에 124 = 현 스톱 → no-op
    # 마크가 구조 후보 위면 그대로 소비(무회귀).
    assert trail_stop(124.0, 130.0, 10.0, 1.0, atr_entry=2.0, chandelier_mult=3.0,
                      structure_lo=126.0, structure_buffer_atr_mult=0.3,
                      structure_mark_price=130.0) == 125.4




