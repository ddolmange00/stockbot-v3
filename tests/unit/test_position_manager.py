"""Tests for PositionManager + stop_manager + take_profit_manager.

R = per_share_risk = entry - initial_stop. Fixture: entry 70,000 / initial_stop 69,000 ->
R = 1,000. TP1 (+1R) = 71,000, TP2 (+2R) = 72,000.
"""
from __future__ import annotations

import pytest

from stockbot.position.models import (
    ManageContext,
    ManageParams,
    Position,
    PositionAction,
    PositionError,
    PositionState,
)
from stockbot.position.position_manager import PositionManager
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


def _tick(price: float, data_ok: bool = True) -> ManageContext:
    return ManageContext(last_price=price, data_ok=data_ok)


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

def test_exited_is_idempotent_hold():
    r = PositionManager().manage(_pos(state=PositionState.EXITED, qty_open=0), _tick(71_500.0))
    assert r.action == PositionAction.HOLD
    assert r.new_state == PositionState.EXITED
    assert r.exit_qty == 0


def test_bad_data_holds_without_acting_and_keeps_state():
    # price is below stop, but data is unreliable -> must NOT exit on a corrupt price,
    # and the lifecycle state must be preserved (no absorbing DANGER trap).
    r = PositionManager().manage(_pos(), _tick(68_000.0, data_ok=False))
    assert r.action == PositionAction.HOLD
    assert r.reason == "data_unreliable_hold"
    assert r.new_state == PositionState.INITIAL_RISK  # unchanged, not a terminal DANGER
    assert r.exit_qty == 0
    assert r.new_stop_loss == _STOP0


def test_non_finite_price_treated_as_unreliable():
    for bad in (float("nan"), float("inf"), float("-inf")):
        r = PositionManager().manage(_pos(), _tick(bad))
        assert r.action == PositionAction.HOLD
        assert r.reason == "data_unreliable_hold"
        assert r.new_state == PositionState.INITIAL_RISK
        assert r.exit_qty == 0


def test_management_resumes_after_a_bad_tick():
    # a transient bad tick must NOT permanently halt profit-taking: the very next good tick
    # at TP1 still scales out (regression guard for the DANGER-trap MAJOR finding).
    mgr = PositionManager()
    bad = mgr.manage(_pos(), _tick(0.0, data_ok=False))
    assert bad.new_state == PositionState.INITIAL_RISK
    # caller rebuilds the position from the (unchanged) result, then a clean TP1 tick arrives
    good = mgr.manage(_pos(state=bad.new_state), _tick(71_000.0))
    assert good.action == PositionAction.PARTIAL_EXIT
    assert good.new_state == PositionState.TP1_LOCKED


def test_position_rejects_non_finite_fields():
    for bad in (float("nan"), float("inf")):
        with pytest.raises(PositionError, match="finite"):
            _pos(per_share_risk=bad)
        with pytest.raises(PositionError, match="finite"):
            _pos(high_water_price=bad)


# --------------------------------------------------------------------------- #
# precedence 3: protective stop
# --------------------------------------------------------------------------- #

def test_stop_hit_full_exit():
    r = PositionManager().manage(_pos(), _tick(68_900.0))  # below current_stop 69,000
    assert r.action == PositionAction.FULL_EXIT
    assert r.exit_qty == 100
    assert r.exit_price == _STOP0
    assert r.new_qty_open == 0
    assert r.new_state == PositionState.EXITED


def test_stop_hit_takes_priority_over_everything_live():
    # exactly at stop -> exit (<=)
    r = PositionManager().manage(_pos(current_stop=70_000.0, high_water_price=71_500.0,
                                       state=PositionState.TP1_LOCKED), _tick(70_000.0))
    assert r.action == PositionAction.FULL_EXIT


# --------------------------------------------------------------------------- #
# precedence 4: TP1
# --------------------------------------------------------------------------- #

