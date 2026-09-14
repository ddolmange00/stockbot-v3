"""S0D Phase 3 조기 슬라이스 — M-3 giveback 청산 + M-7 time-stop 배선 테스트.

R = per_share_risk = entry - initial_stop. Fixture: entry 100.0 / initial_stop 90.0 -> R = 10.
TP1 (+1R) = 110, TP2 (+2R) = 120. giveback arm 1.0R(MFE 필요), frac 0.4. time_stop stall_bars 5 / min_mfe 0.5.

검증 축:
  - giveback: arm 전/후·발동/미발동·분모 가드(high_water<=entry)·비유한 HOLD·상태 무관.
  - precedence: 보호스톱·TP·trail·arm-breakeven 이 giveback/time-stop 을 선점.
  - time-stop: bars_held 미배선(None)=HOLD·발동/미발동(stall_bars 경계)·MFE 게이트·다른 액션 선점.
  - env fail-loud: giveback/time-stop 파라미터 검증.
  - 기존 manage 분기 무회귀(HOLD/TP1/stop 이 새 필드로 안 깨짐).
"""
from __future__ import annotations

import math

import pytest

from stockbot.learning.exit_attribution.exit_reason_map import map_exit_reason
from stockbot.position.models import (
    ManageContext,
    ManageParams,
    Position,
    PositionAction,
    PositionState,
)
from stockbot.position.position_manager import PositionManager
from stockbot.shared.contracts.trade_journal import ExitReason, ExitTier

_RUN = "run-s0d-p3"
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


def _tick(price: float, *, data_ok: bool = True, bars_held: int | None = None) -> ManageContext:
    return ManageContext(last_price=price, data_ok=data_ok, bars_held=bars_held)


# --------------------------------------------------------------------------- #
# M-3 giveback
# --------------------------------------------------------------------------- #

def test_giveback_fires_after_arm_and_retracement():
    # high_water 115 (MFE = (115-100)/10 = 1.5R >= arm 1.0), price 105 -> giveback frac =
    # (115-105)/(115-100) = 0.667 >= 0.4 -> FULL_EXIT giveback.
    pm = PositionManager()
    pos = _pos(high_water_price=115.0)
    res = pm.manage(pos, _tick(105.0))
    assert res.action is PositionAction.FULL_EXIT
    assert res.reason == "giveback"
    assert res.exit_qty == 100
    assert res.exit_price == 105.0  # 관측가 청산
    assert res.new_qty_open == 0
    assert res.new_state is PositionState.EXITED


def test_giveback_not_armed_below_arm_r():
    # high_water 108 -> giveback MFE = 0.8R < arm 1.0 -> giveback 미평가(고점 대비 반납 커도 arm 미달).
    # (arm-breakeven arm_r 0.75 는 도달하므로 breakeven_armed TRAIL 이 나오지만, giveback FULL_EXIT 은 아님.)
    pm = PositionManager()
    pos = _pos(high_water_price=108.0)
    res = pm.manage(pos, _tick(101.0))  # frac (108-101)/(108-100)=0.875 크지만 giveback arm 미달
    assert res.reason != "giveback"
    assert res.action is not PositionAction.FULL_EXIT


def test_giveback_armed_but_retracement_below_frac_holds():
    # MFE 2.0R (arm OK), price 118 -> frac (120-118)/(120-100)=0.1 < 0.4 -> giveback 미발동.
    pm = PositionManager()
    pos = _pos(high_water_price=120.0)
    res = pm.manage(pos, _tick(118.0))
    assert res.reason != "giveback"


def test_giveback_denominator_guard_high_water_at_entry():
    # high_water == entry (아직 진입가 위로 못 감) -> 분모 0 -> giveback 미평가(zero-div 없음).
    pm = PositionManager()
    pos = _pos(high_water_price=_ENTRY)  # 100 == entry
    res = pm.manage(pos, _tick(95.0))  # 손실 중이지만 stop(90) 위
    assert res.reason != "giveback"
    assert res.action is not PositionAction.FULL_EXIT


def test_giveback_current_tick_new_high_updates_denominator():
    # price 신고가로 tick -> new_high = max(112, 130) = 130. frac = (130-130)/(130-100)=0 < 0.4 -> HOLD.
    pm = PositionManager()
    pos = _pos(high_water_price=112.0)
    res = pm.manage(pos, _tick(130.0))
    assert res.reason != "giveback"


