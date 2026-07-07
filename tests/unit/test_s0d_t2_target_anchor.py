"""S0D T-2 — target-앵커 TP1 모드 (구조 목표가를 관리 경로가 소비).

flow/13_strategies/S0D_dynamic_plan/plan/02_dynamic_trading_program.md §3 (T-2) ·
research/03 E2 §3-1(structure target 1순위 합의)·§3-4(혼합: 구조 target 을 R 로 검증).

핵심 불변식(테스트로 고정):
  - "structure_target" 모드 = TP1 발동가 min(entry + tp1_r*R, target_at_entry) → 구조 목표가
    더 가까우면 조기 익절, R 목표가 더 가까우면 R 목표(항상 기존과 같거나 빠른 익절 = 보수 방향).
  - "r_multiple" 기본 모드 = 순수 R 사다리(entry + tp1_r*R) = 기존 거동 byte-불변(핀).
  - target_at_entry None/degenerate(<=entry) → r_multiple 폴백(fail-open·byte-불변).
  - tp1_anchor 허용값 밖 = ManageParams.__post_init__ fail-loud.
  - target_at_entry: Position round-trip(serialize/deserialize)·replace 보존·구 파일 graceful None.
  - live 는 target_at_entry 미스탬프(None) → "structure_target" 여도 폴백 = live byte-불변.
"""
from __future__ import annotations

import math

import pytest

from engine.position.models import (
    ManageContext,
    ManageParams,
    Position,
    PositionAction,
    PositionError,
    PositionState,
)
from engine.position.position_manager import PositionManager
from engine.position.take_profit_manager import tp1_target_price, tp_target
from engine.shared.utils.env_loader import Settings

_RUN = "run-t2"
_SYM = "005930"
_ENTRY = 100.0
_STOP0 = 90.0
_R = 10.0  # entry - stop => R-target(tp1_r=1.0) = 110.0


def _pos(**over) -> Position:
    base = {
        "run_id": _RUN, "symbol": _SYM, "entry_price": _ENTRY, "initial_stop": _STOP0,
        "per_share_risk": _R, "qty_initial": 100, "qty_open": 100,
        "current_stop": _STOP0, "high_water_price": _ENTRY,
        "state": PositionState.INITIAL_RISK,
    }
    base.update(over)
    return Position(**base)


# ------------------------------------------------------------------ tp1_target_price 순수 min 결합

def test_tp1_price_r_multiple_ignores_target():
    """기본 r_multiple: target_at_entry 를 무시하고 entry+tp1_r*R = 110(byte-불변)."""
    assert tp1_target_price(
        _ENTRY, _R, 1.0, anchor="r_multiple", target_at_entry=105.0
    ) == tp_target(_ENTRY, _R, 1.0) == 110.0


def test_tp1_price_structure_closer_takes_structure():
    """structure_target: 구조 목표(105)가 R 목표(110)보다 가까움 → min = 105(조기 익절)."""
    assert tp1_target_price(
        _ENTRY, _R, 1.0, anchor="structure_target", target_at_entry=105.0
    ) == 105.0


def test_tp1_price_structure_farther_takes_r_target():
    """structure_target: 구조 목표(130)가 R 목표(110)보다 멀면 min = 110(기존과 동일)."""
    assert tp1_target_price(
        _ENTRY, _R, 1.0, anchor="structure_target", target_at_entry=130.0
    ) == 110.0


def test_tp1_price_structure_equal_r_target():
    """경계: 구조 목표 == R 목표(110) → min = 110(같음)."""
    assert tp1_target_price(
        _ENTRY, _R, 1.0, anchor="structure_target", target_at_entry=110.0
    ) == 110.0


@pytest.mark.parametrize("bad_target", [None, 100.0, 99.0, 0.0])
def test_tp1_price_none_or_degenerate_fallback_to_r(bad_target):
    """None / target<=entry(degenerate·체결가 초과) → r_multiple 폴백(fail-open) = 110."""
    assert tp1_target_price(
        _ENTRY, _R, 1.0, anchor="structure_target", target_at_entry=bad_target
    ) == 110.0


def test_tp1_price_never_widens_beyond_r_target():
    """불변식: structure_target 은 항상 R 목표 이하(min) — TP1 이 결코 넓어지지 않음(보수 방향)."""
    r_target = tp_target(_ENTRY, _R, 1.0)
    for tgt in (101.0, 105.0, 109.999, 110.0, 130.0):
        px = tp1_target_price(_ENTRY, _R, 1.0, anchor="structure_target", target_at_entry=tgt)
        assert px <= r_target