def test_tp1_partial_exit_and_breakeven_stop():
    r = PositionManager().manage(_pos(), _tick(71_000.0))  # == TP1
    assert r.action == PositionAction.PARTIAL_EXIT
    assert r.exit_qty == 40                 # floor(100 * 0.4)
    assert r.new_qty_open == 60
    assert r.new_stop_loss == _ENTRY        # raised to breakeven
    assert r.new_state == PositionState.TP1_LOCKED


def test_tp1_below_target_holds():
    # 70999 = +0.999R (< tp1 target 71000): TP1 파셜은 미발화. 단 MFE 0.999R >= arm_r(0.35 M-U9) 라 R2-c
    # arm breakeven 이 스톱을 entry(breakeven·lock_r=0)로 상향 → TRAIL/breakeven_armed(매도 없음).
    # TP1 은 여전히 미발화(exit_qty 0·INITIAL_RISK 유지) — arm 은 TP1 을 선점하지 않는다.
    r = PositionManager().manage(_pos(), _tick(70_999.0))
    assert r.exit_qty == 0                      # TP1 파셜 미발화
    assert r.action == PositionAction.TRAIL     # arm breakeven(스톱 상향)
    assert r.reason == "breakeven_armed"
    assert r.new_stop_loss == _ENTRY            # breakeven
    assert r.new_state == PositionState.INITIAL_RISK
    assert r.new_high_water == 70_999.0     # high-water still tracks


def test_below_arm_threshold_holds():
    # +0.2R (< arm_r 0.35 M-U9, < tp1): arm 미발화 → 순수 HOLD(스톱 불변·high-water 만 추적).
    r = PositionManager().manage(_pos(), _tick(70_200.0))
    assert r.action == PositionAction.HOLD
    assert r.new_stop_loss == _STOP0
    assert r.new_state == PositionState.INITIAL_RISK
    assert r.new_high_water == 70_200.0


# --------------------------------------------------------------------------- #
# R2-c arm breakeven wiring (branch 3.5, INITIAL_RISK, pre-TP1)
# --------------------------------------------------------------------------- #

def test_arm_breakeven_at_threshold_raises_stop_to_breakeven():
    # +0.9R (>= arm_r 0.35 M-U9, < tp1 target 71000): arm → 스톱 entry(breakeven·lock_r 0)·매도 없음.
    r = PositionManager().manage(_pos(), _tick(70_900.0))
    assert r.action == PositionAction.TRAIL
    assert r.reason == "breakeven_armed"
    assert r.exit_qty == 0
    assert r.new_stop_loss == _ENTRY
    assert r.new_qty_open == 100
    assert r.new_state == PositionState.INITIAL_RISK


def test_arm_does_not_preempt_tp1():
    # price 71500 (>= tp1 target 71000): arm 게이트(price < tp1)가 닫혀 TP1 파셜이 우선 발화(선점 방지).
    r = PositionManager().manage(_pos(), _tick(71_500.0))
    assert r.action == PositionAction.PARTIAL_EXIT
    assert r.reason == "tp1_partial_breakeven_stop"
    assert r.exit_qty == 40  # tp1_fraction 0.4 * 100


def test_arm_is_raise_only_when_stop_already_above_breakeven():
    """current_stop 70,500 이 이미 breakeven(entry 70,000) 위 → arm 후보가 더 낮아 raise-only no-op.

    DK-18 S1 후속 재현(거짓 영수증): 잠금 레벨 70,000 은 마크 70,900 **아래**인데도 구 코드는 문턱
    도달 시 무조건 ``breakeven_lock_not_below_mark`` 를 남겨, 실제 비교와 정반대인 사유가 결정
    원장(live manage 체인 공유)에 들어갔다. 지금은 raise-only no-op 전용 사유로 분리한다.
    """
    r = PositionManager().manage(
        _pos(current_stop=70_500.0, high_water_price=70_000.0), _tick(70_900.0)
    )
    assert r.action == PositionAction.HOLD
    assert r.new_stop_loss == 70_500.0
    alts = [x for x in r.reviewed_alternatives if x.decision_key == "breakeven_protection"]
    assert len(alts) == 1                                   # 한 decision_key 에 사유 1건
    assert alts[0].rejection_reason == "breakeven_already_above_lock"
    assert alts[0].facts["lock_level"] == _ENTRY            # 70,000 < 마크 70,900 (보류 아님)
    assert alts[0].facts["last_price"] == 70_900.0
    assert alts[0].facts["current_stop"] == 70_500.0       # 이미 잠금 레벨 위 = 진짜 사유