def test_giveback_state_agnostic_runner():
    # RUNNER 상태에서도 giveback 발동(상태 무관). trail 이 stop 을 안 올리는 경우 giveback 이 잡는다.
    # RUNNER: current_stop 이미 raised(95). high_water 130 -> MFE 3.0R. price 115 -> frac
    # (130-115)/(130-100)=0.5 >= 0.4 -> giveback. (trail candidate = 130-10 = 120 > 115 이지만 price
    # 115 < trail-would-raise 120, trail 은 stop 을 130-10=120 로 올리려 하나 giveback 이 먼저.)
    pm = PositionManager()
    pos = _pos(state=PositionState.RUNNER, current_stop=95.0, high_water_price=130.0)
    res = pm.manage(pos, _tick(115.0))
    assert res.action is PositionAction.FULL_EXIT
    assert res.reason == "giveback"


def test_giveback_preempted_by_protective_stop():
    # price <= current_stop 이면 giveback arm 되어 있어도 protective stop 이 선점(precedence 3 > 3.4).
    pm = PositionManager()
    pos = _pos(current_stop=95.0, high_water_price=120.0)
    res = pm.manage(pos, _tick(94.0))  # <= 95 stop
    assert res.action is PositionAction.FULL_EXIT
    assert res.reason == "stop_hit"


def test_giveback_map_exit_reason():
    cls = map_exit_reason("giveback", 90.0, 90.0)
    assert cls is not None
    assert cls.exit_reason is ExitReason.GIVEBACK_EXIT
    assert cls.exit_tier is ExitTier.FINAL


def test_giveback_frac_boundary_exact_equal_fires():
    # frac == giveback_frac (0.4) 경계 → 발동(>= 비교). high_water 110, price = 110 - 0.4*10 = 106.
    pm = PositionManager()
    pos = _pos(high_water_price=110.0)
    res = pm.manage(pos, _tick(106.0))  # frac (110-106)/(110-100)=0.4 == 0.4
    assert res.reason == "giveback"


# --------------------------------------------------------------------------- #
# M-7 time-stop
# --------------------------------------------------------------------------- #

def test_time_stop_not_wired_bars_held_none_holds():
    # bars_held=None (live 경로) -> time_stop 미평가(HOLD). dead money 라도 발화 안 함.
    pm = PositionManager()
    pos = _pos(high_water_price=_ENTRY)  # MFE 0
    res = pm.manage(pos, _tick(100.0, bars_held=None))  # price==entry, 다른 액션 없음
    assert res.action is PositionAction.HOLD
    assert res.reason == "hold"


def test_time_stop_fires_on_dead_money_past_horizon():
    # bars_held 5 >= stall 5, MFE = 0 < min_mfe 0.5 -> dead money -> FULL_EXIT time_stop.
    pm = PositionManager()
    pos = _pos(high_water_price=_ENTRY)  # never moved -> MFE 0
    res = pm.manage(pos, _tick(100.5, bars_held=5))  # price 위 stop, 다른 액션 없음
    assert res.action is PositionAction.FULL_EXIT
    assert res.reason == "time_stop"
    assert res.exit_price == 100.5
    assert res.new_state is PositionState.EXITED


def test_time_stop_too_early_holds():
    # bars_held 4 < stall 5 -> too early -> HOLD.
    pm = PositionManager()
    pos = _pos(high_water_price=_ENTRY)
    res = pm.manage(pos, _tick(100.5, bars_held=4))
    assert res.action is PositionAction.HOLD
    assert res.reason == "hold"


def test_time_stop_making_progress_holds():
    # bars_held 6 (past horizon) 이지만 MFE = (106-100)/10 = 0.6 >= min_mfe 0.5 -> making progress -> HOLD.
    pm = PositionManager()
    pos = _pos(high_water_price=106.0)
    res = pm.manage(pos, _tick(104.0, bars_held=6))  # price 위 stop·TP1(110) 아래·giveback frac
    # frac (106-104)/(106-100)=0.33 < 0.4 -> giveback 미발동. arm-breakeven 은 stop 을 올릴 수 있으나
    # 그건 TRAIL 이지 EXIT 아님 — time-stop 이 HOLD 라는 것만 확인(reason 이 time_stop 아님).
    assert res.reason != "time_stop"
    assert res.action is not PositionAction.FULL_EXIT


def test_time_stop_preempted_by_tp1():
    # bars_held 5 (dead-money 조건 충족되는 봉수)이지만 price >= TP1(110) -> TP1 partial 이 선점(branch 4).
    # MFE 높아 time_stop 이 애초 stall 아님도 되지만, precedence(7=최하위)로 TP1 이 먼저임을 검증.
    pm = PositionManager()
    pos = _pos(high_water_price=_ENTRY)
    res = pm.manage(pos, _tick(111.0, bars_held=5))
    assert res.action is PositionAction.PARTIAL_EXIT
    assert res.reason == "tp1_partial_breakeven_stop"


def test_time_stop_preempted_by_protective_stop():
    pm = PositionManager()
    pos = _pos(high_water_price=_ENTRY)
    res = pm.manage(pos, _tick(89.0, bars_held=10))  # <= stop 90
    assert res.action is PositionAction.FULL_EXIT
    assert res.reason == "stop_hit"


