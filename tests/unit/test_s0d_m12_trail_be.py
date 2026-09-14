"""S0D M-1/M-2 — BE 노브(arm_r/lock_r env) + Chandelier-근사 트레일.

flow/13_strategies/S0D_dynamic_plan/plan/02_dynamic_trading_program.md §4 (M-1·M-2) ·
research/03 E2 §5-1(BE)·§5-2(Chandelier 22/3x·monotone-up 강제).

핵심 불변식(테스트로 고정):
  - M-2 chandelier 항은 max-결합이라 fixed-R 트레일보다 항상 같거나 타이트(완화 절대 불가).
  - atr_at_entry None / chandelier_mult None → chandelier 미평가 = 순수 fixed-R = byte-identical.
  - atr_at_entry 지속(Position round-trip·grow·manage replace)이 진입 시점 동결값 유지.
  - M-1: arm_r/lock_r/chandelier_mult 는 env 노브(ARM_R/LOCK_R/TRAIL_CHANDELIER_MULT)·기본 거동 불변.
"""
from __future__ import annotations

import math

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
from stockbot.position.stop_manager import trail_stop
from stockbot.shared.utils.env_loader import Settings

_RUN = "run-m12"
_SYM = "005930"
_ENTRY = 100.0
_STOP0 = 90.0
_R = 10.0


def _pos(**over) -> Position:
    base = {
        "run_id": _RUN, "symbol": _SYM, "entry_price": _ENTRY, "initial_stop": _STOP0,
        "per_share_risk": _R, "qty_initial": 100, "qty_open": 100,
        "current_stop": _STOP0, "high_water_price": _ENTRY, "state": PositionState.RUNNER,
    }
    base.update(over)
    return Position(**base)


# ------------------------------------------------------------------ M-2 trail_stop 순수 기하

def test_chandelier_none_is_pure_fixed_r():
    """atr_entry None 또는 chandelier_mult None → fixed-R 트레일과 byte-identical."""
    base = trail_stop(90.0, 110.0, 10.0, 1.0)  # high_water 110 - 1R(10) = 100
    assert base == 100.0
    assert trail_stop(90.0, 110.0, 10.0, 1.0, atr_entry=None, chandelier_mult=3.0) == base
    assert trail_stop(90.0, 110.0, 10.0, 1.0, atr_entry=2.0, chandelier_mult=None) == base


def test_chandelier_tighter_applied():
    """chandelier 후보(high_water - mult*atr)가 fixed-R 보다 타이트하면 그 값이 채택된다."""
    # fixed-R candidate = 110 - 10 = 100. chandelier = 110 - 3*2 = 104 (더 타이트/높음) → 104.
    got = trail_stop(90.0, 110.0, 10.0, 1.0, atr_entry=2.0, chandelier_mult=3.0)
    assert got == 104.0


def test_chandelier_looser_never_loosens():
    """chandelier 후보가 fixed-R 보다 느슨하면(더 낮으면) fixed-R 이 이긴다 — 완화 절대 불가 증명."""
    # fixed-R = 100. chandelier = 110 - 3*5 = 95 (더 느슨/낮음) → max = 100.
    got = trail_stop(90.0, 110.0, 10.0, 1.0, atr_entry=5.0, chandelier_mult=3.0)
    assert got == 100.0


@pytest.mark.parametrize("atr_entry", [2.0, 3.5, 8.0, 12.0])
@pytest.mark.parametrize("mult", [1.5, 3.0, 5.0])
def test_chandelier_never_below_fixed_r(atr_entry, mult):
    """전 (atr, mult) 그리드: chandelier-결합 stop >= 순수 fixed-R stop (raise-only 방향 보장)."""
    fixed = trail_stop(90.0, 130.0, 10.0, 1.0)
    combined = trail_stop(90.0, 130.0, 10.0, 1.0, atr_entry=atr_entry, chandelier_mult=mult)
    assert combined >= fixed