def test_arm_defers_when_lock_level_is_at_or_above_the_mark():
    """DK-18 S1-3 재현: MFE 문턱은 넘었지만 잠금 레벨(entry 70,000)이 현재 마크(69,800) **위**다.

    구 거동 = 스톱을 70,000 으로 arm -> 다음 틱 즉시 stop_hit(시장가보다 나쁜 가격의 강제 청산을
    BREAKEVEN 으로 라벨). 신 거동 = 이번 틱 arm 보류(스톱 불변·계획 스톱이 계속 보호)이고 보류
    사유가 결정 원장에 남는다.
    """
    r = PositionManager().manage(
        _pos(high_water_price=70_500.0), _tick(69_800.0),  # MFE 0.5R >= arm_r 0.35
    )
    assert r.action == PositionAction.HOLD
    assert r.new_stop_loss == _STOP0                       # arm 보류 = 스톱 불변(인하 아님)
    assert r.new_state == PositionState.INITIAL_RISK
    alts = [x for x in r.reviewed_alternatives if x.decision_key == "breakeven_protection"]
    assert len(alts) == 1                                  # 두 사유가 모순되게 공존하지 않는다
    assert alts[0].rejection_reason == "breakeven_lock_not_below_mark"
    assert alts[0].facts["lock_level"] == _ENTRY           # 70,000 >= 마크 69,800 = 진짜 보류
    assert alts[0].facts["last_price"] == 69_800.0
    assert alts[0].facts["current_stop"] == _STOP0


def test_arm_fires_once_the_mark_recovers_above_the_lock_level():
    # 보류는 취소가 아니다: 마크가 잠금 레벨 위로 회복하면 같은 기하에서 정상 arm 된다.
    r = PositionManager().manage(
        _pos(high_water_price=70_500.0), _tick(70_100.0),
    )
    assert r.action == PositionAction.TRAIL
    assert r.reason == "breakeven_armed"
    assert r.new_stop_loss == _ENTRY


def test_ladder_second_fill_average_drop_no_longer_arms_a_stop_above_the_market():
    """사다리 2차 체결 기하(DK-18 S1-3 원 실사고 형상).

    leg1 10,000 / leg2 9,500 동수량 -> 평단 9,750 · plan_stop 9,400 -> R = 350. 실제 고점 10,000 이면
    MFE_R = 0.714 >= arm_r 0.35 라 arm 문턱을 넘지만, lock_r 0.35 의 잠금 레벨 9,872.5 는 현재 마크
    9,600 보다 위다 -> 보류. 구 거동은 여기서 시장가 위에 스톱을 세워 다음 틱 BREAKEVEN 강제손실을 냈다.
    """
    pm = PositionManager(ManageParams(arm_r=0.35, lock_r=0.35))
    pos = _pos(
        entry_price=9_750.0, initial_stop=9_400.0, per_share_risk=350.0,
        current_stop=9_400.0, high_water_price=10_000.0,
    )
    r = pm.manage(pos, _tick(9_600.0))
    assert r.action == PositionAction.HOLD
    assert r.new_stop_loss == 9_400.0
    alt = {x.decision_key: x for x in r.reviewed_alternatives}["breakeven_protection"]
    assert alt.rejection_reason == "breakeven_lock_not_below_mark"
    assert alt.facts["lock_level"] == pytest.approx(9_872.5)


def test_arm_lock_r_locks_partial_profit():
    # lock_r 0.5, arm_r 0.75: +0.9R 에서 스톱을 entry+0.5R = 70500 으로 상향(부분 이익 고정).
    pm = PositionManager(ManageParams(arm_r=0.75, lock_r=0.5))
    r = pm.manage(_pos(), _tick(70_900.0))
    assert r.action == PositionAction.TRAIL
    assert r.reason == "breakeven_armed"
    assert r.new_stop_loss == 70_500.0