def test_time_stop_not_applicable_when_not_initial_risk():
    # TP1_LOCKED 는 compute_time_stop 이 REASON_NOT_APPLICABLE 로 HOLD (움직인 걸 증명한 포지션).
    # bars_held 배선돼도 발화 안 함. (current_stop >= breakeven 이어야 TP1_LOCKED 계약 만족.)
    pm = PositionManager()
    pos = _pos(state=PositionState.TP1_LOCKED, current_stop=100.0, high_water_price=112.0)
    res = pm.manage(pos, _tick(105.0, bars_held=10))  # TP2(120) 아래·giveback frac(112-105)/12=0.58>=0.4
    # 이 케이스는 giveback 이 먼저 발동한다(MFE 1.2R·frac 0.58). time_stop 이 아님을 확인.
    assert res.reason != "time_stop"


def test_time_stop_map_exit_reason():
    cls = map_exit_reason("time_stop", 90.0, 90.0)
    assert cls is not None
    assert cls.exit_reason is ExitReason.TIME_STOP
    assert cls.exit_tier is ExitTier.FINAL


def test_time_stop_data_unreliable_never_fires():
    # 비유한 price -> branch 2 data_unreliable_hold 선점(time_stop 미도달).
    pm = PositionManager()
    pos = _pos(high_water_price=_ENTRY)
    res = pm.manage(pos, _tick(float("nan"), bars_held=10))
    assert res.action is PositionAction.HOLD
    assert res.reason == "data_unreliable_hold"


# --------------------------------------------------------------------------- #
# env fail-loud (ManageParams.__post_init__)
# --------------------------------------------------------------------------- #

@pytest.mark.parametrize("bad", [0.0, -1.0, float("nan"), float("inf")])
def test_giveback_arm_r_fail_loud(bad):
    with pytest.raises(ValueError, match="giveback_arm_r"):
        ManageParams(giveback_arm_r=bad)


@pytest.mark.parametrize("bad", [0.0, 1.0, -0.1, 1.5, float("nan")])
def test_giveback_frac_fail_loud(bad):
    with pytest.raises(ValueError, match="giveback_frac"):
        ManageParams(giveback_frac=bad)


@pytest.mark.parametrize("bad", [0, -1, True])
def test_time_stop_stall_bars_fail_loud(bad):
    with pytest.raises(ValueError, match="time_stop_stall_bars"):
        ManageParams(time_stop_stall_bars=bad)


@pytest.mark.parametrize("bad", [0.0, -0.5, float("nan"), float("inf")])
def test_time_stop_min_mfe_r_fail_loud(bad):
    with pytest.raises(ValueError, match="time_stop_min_mfe_r"):
        ManageParams(time_stop_min_mfe_r=bad)


def test_defaults_pass_and_match_priors():
    p = ManageParams()
    assert p.giveback_arm_r == 1.0
    assert p.giveback_frac == 0.4
    assert p.time_stop_stall_bars == 5
    assert p.time_stop_min_mfe_r == 0.5


# --------------------------------------------------------------------------- #
# regression — 기존 manage 분기 무회귀 (새 필드가 안 깨뜨림)
# --------------------------------------------------------------------------- #

def test_regression_plain_hold_unaffected():
    pm = PositionManager()
    pos = _pos()  # high_water == entry, price just above stop, no bars_held
    res = pm.manage(pos, _tick(95.0))
    assert res.action is PositionAction.HOLD
    assert res.reason == "hold"


def test_regression_tp1_still_fires():
    pm = PositionManager()
    pos = _pos()
    res = pm.manage(pos, _tick(110.0))  # >= TP1
    assert res.action is PositionAction.PARTIAL_EXIT
    assert res.reason == "tp1_partial_breakeven_stop"


def test_regression_protective_stop_still_fires():
    pm = PositionManager()
    pos = _pos()
    res = pm.manage(pos, _tick(89.0))
    assert res.action is PositionAction.FULL_EXIT
    assert res.reason == "stop_hit"


def test_regression_last_price_in_log_extra(caplog):
    import logging
    pm = PositionManager()
    pos = _pos()
    with caplog.at_level(logging.INFO):
        pm.manage(pos, _tick(95.0))
    recs = [r for r in caplog.records if r.getMessage() == "position_action"]
    assert recs, "position_action log emitted"
    assert getattr(recs[-1], "last_price", None) == 95.0
    # ManageResult 스키마는 확장 안 됨(순수 decider 계약) — last_price 는 로그 extra 에만.
    res = pm.manage(pos, _tick(95.0))
    assert not hasattr(res, "last_price")
    assert math.isfinite(res.new_high_water)