# ------------------------------------------------------------------ Position target_at_entry 계약

def test_position_target_at_entry_default_none():
    assert _pos().target_at_entry is None


def test_position_target_at_entry_valid():
    assert _pos(target_at_entry=105.0).target_at_entry == 105.0


@pytest.mark.parametrize("bad", [0.0, -1.0, float("nan"), float("inf")])
def test_position_target_at_entry_invalid_fails_loud(bad):
    with pytest.raises(PositionError):
        _pos(target_at_entry=bad)


def test_position_target_below_entry_allowed_by_contract():
    """계약: target<=entry 도 finite>0 이면 Position 은 허용(방향 검증은 소비 시점 폴백이 담당)."""
    p = _pos(target_at_entry=95.0)  # < entry(체결가 degenerate) — 생성은 통과
    assert p.target_at_entry == 95.0


# ------------------------------------------------------------------ ManageParams tp1_anchor 계약

def test_manage_params_tp1_anchor_default_r_multiple():
    assert ManageParams().tp1_anchor == "r_multiple"


def test_manage_params_tp1_anchor_structure_ok():
    assert ManageParams(tp1_anchor="structure_target").tp1_anchor == "structure_target"


@pytest.mark.parametrize("bad", ["", "R_MULTIPLE", "struct", "target", "rmultiple", None])
def test_manage_params_tp1_anchor_invalid_fails_loud(bad):
    with pytest.raises(ValueError):
        ManageParams(tp1_anchor=bad)


# ------------------------------------------------------------------ manage() 결정핵 (분기 3.5/4)

def test_manage_structure_mode_fires_tp1_at_structure_target():
    """structure_target: price 가 구조 목표(105)>=이고 R 목표(110)<이면 TP1 발동·exit_price=105."""
    pos = _pos(target_at_entry=105.0)
    res = PositionManager(ManageParams(tp1_anchor="structure_target", tp1_fraction=0.4)).manage(
        pos, ManageContext(last_price=106.0, data_ok=True)
    )
    assert res.action == PositionAction.PARTIAL_EXIT
    assert res.exit_price == 105.0
    assert res.exit_qty == 40  # floor(100 * 0.4)
    assert res.new_state == PositionState.TP1_LOCKED


def test_manage_r_multiple_mode_holds_below_r_target():
    """r_multiple(기본): 같은 price 106 은 R 목표 110 미달 → TP1 미발동(HOLD/TRAIL)."""
    pos = _pos(target_at_entry=105.0)
    res = PositionManager(ManageParams(tp1_anchor="r_multiple", tp1_fraction=0.4)).manage(
        pos, ManageContext(last_price=106.0, data_ok=True)
    )
    assert res.action in (PositionAction.HOLD, PositionAction.TRAIL)


def test_manage_structure_mode_none_target_falls_back():
    """structure_target 이어도 target None → r_multiple 폴백 → price 106 은 미발동."""
    pos = _pos(target_at_entry=None)
    res = PositionManager(ManageParams(tp1_anchor="structure_target", tp1_fraction=0.4)).manage(
        pos, ManageContext(last_price=106.0, data_ok=True)
    )
    assert res.action in (PositionAction.HOLD, PositionAction.TRAIL)


def test_manage_structure_mode_farther_target_matches_r_ladder():
    """구조 목표(130)>R 목표(110): price 111(>=110·<130) 에서 R 목표로 발동·exit_price=110."""
    pos = _pos(target_at_entry=130.0)
    res = PositionManager(ManageParams(tp1_anchor="structure_target", tp1_fraction=0.4)).manage(
        pos, ManageContext(last_price=111.0, data_ok=True)
    )
    assert res.action == PositionAction.PARTIAL_EXIT
    assert res.exit_price == 110.0


def test_manage_default_byte_identical_to_pre_t2():
    """핀: 기본 ManageParams(anchor 미지정)로 TP1 이 정확히 R 목표(110)에서 발동 — 기존 거동 불변.
    target_at_entry 가 세팅돼 있어도 기본 모드는 무시한다(회귀 방지)."""
    pos = _pos(target_at_entry=105.0)
    # R 목표 미달(109) → 미발동
    res_hold = PositionManager(ManageParams()).manage(
        pos, ManageContext(last_price=109.0, data_ok=True)
    )
    assert res_hold.action in (PositionAction.HOLD, PositionAction.TRAIL)
    # R 목표 도달(110) → 발동·exit_price=110(구조 105 무시)
    res_fire = PositionManager(ManageParams()).manage(
        pos, ManageContext(last_price=110.0, data_ok=True)
    )
    assert res_fire.action == PositionAction.PARTIAL_EXIT
    assert res_fire.exit_price == 110.0