def test_arm_only_in_initial_risk_not_tp1_locked():
    # TP1_LOCKED 포지션은 arm 분기 대상 아님(INITIAL_RISK 한정) — TP2 미도달이면 HOLD.
    pos = _pos(current_stop=_ENTRY, high_water_price=70_900.0, state=PositionState.TP1_LOCKED)
    r = PositionManager().manage(pos, _tick(70_900.0))
    assert r.action == PositionAction.HOLD


def test_tp1_fraction_rounding_to_zero_holds():
    # 1 open share, fraction 0.4 -> 0 shares -> no partial, plain hold.
    # pyramid off (max_adds=0) to isolate the TP1-rounding concern: this new-high +1R tick would
    # otherwise propose an ADD (M-4). TP1-fraction-rounding is the unit under test here.
    r = PositionManager(ManageParams(pyramid_max_adds=0)).manage(
        _pos(qty_initial=1, qty_open=1), _tick(71_000.0)
    )
    assert r.action == PositionAction.HOLD
    assert r.new_qty_open == 1


def test_tp1_fraction_one_closes_and_exits():
    r = PositionManager(ManageParams(tp1_fraction=1.0)).manage(_pos(), _tick(71_000.0))
    assert r.exit_qty == 100
    assert r.new_qty_open == 0
    assert r.new_state == PositionState.EXITED


# --------------------------------------------------------------------------- #
# precedence 5: TP2
# --------------------------------------------------------------------------- #

def test_tp2_partial_and_starts_trail():
    pos = _pos(qty_open=60, current_stop=_ENTRY, high_water_price=72_000.0,
               state=PositionState.TP1_LOCKED)
    r = PositionManager().manage(pos, _tick(72_000.0))  # == TP2
    assert r.action == PositionAction.PARTIAL_EXIT
    assert r.exit_qty == 30                 # floor(60 * 0.5)
    assert r.new_qty_open == 30
    assert r.new_state == PositionState.RUNNER
    # trail: high_water 72,000 - 1R = 71,000 > breakeven 70,000 -> stop raised
    assert r.new_stop_loss == 71_000.0


def test_tp1_locked_below_tp2_holds():
    # pyramid off to isolate the "below TP2 -> hold" concern (71,500 is a new high at +1.5R which
    # would otherwise propose an ADD, M-4). The unit under test is the TP2-gap hold.
    pos = _pos(qty_open=60, current_stop=_ENTRY, state=PositionState.TP1_LOCKED)
    r = PositionManager(ManageParams(pyramid_max_adds=0)).manage(pos, _tick(71_500.0))
    assert r.action == PositionAction.HOLD
    assert r.new_state == PositionState.TP1_LOCKED


# --------------------------------------------------------------------------- #
# precedence 6: runner trailing
# --------------------------------------------------------------------------- #

def test_runner_trails_stop_up():
    pos = _pos(qty_open=30, current_stop=71_000.0, high_water_price=72_000.0,
               state=PositionState.RUNNER)
    r = PositionManager().manage(pos, _tick(72_500.0))  # new high 72,500 -> stop 71,500
    assert r.action == PositionAction.TRAIL
    assert r.new_stop_loss == 71_500.0
    assert r.new_high_water == 72_500.0
    assert r.exit_qty == 0


def test_runner_no_new_high_holds():
    pos = _pos(qty_open=30, current_stop=71_000.0, high_water_price=72_000.0,
               state=PositionState.RUNNER)
    r = PositionManager().manage(pos, _tick(71_800.0))  # below high-water, trail would be 71,000
    assert r.action == PositionAction.HOLD
    assert r.new_stop_loss == 71_000.0


# --------------------------------------------------------------------------- #
# M-L1 우선순위 lattice inversion 정정 (§W4): EXIT(P1) > TIGHTEN(P3)
# structure_lo_raise(TIGHTEN·SELL 없음)가 giveback/reverse_signal(EXIT) 을 선점하던 inversion 수정.
# --------------------------------------------------------------------------- #