@pytest.mark.parametrize("bad_atr", [0.0, -1.0, float("nan"), float("inf")])
def test_chandelier_bad_atr_fail_open_to_fixed_r(bad_atr):
    """비유한/<=0 atr_entry = 미평가(fail-open, no raise) — 러너 트레일이 bad ATR 로 죽지 않는다."""
    base = trail_stop(90.0, 110.0, 10.0, 1.0)
    assert trail_stop(90.0, 110.0, 10.0, 1.0, atr_entry=bad_atr, chandelier_mult=3.0) == base


def test_chandelier_raise_only_clamp():
    """chandelier 후보가 현 스톱보다 낮으면 현 스톱 유지(raise_only) — falling high-water 무해."""
    # current_stop 105, high_water 110, chandelier = 104, fixed-R = 100 → max(105, 104, 100) = 105.
    assert trail_stop(105.0, 110.0, 10.0, 1.0, atr_entry=2.0, chandelier_mult=3.0) == 105.0


# ------------------------------------------------------------------ Position atr_at_entry 계약

def test_position_atr_at_entry_default_none():
    assert _pos().atr_at_entry is None


def test_position_atr_at_entry_valid():
    assert _pos(atr_at_entry=2.5).atr_at_entry == 2.5


@pytest.mark.parametrize("bad", [0.0, -1.0, float("nan"), float("inf")])
def test_position_atr_at_entry_invalid_fails_loud(bad):
    with pytest.raises(PositionError):
        _pos(atr_at_entry=bad)


# ------------------------------------------------------------------ ManageParams chandelier_mult 계약

def test_manage_params_chandelier_default():
    assert ManageParams().chandelier_mult == 3.0


def test_manage_params_chandelier_none_ok():
    assert ManageParams(chandelier_mult=None).chandelier_mult is None


@pytest.mark.parametrize("bad", [0.0, -1.0, float("nan"), float("inf")])
def test_manage_params_chandelier_invalid_fails_loud(bad):
    with pytest.raises(ValueError):
        ManageParams(chandelier_mult=bad)


# ------------------------------------------------------------------ manage() RUNNER 배선

def test_runner_trail_uses_chandelier_when_atr_present():
    """RUNNER 틱: atr_at_entry 존재 시 chandelier 항이 fixed-R 보다 타이트하면 그 stop 으로 TRAIL."""
    # entry 100 / stop0 90 / R 10. RUNNER, high_water 130, atr 2.0, mult 3.0.
    # fixed-R = 130 - 10 = 120. chandelier = 130 - 6 = 124 (타이트) → 124.
    pos = _pos(state=PositionState.RUNNER, high_water_price=130.0, atr_at_entry=2.0)
    r = PositionManager(ManageParams(chandelier_mult=3.0)).manage(
        pos, ManageContext(last_price=130.0)
    )
    assert r.action is PositionAction.TRAIL
    assert r.new_stop_loss == 124.0


def test_runner_trail_byte_identical_when_atr_none():
    """atr_at_entry None → chandelier 미평가 → 순수 fixed-R 트레일(기본 거동 불변)."""
    pos = _pos(state=PositionState.RUNNER, high_water_price=130.0, atr_at_entry=None)
    r = PositionManager(ManageParams(chandelier_mult=3.0)).manage(
        pos, ManageContext(last_price=130.0)
    )
    assert r.action is PositionAction.TRAIL
    assert r.new_stop_loss == 120.0  # 130 - 1R(10), chandelier 미개입


def test_runner_trail_byte_identical_when_mult_none():
    """chandelier_mult None(off) → atr 있어도 미평가 → 순수 fixed-R(기본 거동 불변)."""
    pos = _pos(state=PositionState.RUNNER, high_water_price=130.0, atr_at_entry=2.0)
    r = PositionManager(ManageParams(chandelier_mult=None)).manage(
        pos, ManageContext(last_price=130.0)
    )
    assert r.new_stop_loss == 120.0


def test_manage_result_preserves_atr_at_entry_via_replace():
    """manage 결과 적용(replace)이 atr_at_entry 를 보존 — 다음 틱 chandelier 재평가 가능(동결값 유지)."""
    from dataclasses import replace

    pos = _pos(state=PositionState.RUNNER, high_water_price=130.0, atr_at_entry=2.0)
    r = PositionManager(ManageParams(chandelier_mult=3.0)).manage(
        pos, ManageContext(last_price=130.0)
    )
    nxt = replace(
        pos, current_stop=r.new_stop_loss, high_water_price=r.new_high_water, state=r.new_state
    )
    assert nxt.atr_at_entry == 2.0  # 진입 시점 동결값 유지(재계산 없음)


