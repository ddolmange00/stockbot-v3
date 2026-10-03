"""S0D M-9 — 부분 손절 (리스크 축소): manage() PARTIAL_RISK_CUT 분기 (기본 OFF·1회 한정).

R = per_share_risk = entry - initial_stop. Fixture: entry 100 / initial_stop 90 -> R = 10.
trigger_frac 0.6 -> 침투 임계 = entry - 0.6*R = 94. frac 0.5 = 잔량 절반 축소. stop 불변.

검증 축:
  - 기본 OFF: risk_cut_enabled=False → 절대 무발화(byte-불변 pin).
  - ON: 침투(price<=94)∧INITIAL_RISK∧미실행 → PARTIAL_EXIT 절반·stop 불변·reason=partial_risk_cut.
  - 1회 한정: risk_cut_done=True 면 skip.
  - precedence: 보호스톱(3)·giveback(3.4)가 risk-cut(3.45)을 선점 / risk-cut 이 arm(3.5)·TP 선점.
  - 경계: 침투율 정확 60%(94) 발동·미달(95) 미발동 / price>=entry 미발동 / TP1_LOCKED 미발동.
  - env fail-loud + Position risk_cut_done 계약.
  - map_exit_reason: partial_risk_cut → PARTIAL_RISK_CUT(tier NONE, TAKE_PROFIT 아님).
"""
from __future__ import annotations

import pytest

from stockbot.learning.exit_attribution.exit_reason_map import map_exit_reason
from stockbot.position.models import (
    ManageParams,
    Position,
    PositionError,
    PositionState,
)
from stockbot.shared.contracts.trade_journal import ExitReason, ExitTier

# 로컬 _pos(**over) 는 Position 팩토리 → 이름 충돌 회피로 shadow 헬퍼는 _shadow_pos 로 별칭 import.

_RUN = "run-s0d-m9"
_SYM = "005930"
_ENTRY = 100.0
_STOP0 = 90.0
_R = 10.0


def _pos(**over) -> Position:
    base = {
        "run_id": _RUN, "symbol": _SYM, "entry_price": _ENTRY, "initial_stop": _STOP0,
        "per_share_risk": _R, "qty_initial": 100, "qty_open": 100,
        "current_stop": _STOP0, "high_water_price": _ENTRY, "state": PositionState.INITIAL_RISK,
    }
    base.update(over)
    return Position(**base)






# --------------------------------------------------------------------------- 기본 OFF




# --------------------------------------------------------------------------- ON 발동








# --------------------------------------------------------------------------- 1회 한정


# --------------------------------------------------------------------------- 상태 게이트


# --------------------------------------------------------------------------- precedence






# --------------------------------------------------------------------------- env fail-loud
def test_params_fail_loud():
    with pytest.raises(ValueError):
        ManageParams(risk_cut_trigger_frac=0.0)   # (0,1) 개구간
    with pytest.raises(ValueError):
        ManageParams(risk_cut_trigger_frac=1.0)
    with pytest.raises(ValueError):
        ManageParams(risk_cut_frac=0.0)
    with pytest.raises(ValueError):
        ManageParams(risk_cut_frac=1.0)
    with pytest.raises(ValueError):
        ManageParams(risk_cut_enabled=1)          # bool 아님


def test_position_risk_cut_done_contract():
    with pytest.raises(PositionError):
        _pos(risk_cut_done=1)  # bool 아님
    # 기본 False·명시 True 는 정상
    assert _pos().risk_cut_done is False
    assert _pos(risk_cut_done=True).risk_cut_done is True


# --------------------------------------------------------------------------- 사유 매핑
def test_map_exit_reason_partial_risk_cut():
    cls = map_exit_reason("partial_risk_cut", _STOP0, _STOP0)
    assert cls is not None
    assert cls.exit_reason is ExitReason.PARTIAL_RISK_CUT
    assert cls.exit_tier is ExitTier.NONE  # TAKE_PROFIT 아님(익절 통계 오염 차단)


# --------------------------------------------------------------------------- 무회귀(기존 분기)