def test_giveback_preempts_structure_lo_raise_same_tick():
    """★M-L1: giveback(이익보호 FULL_EXIT)과 structure_lo_raise(TIGHTEN)가 동일 틱에 둘 다 참이면
    청산(EXIT)이 선점한다(정정 前에는 structure_lo_raise TRAIL 이 청산을 가로챘음).

    setup: INITIAL_RISK·high_water 72,000(MFE +2R≥arm 1.0R)·price 70,800(고점 대비 60% 반납≥frac
    0.4)·structure_lo 70,500(slo_cand 70,429.5>current 69,000·price≥slo)·price<tp1 71,000.
    giveback(3.4)·structure_lo_raise(3.43) 트리거 조건이 동시 충족되는 유일 틱."""
    pos = _pos(structure_lo=70_500.0, current_stop=69_000.0, high_water_price=72_000.0,
               state=PositionState.INITIAL_RISK)
    # winner_conviction_modulated=False → eff_giveback_frac=giveback_frac(0.4) 고정(변조 격리).
    r = PositionManager(ManageParams(winner_conviction_modulated=False)).manage(
        pos, _tick(70_800.0)
    )
    assert r.action == PositionAction.FULL_EXIT
    assert r.reason == "giveback"
    assert r.exit_qty == 100


def test_structure_lo_raise_still_fires_when_no_exit_due():
    """정정이 정상 구조 트레일을 깨지 않음: 청산 미발동 틱은 여전히 TRAIL 상향.

    W2-1(2026-09-05) 이후 계약: 소스 = 확정 스윙 저(ctx.live_swing_low·마크 아래) · arm = MFE >=
    structure_lo_raise_arm_r. high_water 70,600(MFE +0.6R >= arm 0.5R, giveback_arm 1.0R 미만이라
    giveback 미발동) · price 70,300 < tp1 71,000 · live_swing_low 70,000 → 후보 69,930 > current 69,000.
    """
    pos = _pos(structure_lo=70_000.0, current_stop=69_000.0, high_water_price=70_600.0,
               state=PositionState.INITIAL_RISK)
    r = PositionManager(ManageParams(
        winner_conviction_modulated=False, pyramid_conviction_gated=False,
    )).manage(pos, ManageContext(last_price=70_300.0, data_ok=True, live_swing_low=70_000.0))
    assert r.action == PositionAction.TRAIL
    assert r.reason == "structure_lo_raise"


# --------------------------------------------------------------------------- #
# W2-1 (2026-09-05 실측 환류): 진입 직후 구조 트레일이 계획 스톱을 무력화하던 결함.
# 좌표 = 9/4 KR 반사실 실체결 2건(realized_trades_evidence.json).
#   189300 사다리: entry 63,000 · 집행 stop 51,463.967(= 진입가 - 1.0xATR min-floor) ·
#           structure_lo 62,100(= 사다리 leg3 매수가) → +87초에 stop 62,037.9 로 raise → 20분 뒤 -0.082R
#   010950 단일: entry 160,700 · 집행 stop 151,196.409 · structure_lo 156,820 → +98초 raise → -0.480R
# 수리 前이면 아래 두 테스트의 첫 틱이 즉시 TRAIL(각각 62,037.9 / 156,663.18)을 냈다.
# --------------------------------------------------------------------------- #

_W2_189300 = {
    "symbol": "189300", "entry_price": 63_000.0, "initial_stop": 51_463.96748404835,
    "per_share_risk": 11_536.03251595165, "current_stop": 51_463.96748404835,
    "qty_initial": 3, "qty_open": 3, "state": PositionState.INITIAL_RISK,
    "structure_lo": 62_100.0,  # 사다리 마지막 leg 매수가(우리가 사려고 걸어둔 가격)
}


def _w2_params(**over) -> ManageParams:
    # 변조 격리(고정 임계로 arm 게이트 자체를 검증) — 나머지는 프로덕션 기본값.
    base = {"winner_conviction_modulated": False, "pyramid_conviction_gated": False}
    base.update(over)
    return ManageParams(**base)


