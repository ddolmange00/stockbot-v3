"""S0D M-4 피라미딩(불타기, add-to-winner) — shadow-first 구현 테스트.

R = per_share_risk = entry - initial_stop. Fixture: entry 100.0 / initial_stop 90.0 -> R = 10 ->
total_1R = qty_initial(100) x 10 = 1000. 트리거 = 신고가 갱신 틱 ∧ MFE >= pyramid_arm_r ∧
pyramid_count < pyramid_max_adds. add_qty = max(1, floor(직전 leg x ratio)).

검증 축:
  - decider(pure): 트리거 4조건 각 경계·add_qty 결정론·1R 고정 수학 검증식(수치)·raise-only 보존·
    max_adds 소진·precedence(stop/giveback/TP/trail 선점)·상태별.
  - params fail-loud: pyramid_max_adds/size_ratio/arm_r 검증.
  - Position: 불변식 재정의(qty_open <= qty_initial + qty_added_total)·total_1r_krw·pyramid 필드.
  - shadow 집행: consider_manage 가 ADD 를 add leg 체결 모델링 + Position replace + FILL emit·
    gross/heat 캡 초과 시 no-ADD·persist 라운드트립.
  - live no-op: order_loop manage 소비자가 ADD 를 실행하지 않음(포지션 무변경·로그만).
  - giveback 상호작용: ADD 후 high_water 유지(리셋 X)·giveback 분모 축소(보수 방향).
"""
from __future__ import annotations

import pytest

from stockbot.position.models import (
    ManageContext,
    ManageParams,
    Position,
    PositionError,
    PositionState,
)
from stockbot.position.stop_manager import pyramid_new_stop

# 로컬 _pos(**over) 는 Position 팩토리 → 이름 충돌 회피로 shadow 헬퍼는 _shadow_pos 로 별칭 import.

_RUN = "run-s0d-m4"
_SYM = "005930"
_ENTRY = 100.0
_STOP0 = 90.0
_R = 10.0


def _pos(**over) -> Position:
    base = {
        "run_id": _RUN, "symbol": _SYM, "entry_price": _ENTRY, "initial_stop": _STOP0,
        "per_share_risk": _R, "qty_initial": 100, "qty_open": 100,
        "current_stop": _STOP0, "high_water_price": _ENTRY, "state": PositionState.INITIAL_RISK,
        "strategy_id": "S04_swing_breakout",
    }
    base.update(over)
    return Position(**base)


def _params(**over) -> ManageParams:
    # M-4 mechanics 테스트는 conviction 게이트 OFF(arm/depth/ratio/총-1R stop 격리 검증). 게이트 자체는
    # 아래 TestPyramidConvictionGate 가 별도 커버(축 주입).
    base = {"pyramid_max_adds": 3, "pyramid_size_ratio": 0.5, "pyramid_arm_r": 1.0,
            "pyramid_conviction_gated": False}
    base.update(over)
    return ManageParams(**base)


def _tick(price: float, *, data_ok: bool = True, **axes) -> ManageContext:
    return ManageContext(last_price=price, data_ok=data_ok, **axes)


# 100-scale conviction 축(실측: 아래=lean ADD·score 1.7 / weak=HOLD).
_ADD_AXES = {"vwap": 105.0, "day_high": 112.0, "day_low": 100.0, "rsi": 75.0, "rvol": 2.5}
# A2 borderline(실측: 3축 present·plain score 1.08=HOLD < add_thr 1.2·catalyst +0.4 → 1.48=ADD).


# --------------------------------------------------------------------------- #
# Position 스키마 — 불변식·total_1r·pyramid 필드
# --------------------------------------------------------------------------- #

def test_position_defaults_byte_identical_for_non_pyramided():
    # 신규 필드가 기본 0/None -> 비피라미딩 포지션은 기존 계약과 동일(qty_open <= qty_initial).
    p = _pos()
    assert p.qty_added_total == 0 and p.pyramid_count == 0 and p.last_add_qty == 0
    assert p.total_1r_frozen is None
    assert p.total_1r_krw == 1000.0  # 100 x (100-90), frozen None 폴백 = qty_initial x (entry-stop)


def test_position_invariant_allows_open_beyond_initial_with_added():
    # qty_open <= qty_initial + qty_added_total: add 로 open 이 초기 qty 초과 허용(added 만큼).
    p = _pos(qty_open=150, qty_added_total=50, pyramid_count=1, last_add_qty=50)
    assert p.qty_open == 150
    with pytest.raises(PositionError, match="bad qty"):
        _pos(qty_open=151, qty_added_total=50, pyramid_count=1, last_add_qty=50)  # 100+50 < 151