# ------------------------------------------------------------------ M-1 env 라운드트립

def test_env_chandelier_mult_roundtrip():
    s = Settings({"TRAIL_CHANDELIER_MULT": "5.0"}, "test")
    assert s.get_float("TRAIL_CHANDELIER_MULT", ManageParams().chandelier_mult or 3.0) == 5.0


def test_env_arm_lock_roundtrip():
    s = Settings({"ARM_R": "2.0", "LOCK_R": "0.5"}, "test")
    _def = ManageParams()
    assert s.get_float("ARM_R", _def.arm_r) == 2.0
    assert s.get_float("LOCK_R", _def.lock_r) == 0.5


def test_env_unset_defaults_preserve_baseline_behavior():
    """env 미설정 → ManageParams 기본값(arm 0.35/lock 0.0/mult 3.0) — 기본 거동 불변 증명.

    M-U9(bd0a596): arm_r 기본 0.75→0.35(prior-first, pre-TP1 BE 더 이르게). env fallback 이
    ManageParams 현행 기본값을 그대로 반사함을 검증(테스트 의도 = env 미설정 시 기본값 반사)."""
    s = Settings({}, "test")
    _def = ManageParams()
    assert s.get_float("ARM_R", _def.arm_r) == 0.35
    assert s.get_float("LOCK_R", _def.lock_r) == 0.0
    assert s.get_float("TRAIL_CHANDELIER_MULT", _def.chandelier_mult or 3.0) == 3.0


def test_env_arm_r_upshift_still_below_tp1():
    """M-1: E2 권고 2.0 상향 시에도 arm_r < tp1_r 불변식 유지(2.0 < 3.0 tp1 로 검증)."""
    mp = ManageParams(arm_r=2.0, tp1_r=3.0)
    assert mp.arm_r == 2.0
    # arm_r >= tp1_r 이면 fail-loud(상태머신 붕괴 방지)
    with pytest.raises(ValueError):
        ManageParams(arm_r=2.0, tp1_r=1.5)


# ------------------------------------------------------------------ ShadowBook persist 라운드트립

def test_shadow_position_serialize_roundtrip_atr():
    """D7 왕복: atr_at_entry 가 serialize→deserialize 로 보존된다."""
    from stockbot.app.runtime.shadow_lifecycle import ShadowBook

    pos = _pos(state=PositionState.RUNNER, high_water_price=130.0, atr_at_entry=2.5)
    d = ShadowBook._serialize_position(pos)
    assert d["atr_at_entry"] == 2.5
    back = ShadowBook._deserialize_position(d)
    assert back.atr_at_entry == 2.5


def test_shadow_position_deserialize_old_file_graceful_none():
    """구 파일(키 부재) → atr_at_entry None 폴백(graceful·chandelier 미평가)."""
    from stockbot.app.runtime.shadow_lifecycle import ShadowBook

    pos = _pos(state=PositionState.RUNNER, high_water_price=130.0, atr_at_entry=2.5)
    d = ShadowBook._serialize_position(pos)
    d.pop("atr_at_entry")  # 배포 前 구 파일 시뮬
    back = ShadowBook._deserialize_position(d)
    assert back.atr_at_entry is None


def test_shadow_position_deserialize_corrupt_atr_fails_loud():
    """손상값(음수/비유한)은 Position.__post_init__ 재검이 raise (D7 corrupt fail-loud 정합)."""
    from stockbot.app.runtime.shadow_lifecycle import ShadowBook

    pos = _pos(state=PositionState.RUNNER, high_water_price=130.0, atr_at_entry=2.5)
    d = ShadowBook._serialize_position(pos)
    d["atr_at_entry"] = -1.0
    with pytest.raises(PositionError):
        ShadowBook._deserialize_position(d)