def test_w2_structure_trail_blocked_right_after_entry_9_4_coordinates():
    """9/4 189300 재현: 진입 +87초(MFE 0.69% = 0.038R) 틱에 stop 이 절대 올라가지 않는다.

    수리 前: structure_lo(=사다리 leg 62,100) x 0.999 = 62,037.9 로 즉시 raise → 계획 -18.3% 리스크가
    -0.84% 로 붕괴(실리스크:사이징R = 1:21) → 20분 뒤 그 스톱에 맞음.
    """
    pos = _pos(**_W2_189300, high_water_price=63_436.4)  # MFE +0.69% = 0.0378R
    r = PositionManager(_w2_params()).manage(
        pos, ManageContext(last_price=63_000.0, data_ok=True)
    )
    assert r.action != PositionAction.TRAIL
    assert r.reason != "structure_lo_raise"
    assert r.new_stop_loss == _W2_189300["initial_stop"]  # 계획 스톱 그대로
    gate = next(
        a for a in r.reviewed_alternatives if a.decision_key == "structure_protection"
    )
    assert gate.rejection_reason == "structure_raise_gate_not_met"
    assert gate.facts["structure_lo"] is None  # 사다리 leg 는 구조 후보가 아니다
    assert gate.facts["position_structure_lo"] == 62_100.0  # 진입 동결 좌표는 원장에 남는다
    assert gate.facts["mfe_r"] < gate.facts["arm_r"]


def test_w2_structure_trail_blocked_for_non_ladder_entry_9_4_coordinates():
    """9/4 010950 재현(단일 진입·같은 병): MFE 0.368R < arm 0.5R 이면 raise 없음.

    수리 前: structure_lo(=진입 동결 구조 156,820) x 0.999 = 156,663.18 로 raise → 4.4h 뒤 -0.480R.
    """
    pos = _pos(
        symbol="010950", entry_price=160_700.0, initial_stop=151_196.40905842383,
        per_share_risk=9_503.59094157617, current_stop=151_196.40905842383,
        qty_initial=6, qty_open=6, state=PositionState.INITIAL_RISK,
        structure_lo=156_820.0, high_water_price=164_200.0,  # MFE +2.178% = 0.368R
    )
    r = PositionManager(_w2_params()).manage(
        pos, ManageContext(last_price=160_700.0, data_ok=True, live_swing_low=156_820.0)
    )
    assert r.action != PositionAction.TRAIL
    assert r.new_stop_loss == 151_196.40905842383


def test_w2_structure_trail_needs_confirmed_swing_low_even_after_arm():
    """arm 충족(MFE 0.5R)이어도 확정 스윙 저가 없으면 raise 없음 — 진입 동결 좌표는 소스가 아니다."""
    pos = _pos(**_W2_189300, high_water_price=68_768.02)  # MFE = +0.5R
    r = PositionManager(_w2_params()).manage(
        pos, ManageContext(last_price=62_500.0, data_ok=True)  # live_swing_low 미배선
    )
    assert r.action != PositionAction.TRAIL
    assert r.new_stop_loss == _W2_189300["initial_stop"]


def test_w2_structure_trail_arms_on_confirmed_swing_low():
    """arm 충족 + 확정 스윙 저(마크 아래)면 그때는 구조 아래로 올린다(기능 사망 아님)."""
    pos = _pos(**_W2_189300, high_water_price=68_768.02)  # MFE = +0.5R
    r = PositionManager(_w2_params()).manage(
        pos, ManageContext(last_price=62_500.0, data_ok=True, live_swing_low=62_100.0)
    )
    assert r.action == PositionAction.TRAIL
    assert r.reason == "structure_lo_raise"
    assert r.new_stop_loss == pytest.approx(62_100.0 * 0.999)


def test_w2_structure_trail_never_lowers_an_already_raised_stop():
    """불변식 락: 스윙 저가 현 스톱보다 낮으면 후보는 버려진다(스톱 인하 경로 0)."""
    pos = _pos(**{**_W2_189300, "current_stop": 62_500.0}, high_water_price=68_768.02)
    r = PositionManager(_w2_params()).manage(
        pos, ManageContext(last_price=62_800.0, data_ok=True, live_swing_low=62_100.0)
    )
    assert r.action != PositionAction.TRAIL
    assert r.new_stop_loss == 62_500.0