def test_position_pyramid_count_and_last_add_must_agree():
    with pytest.raises(PositionError, match="must agree"):
        _pos(pyramid_count=1, last_add_qty=0)  # count>=1 인데 마지막 add leg 없음
    with pytest.raises(PositionError, match="must agree"):
        _pos(qty_open=150, qty_added_total=50, pyramid_count=0, last_add_qty=50)  # add 있는데 count 0


def test_position_total_1r_frozen_scalar_overrides_derived():
    # total_1r_frozen 이 설정되면 그 값이 total_1r_krw. entry/stop 재앵커돼도 캡 분모 불변.
    # 재앵커 후: entry 105(cum-VWAP)·initial_stop 101(신규 스탑)·high_water>=entry.
    p = _pos(entry_price=105.0, initial_stop=101.0, per_share_risk=4.0, current_stop=101.0,
             high_water_price=110.0, qty_open=150, qty_added_total=50, pyramid_count=1,
             last_add_qty=50, total_1r_frozen=1000.0)
    assert p.total_1r_krw == 1000.0  # 파생(150 x 4=600) 이 아니라 동결 스칼라


def test_position_total_1r_frozen_must_be_positive():
    with pytest.raises(PositionError, match="total_1r_frozen"):
        _pos(total_1r_frozen=0.0)
    with pytest.raises(PositionError, match="total_1r_frozen"):
        _pos(total_1r_frozen=float("nan"))


# --------------------------------------------------------------------------- #
# ManageParams fail-loud
# --------------------------------------------------------------------------- #

@pytest.mark.parametrize("bad", [-1, True])
def test_params_max_adds_must_be_nonneg_int(bad):
    with pytest.raises(ValueError, match="pyramid_max_adds"):
        _params(pyramid_max_adds=bad)


@pytest.mark.parametrize("bad", [0.0, 1.0, 1.5, -0.1, float("nan")])
def test_params_size_ratio_open_interval(bad):
    with pytest.raises(ValueError, match="pyramid_size_ratio"):
        _params(pyramid_size_ratio=bad)


@pytest.mark.parametrize("bad", [0.0, -1.0, float("inf")])
def test_params_arm_r_must_be_positive_finite(bad):
    with pytest.raises(ValueError, match="pyramid_arm_r"):
        _params(pyramid_arm_r=bad)


def test_params_max_adds_zero_is_valid_off():
    ManageParams(pyramid_max_adds=0)  # 0 = 기능 off, 합법


def test_params_arm_r_must_be_ge_time_stop_min_mfe():
    """M-4 conviction demote-only 불변식(safety-audit §3-J): pyramid_arm_r >= time_stop_min_mfe_r."""
    with pytest.raises(ValueError, match="demote-only 불변식"):
        ManageParams(pyramid_arm_r=0.3, time_stop_min_mfe_r=0.5)  # arm < min → 게이트-차단 불타기 time_exit 창
    ManageParams(pyramid_arm_r=0.5, time_stop_min_mfe_r=0.5)  # 경계(==) 합법
    ManageParams(pyramid_arm_r=1.0, time_stop_min_mfe_r=0.5)  # 기본 안전


@pytest.mark.parametrize("bad", [1, 0, "true", None])
def test_params_catalyst_conviction_enabled_must_be_bool(bad):
    # A2: bool footgun 배제(int/None/str = fail-loud). True/False 만 합법.
    with pytest.raises(ValueError, match="catalyst_conviction_enabled"):
        ManageParams(catalyst_conviction_enabled=bad)
    ManageParams(catalyst_conviction_enabled=True)   # 기본 ON
    ManageParams(catalyst_conviction_enabled=False)  # opt-out 합법


@pytest.mark.parametrize("bad", [-0.1, float("nan"), float("inf")])
def test_params_catalyst_w_and_cap_fail_loud(bad):
    # A2 prior 노브: w/cap 은 finite >= 0(≥0 only bias — 음수 불가). 0 = 채널 무게 0(합법).
    with pytest.raises(ValueError, match="w_catalyst"):
        ManageParams(w_catalyst=bad)
    with pytest.raises(ValueError, match="catalyst_cap"):
        ManageParams(catalyst_cap=bad)
    ManageParams(w_catalyst=0.0, catalyst_cap=0.0)  # 0 합법(채널 무게 0)


@pytest.mark.parametrize("bad", [0.0, -1.0, float("nan")])
def test_params_catalyst_severity_scale_fail_loud(bad):
    # A2 prior 노브: scale 은 finite > 0(정규화 분모).
    with pytest.raises(ValueError, match="catalyst_severity_scale"):
        ManageParams(catalyst_severity_scale=bad)