def test_atr_finite_positive_only_semantics():
    """방어: atr_at_entry 는 finite>0 만 유효(math.isfinite 정합) — 계약 명세 고정."""
    assert math.isfinite(2.0) and 2.0 > 0
    for bad in (0.0, -0.001, float("nan"), float("inf")):
        assert not (math.isfinite(bad) and bad > 0)


# ================================================================== M-L3 RUNNER 구조 트레일
# 확정 higher-low(분봉 완료 스윙 저 = ManageContext.live_swing_low)를 fixed-R·chandelier 와 max-결합.
# 불변식: max-결합 + raise_only → 절대 완화 불가(더 낮은 스윙 저는 후보<current → 폐기 = higher-low 강제).

def test_structure_trail_tighter_applied():
    """structure 후보(swing_lo - buffer*atr)가 fixed-R 보다 타이트하면 채택된다."""
    # fixed-R = 130 - 10 = 120. structure = 126 - 0.3*2 = 125.4 (더 타이트/높음) → 125.4.
    got = trail_stop(90.0, 130.0, 10.0, 1.0, atr_entry=2.0,
                     structure_lo=126.0, structure_buffer_atr_mult=0.3)
    assert got == 125.4


def test_structure_trail_looser_never_loosens():
    """structure 후보가 fixed-R 보다 느슨하면(더 낮으면) fixed-R 이 이긴다 — 완화 절대 불가."""
    # fixed-R = 120. structure = 118 - 0.6 = 117.4 (더 낮음) → max = 120.
    got = trail_stop(90.0, 130.0, 10.0, 1.0, atr_entry=2.0,
                     structure_lo=118.0, structure_buffer_atr_mult=0.3)
    assert got == 120.0


def test_structure_trail_none_is_pure_fixed_r():
    """structure_lo None → structure 항 미평가 = fixed-R 트레일 byte-identical."""
    base = trail_stop(90.0, 130.0, 10.0, 1.0)
    assert trail_stop(90.0, 130.0, 10.0, 1.0, atr_entry=2.0,
                      structure_lo=None, structure_buffer_atr_mult=0.3) == base


def test_structure_trail_atr_none_not_evaluated():
    """atr_entry None → ATR-스케일 버퍼 미정의 → structure 항 미평가(byte-identical)."""
    base = trail_stop(90.0, 130.0, 10.0, 1.0)
    assert trail_stop(90.0, 130.0, 10.0, 1.0, atr_entry=None,
                      structure_lo=126.0, structure_buffer_atr_mult=0.3) == base


def test_structure_trail_zero_buffer_is_exact_swing_low():
    """buffer_mult 0 → structure 후보 = swing_lo 정확히(버퍼 없음)."""
    got = trail_stop(90.0, 130.0, 10.0, 1.0, atr_entry=2.0,
                     structure_lo=125.0, structure_buffer_atr_mult=0.0)
    assert got == 125.0


@pytest.mark.parametrize("bad_slo", [0.0, -1.0, float("nan"), float("inf")])
def test_structure_trail_bad_slo_fail_open(bad_slo):
    """비유한/<=0 structure_lo = 미평가(fail-open) — 러너 트레일이 bad 값으로 죽지 않는다."""
    base = trail_stop(90.0, 130.0, 10.0, 1.0)
    assert trail_stop(90.0, 130.0, 10.0, 1.0, atr_entry=2.0,
                      structure_lo=bad_slo, structure_buffer_atr_mult=0.3) == base


def test_structure_trail_raise_only_clamp_lower_swing_low_discarded():
    """★higher-low 강제: 더 낮은 스윙 저(눌림)는 후보<current_stop → 폐기(스탑 유지·완화 불가)."""
    # current_stop 125.4(직전 higher-low), 새 swing_lo 122 → 후보 121.4 < 125.4 → 유지.
    assert trail_stop(125.4, 130.0, 10.0, 1.0, atr_entry=2.0,
                      structure_lo=122.0, structure_buffer_atr_mult=0.3) == 125.4