def test_w2_structure_trail_refuses_swing_low_at_or_above_mark():
    """마크 이상 스윙 저는 소비 금지(structure_trail_lo SSOT) — 시장가 위 스톱 = 다음 틱 강제청산."""
    pos = _pos(**_W2_189300, high_water_price=68_768.02)
    r = PositionManager(_w2_params()).manage(
        pos, ManageContext(last_price=62_800.0, data_ok=True, live_swing_low=63_500.0)
    )
    assert r.action != PositionAction.TRAIL
    gate = next(
        a for a in r.reviewed_alternatives if a.decision_key == "structure_protection"
    )
    assert gate.facts["structure_lo"] is None and gate.facts["live_swing_low"] == 63_500.0


def test_w2_structure_arm_threshold_zero_restores_legacy_gate():
    """arm 0.0(env STRUCTURE_LO_RAISE_ARM_R=0) = 구 문턱 없음 — 소스 계약(확정 스윙 저)은 그대로."""
    pos = _pos(**_W2_189300, high_water_price=63_436.4)  # MFE 0.038R
    r = PositionManager(_w2_params(structure_lo_raise_arm_r=0.0)).manage(
        pos, ManageContext(last_price=63_000.0, data_ok=True, live_swing_low=62_100.0)
    )
    assert r.action == PositionAction.TRAIL
    assert r.new_stop_loss == pytest.approx(62_100.0 * 0.999)


# --------------------------------------------------------------------------- #
# provenance
# --------------------------------------------------------------------------- #

def test_result_carries_run_id_and_serializes():
    # +0.2R < arm_r 0.35 → HOLD (provenance only)
    r = PositionManager().manage(_pos(), _tick(70_200.0))
    out = r.to_dict()
    assert out["run_id"] == _RUN
    assert out["symbol"] == _SYM
    assert out["action"] == "hold"
    assert out["new_state"] == "initial_risk"


def test_hold_records_only_actually_reviewed_management_alternatives():
    r = PositionManager().manage(_pos(), _tick(70_200.0))
    reviewed = {x.decision_key: x for x in r.reviewed_alternatives}

    assert r.action is PositionAction.HOLD
    assert reviewed["protective_stop"].proposed_action is PositionAction.FULL_EXIT
    assert reviewed["protective_stop"].rejection_reason == "price_above_stop"
    assert reviewed["tp1"].rejection_reason == "target_not_reached"
    assert reviewed["pyramid"].rejection_reason == "insufficient_mfe"
    serialized = r.to_dict()["decision"]
    assert serialized["selected_action"] == "hold"
    assert serialized["selected_reason"] == "hold"
    assert {x["decision_key"] for x in serialized["reviewed_alternatives"]} >= {
        "protective_stop", "tp1", "pyramid",
    }


def test_stop_exit_does_not_claim_later_branches_were_reviewed():
    r = PositionManager().manage(_pos(), _tick(68_900.0))

    assert r.action is PositionAction.FULL_EXIT
    assert r.reason == "stop_hit"
    assert r.reviewed_alternatives == ()


# NB(2026-07-13): exit-forecast 소프트 청산 wire-in 은 대량표본 백테스트서 KR 롱 열위(-0.062R)로
# 폐기·되돌림. 다요인 엔진(exit_forecast.py·test_exit_forecast.py)은 보존하되 불타기 conviction 게이트로
# 재타깃 예정. 이 절의 soft-exit 브랜치 테스트는 브랜치 제거와 함께 삭제(엔진 단위테스트는 test_exit_forecast).