def test_manage_arm_breakeven_respects_effective_tp1():
    """분기 3.5: arm 은 price < 유효 TP1 에서만 arming. structure 모드로 TP1=105 이 되면
    price 106(>=105) 은 arm 을 건너뛰고 branch 4(TP1 발동)로 통과 — 상태머신 불변식."""
    pos = _pos(target_at_entry=105.0, high_water_price=106.0)
    res = PositionManager(
        ManageParams(tp1_anchor="structure_target", tp1_fraction=0.4, arm_r=0.75)
    ).manage(pos, ManageContext(last_price=106.0, data_ok=True))
    # arm(TRAIL breakeven_armed)이 아니라 TP1 partial 이어야 한다
    assert res.action == PositionAction.PARTIAL_EXIT
    assert res.exit_price == 105.0


# ------------------------------------------------------------------ env TP1_ANCHOR 라운드트립

def test_env_tp1_anchor_roundtrip():
    s = Settings({"TP1_ANCHOR": "structure_target"}, "test")
    assert s.get("TP1_ANCHOR", ManageParams().tp1_anchor) == "structure_target"


def test_env_tp1_anchor_unset_defaults_r_multiple():
    """env 미설정 → 기본 r_multiple(기본 거동 불변 증명)."""
    s = Settings({}, "test")
    assert s.get("TP1_ANCHOR", ManageParams().tp1_anchor) == "r_multiple"


def test_env_tp1_anchor_bad_value_fails_loud_at_construction():
    """오타 env 는 ManageParams 생성 시 fail-loud(무음 흡수 금지)."""
    s = Settings({"TP1_ANCHOR": "bogus"}, "test")
    with pytest.raises(ValueError):
        ManageParams(tp1_anchor=s.get("TP1_ANCHOR", ManageParams().tp1_anchor))


# ------------------------------------------------------------------ ShadowBook persist 라운드트립

def test_shadow_position_serialize_roundtrip_target():
    """D7 왕복: target_at_entry 가 serialize→deserialize 로 보존된다."""
    from engine.orchestration.runtime.shadow_lifecycle import ShadowBook

    pos = _pos(target_at_entry=105.0)
    d = ShadowBook._serialize_position(pos)
    assert d["target_at_entry"] == 105.0
    back = ShadowBook._deserialize_position(d)
    assert back.target_at_entry == 105.0


def test_shadow_position_deserialize_old_file_graceful_none():
    """구 파일(키 부재) → target_at_entry None 폴백(graceful·r_multiple 폴백)."""
    from engine.orchestration.runtime.shadow_lifecycle import ShadowBook

    pos = _pos(target_at_entry=105.0)
    d = ShadowBook._serialize_position(pos)
    d.pop("target_at_entry")  # 배포 前 구 파일 시뮬
    back = ShadowBook._deserialize_position(d)
    assert back.target_at_entry is None


def test_shadow_position_deserialize_corrupt_target_fails_loud():
    """손상값(음수/비유한)은 Position.__post_init__ 재검이 raise (D7 corrupt fail-loud 정합)."""
    from engine.orchestration.runtime.shadow_lifecycle import ShadowBook

    pos = _pos(target_at_entry=105.0)
    d = ShadowBook._serialize_position(pos)
    d["target_at_entry"] = -1.0
    with pytest.raises(PositionError):
        ShadowBook._deserialize_position(d)


def test_manage_replace_preserves_target_at_entry():
    """manage 결과 적용(replace)이 target_at_entry 를 보존 — 다음 틱 동일 구조 목표 재사용(동결값 유지)."""
    from dataclasses import replace

    pos = _pos(target_at_entry=105.0)
    nxt = replace(pos, high_water_price=104.0)
    assert nxt.target_at_entry == 105.0


def test_target_finite_positive_only_semantics():
    """방어: target_at_entry 는 finite>0 만 유효(math.isfinite 정합) — 계약 명세 고정."""
    assert math.isfinite(105.0) and 105.0 > 0
    for bad in (0.0, -0.001, float("nan"), float("inf")):
        assert not (math.isfinite(bad) and bad > 0)