def test_params_catalyst_prior_defaults_match_forecast_params():
    # ManageParams 기본 = ExitForecastParams 기본(1:1 통로 — 미설정 env 시 decider 기본과 byte-동일).
    from stockbot.position.exit_forecast import ExitForecastParams
    mp, fp = ManageParams(), ExitForecastParams()
    assert (mp.w_catalyst, mp.catalyst_cap, mp.catalyst_severity_scale) == (
        fp.w_catalyst, fp.catalyst_cap, fp.catalyst_severity_scale)


# --------------------------------------------------------------------------- #
# env 배선 경계 (PYRAMID_* — live/shadow SAME env 단일소스)
# --------------------------------------------------------------------------- #


def test_pyramid_env_roundtrip_and_fail_loud():
    # Settings(get_int/get_float) → ManageParams 주입 라운드트립 + 잘못된 env 는 boot fail-loud.
    from stockbot.shared.utils.env_loader import Settings

    s = Settings(
        {"PYRAMID_MAX_ADDS": "2", "PYRAMID_SIZE_RATIO": "0.4", "PYRAMID_ARM_R": "1.5"}, "test"
    )
    _d = ManageParams()
    mp = ManageParams(
        pyramid_max_adds=s.get_int("PYRAMID_MAX_ADDS", _d.pyramid_max_adds),
        pyramid_size_ratio=s.get_float("PYRAMID_SIZE_RATIO", _d.pyramid_size_ratio),
        pyramid_arm_r=s.get_float("PYRAMID_ARM_R", _d.pyramid_arm_r),
    )
    assert (mp.pyramid_max_adds, mp.pyramid_size_ratio, mp.pyramid_arm_r) == (2, 0.4, 1.5)
    # 미설정 = prior 기본(3/0.5/1.0) 유지.
    empty = Settings({}, "test")
    assert empty.get_int("PYRAMID_MAX_ADDS", _d.pyramid_max_adds) == 3
    assert empty.get_float("PYRAMID_SIZE_RATIO", _d.pyramid_size_ratio) == 0.5
    assert empty.get_float("PYRAMID_ARM_R", _d.pyramid_arm_r) == 1.0
    # 범위 밖 env(ratio>=1 = anti-martingale 위반) → ManageParams fail-loud(boot 거부).
    bad = Settings({"PYRAMID_SIZE_RATIO": "1.5"}, "test")
    with pytest.raises(ValueError, match="pyramid_size_ratio"):
        ManageParams(
            pyramid_size_ratio=bad.get_float("PYRAMID_SIZE_RATIO", _d.pyramid_size_ratio)
        )


# --------------------------------------------------------------------------- #
# decider 트리거 4조건 각 경계
# --------------------------------------------------------------------------- #

def _tp1_locked_pos(**over) -> Position:
    # TP1_LOCKED, 신고가 트리거를 격리(TP1/TP2/trail 비발화 구간에서 pyramid 만 평가).
    base = {"qty_open": 60, "current_stop": _STOP0, "high_water_price": 105.0,
            "state": PositionState.TP1_LOCKED}
    base.update(over)
    return _pos(**base)


















# --------------------------------------------------------------------------- #
# 1R 고정 수학 검증식 (E3 §2-2)
# --------------------------------------------------------------------------- #





def test_pyramid_new_stop_helper_is_raise_only():
    # 순수 helper: candidate = new_avg - total_1R/new_qty = 103 - 6.667 = 96.33.
    # current_stop 90 < candidate -> candidate 채택. current_stop 99 > candidate -> raise_only 로 99 유지.
    assert pyramid_new_stop(103.0, 1000.0, 150, current_stop=90.0) == pytest.approx(103.0 - 1000.0 / 150)
    assert pyramid_new_stop(103.0, 1000.0, 150, current_stop=99.0) == 99.0  # 현 스탑이 더 높음 -> 유지




# --------------------------------------------------------------------------- #
# precedence — stop/giveback/TP/trail 이 pyramid 선점
# --------------------------------------------------------------------------- #







# --------------------------------------------------------------------------- #
# giveback 상호작용 (ADD 후 high_water 유지·분모 축소 = 보수)
# --------------------------------------------------------------------------- #



# --------------------------------------------------------------------------- #
# D-2: LLM 해석 불타기 veto (현행 manage 계약)
# --------------------------------------------------------------------------- #

class TestInterpretationAddVeto:
    def _add_ready(self):
        # 기존 통과 픽스처 재사용(_tp1_locked_pos + 110 신고가 + 강 conviction 축) = ADD 나와야 정상.
        return _tp1_locked_pos(), _tick(110.0, **_ADD_AXES)




    def test_params_bool_fail_loud(self):
        with pytest.raises(ValueError, match="interpretation_add_veto_enabled"):
            ManageParams(interpretation_add_veto_enabled=1)