# ── 슬라이스 D: forecast_trace(표시 전용·실소비 attribution) ──────────────────────────────
class TestForecastTrace:
    def test_trace_attached_with_consumed_biases(self):
        # conviction 기본 ON → trace 존재, sector_strength 실소비값이 sector_bias 로 반영.
        ctx = ManageContext(
            last_price=70_500.0, data_ok=True, vwap=70_200.0, day_high=70_800.0,
            day_low=70_000.0, rsi=55.0, rvol=1.0, sector_strength=1.0,
        )
        res = PositionManager().manage(_pos(), ctx)
        tr = res.forecast_trace
        assert isinstance(tr, dict)
        assert tr["lean"] in ("add", "exit", "hold")
        assert tr["sector_bias"] > 0.0        # 실소비 확인(강섹터 +)
        assert set(tr) == {"lean", "score", "n_axes", "regime_bias", "thesis_bias",
                           "catalyst_bias", "sector_bias"}
        assert "forecast_trace" in res.to_dict()

    def test_trace_none_when_all_conviction_features_off(self):
        from stockbot.position.models import ManageParams
        p = ManageParams(
            winner_conviction_modulated=False, pyramid_conviction_gated=False,
            reverse_signal_enabled=False, dynamic_tp_enabled=False,
            promote_to_swing_enabled=False,
        )
        res = PositionManager(p).manage(_pos(), _tick(70_500.0))
        assert res.forecast_trace is None

    def test_trace_reset_per_call_no_leak(self):
        # 첫 호출(trace 有) 후 conviction-off 매니저처럼 두 번째 호출에서 stale 누출이 없는지 —
        # 같은 인스턴스로 두 번 호출해도 각 호출의 ctx 를 반영(1차 강섹터 → 2차 무섹터 = 0).
        pm = PositionManager()
        ctx_a = ManageContext(last_price=70_500.0, data_ok=True, vwap=70_200.0,
                              rsi=55.0, sector_strength=1.0)
        ctx_b = ManageContext(last_price=70_500.0, data_ok=True, vwap=70_200.0, rsi=55.0)
        tr_a = pm.manage(_pos(), ctx_a).forecast_trace
        tr_b = pm.manage(_pos(), ctx_b).forecast_trace
        assert tr_a["sector_bias"] > 0.0
        assert tr_b["sector_bias"] == 0.0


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


def test_runner_structure_trail_refuses_swing_low_above_mark_with_a_reason():
    """RUNNER 배선: 마크 이상 swing low 는 소비하지 않고 사유를 결정 원장에 남긴다."""
    params = ManageParams(
        chandelier_mult=None, winner_conviction_modulated=False, trail_defer_enabled=False,
        pyramid_max_adds=0, rescenario_enabled=False,
    )
    pos = _pos(
        entry_price=110.0, initial_stop=100.0, per_share_risk=10.0, current_stop=118.0,
        high_water_price=130.0, atr_at_entry=2.0, state=PositionState.RUNNER,
    )
    r = PositionManager(params).manage(
        pos, ManageContext(last_price=125.0, live_swing_low=126.0)
    )
    assert r.new_stop_loss == 120.0                 # fixed-R(130-1R) 만 — 구조 125.4 미소비
    alts = [x for x in r.reviewed_alternatives if x.decision_key == "runner_structure_trail"]
    assert len(alts) == 1
    assert alts[0].rejection_reason == "structure_lo_not_below_mark"
    assert alts[0].facts["live_swing_low"] == 126.0
    assert alts[0].facts["last_price"] == 125.0


def test_runner_structure_trail_still_consumes_a_swing_low_below_the_mark():
    """무회귀: 마크 아래 확정 higher-low 는 그대로 구조 트레일로 소비된다(사유 기록 0)."""
    params = ManageParams(
        chandelier_mult=None, winner_conviction_modulated=False, trail_defer_enabled=False,
        pyramid_max_adds=0, rescenario_enabled=False,
    )
    pos = _pos(
        entry_price=110.0, initial_stop=100.0, per_share_risk=10.0, current_stop=118.0,
        high_water_price=130.0, atr_at_entry=2.0, state=PositionState.RUNNER,
    )
    r = PositionManager(params).manage(
        pos, ManageContext(last_price=130.0, live_swing_low=126.0)
    )
    assert r.action == PositionAction.TRAIL
    assert r.new_stop_loss == 125.4                 # 126 - 0.3*2
    assert not [
        x for x in r.reviewed_alternatives if x.decision_key == "runner_structure_trail"
    ]