@pytest.mark.parametrize("atr_entry", [2.0, 3.5, 8.0])
@pytest.mark.parametrize("mult", [0.0, 0.3, 1.0])
def test_structure_trail_never_below_fixed_r(atr_entry, mult):
    """전 (atr, buffer_mult) 그리드: structure-결합 stop >= 순수 fixed-R (raise-only 방향 보장)."""
    fixed = trail_stop(90.0, 130.0, 10.0, 1.0)
    combined = trail_stop(90.0, 130.0, 10.0, 1.0, atr_entry=atr_entry,
                          structure_lo=127.0, structure_buffer_atr_mult=mult)
    assert combined >= fixed


def test_structure_and_chandelier_max_combined():
    """3항 max-결합: fixed-R·chandelier·structure 중 가장 타이트(높은) 값 채택."""
    # fixed-R 120 · chandelier 130-3*2=124 · structure 128-0.6=127.4 → 127.4.
    got = trail_stop(90.0, 130.0, 10.0, 1.0, atr_entry=2.0, chandelier_mult=3.0,
                     structure_lo=128.0, structure_buffer_atr_mult=0.3)
    assert got == 127.4


# ------------------------------------------------------------------ manage() RUNNER 구조 배선

def _runner_params(**over):
    base = {
        "chandelier_mult": None, "winner_conviction_modulated": False,
        "trail_defer_enabled": False, "pyramid_max_adds": 0, "rescenario_enabled": False,
    }
    base.update(over)
    return ManageParams(**base)


def test_runner_trail_uses_structure_when_swing_low_present():
    """RUNNER 틱: live_swing_low 존재·구조 후보가 fixed-R 보다 타이트하면 그 stop 으로 TRAIL."""
    pos = _pos(state=PositionState.RUNNER, current_stop=118.0,
               high_water_price=130.0, atr_at_entry=2.0)
    r = PositionManager(_runner_params()).manage(
        pos, ManageContext(last_price=130.0, live_swing_low=126.0)
    )
    assert r.action is PositionAction.TRAIL
    assert r.new_stop_loss == 125.4  # 126 - 0.3*2, fixed-R(120) 보다 타이트


def test_runner_trail_byte_identical_when_swing_low_none():
    """live_swing_low None → 구조 항 미평가 → 순수 fixed-R 트레일(기존 거동 불변)."""
    pos = _pos(state=PositionState.RUNNER, current_stop=118.0,
               high_water_price=130.0, atr_at_entry=2.0)
    r = PositionManager(_runner_params()).manage(
        pos, ManageContext(last_price=130.0, live_swing_low=None)
    )
    assert r.action is PositionAction.TRAIL
    assert r.new_stop_loss == 120.0  # 130 - 1R, 구조 미개입


def test_runner_trail_byte_identical_when_structure_trail_disabled():
    """runner_structure_trail_enabled=False → live_swing_low 있어도 구조 항 미배선(fixed-R)."""
    pos = _pos(state=PositionState.RUNNER, current_stop=118.0,
               high_water_price=130.0, atr_at_entry=2.0)
    r = PositionManager(_runner_params(runner_structure_trail_enabled=False)).manage(
        pos, ManageContext(last_price=130.0, live_swing_low=126.0)
    )
    assert r.action is PositionAction.TRAIL
    assert r.new_stop_loss == 120.0


# ------------------------------------------------------------------ ManageParams M-L3 계약

def test_manage_params_structure_trail_defaults():
    mp = ManageParams()
    assert mp.runner_structure_trail_enabled is True
    assert mp.runner_structure_buffer_atr_mult == 0.3


def test_manage_params_structure_buffer_zero_ok():
    assert ManageParams(runner_structure_buffer_atr_mult=0.0).runner_structure_buffer_atr_mult == 0.0


@pytest.mark.parametrize("bad", [-0.1, float("nan"), float("inf")])
def test_manage_params_structure_buffer_invalid_fails_loud(bad):
    with pytest.raises(ValueError):
        ManageParams(runner_structure_buffer_atr_mult=bad)


def test_manage_params_structure_trail_enabled_non_bool_fails_loud():
    with pytest.raises(ValueError):
        ManageParams(runner_structure_trail_enabled=1)
