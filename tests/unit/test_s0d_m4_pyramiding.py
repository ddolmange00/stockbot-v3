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

import json
import math
from datetime import UTC, datetime

import pytest

from stockbot.app.runtime.shadow_lifecycle import ShadowBook, make_position_key
from stockbot.position.models import (
    ManageContext,
    ManageParams,
    Position,
    PositionAction,
    PositionError,
    PositionState,
)
from stockbot.position.position_manager import PositionManager
from stockbot.position.stop_manager import pyramid_new_stop
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot

# 로컬 _pos(**over) 는 Position 팩토리 → 이름 충돌 회피로 shadow 헬퍼는 _shadow_pos 로 별칭 import.
from ._shadow_keys import _pos as _shadow_pos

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
_WEAK_AXES = {"vwap": 112.0, "day_high": 112.0, "day_low": 100.0, "rsi": 45.0, "rvol": 0.3}
# A2 borderline(실측: 3축 present·plain score 1.08=HOLD < add_thr 1.2·catalyst +0.4 → 1.48=ADD).
_BORDERLINE_AXES = {"vwap": 105.0, "day_high": 112.0, "day_low": 100.0, "rsi": 60.0, "rvol": 1.0}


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

def test_pyramid_env_keys_wired_in_both_loops():
    """SAME-env 드리프트 가드 — O-7(2026-07-19) 이후 판: 구 소스-문자열 assert(인라인 빌드 전제)는
    load_manage_params 공유 로더 이관으로 obsolete. 이제 가드는 ①양 루프가 같은 로더 심볼을 실배선
    (is-동일성) ②로더가 PYRAMID/CATALYST/SECTOR/VELOCITY/INTERPRETATION env 를 실반영(기능 검증 —
    문자열 매칭이 아니라 값 관통). 인라인 재발산 자체는 test_env_parity 래칫이 red 로 잡는다."""
    import stockbot.app.runtime.observe_loop as _ol
    import stockbot.app.runtime.order_loop as _rl
    from stockbot.position.models import load_manage_params
    from stockbot.shared.utils.env_loader import Settings

    assert _rl.load_manage_params is load_manage_params
    assert _ol.load_manage_params is load_manage_params
    s = Settings({
        "PYRAMID_MAX_ADDS": "2", "PYRAMID_SIZE_RATIO": "0.4", "PYRAMID_ARM_R": "1.5",
        "CATALYST_CONVICTION_ENABLED": "false", "CATALYST_W": "0.11", "CATALYST_CAP": "0.22",
        "CATALYST_SEVERITY_SCALE": "7.5", "SECTOR_BIAS_W": "0.33", "SECTOR_BIAS_CAP": "0.44",
        "VELOCITY_CATALYST_SEVERITY": "9.0", "VELOCITY_CATALYST_MAX_AGE_SEC": "1234",
        "INTERPRETATION_CATALYST_MAX": "3.0", "INTERPRETATION_ADD_VETO_ENABLED": "false",
    }, "test")
    mp = load_manage_params(s)
    assert (mp.pyramid_max_adds, mp.pyramid_size_ratio, mp.pyramid_arm_r) == (2, 0.4, 1.5)
    assert mp.catalyst_conviction_enabled is False
    assert (mp.w_catalyst, mp.catalyst_cap, mp.catalyst_severity_scale) == (0.11, 0.22, 7.5)
    assert (mp.w_sector, mp.sector_cap) == (0.33, 0.44)
    assert (mp.velocity_catalyst_severity, mp.velocity_catalyst_max_age_sec) == (9.0, 1234.0)
    assert mp.interpretation_catalyst_max == 3.0
    assert mp.interpretation_add_veto_enabled is False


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


class TestPyramidConvictionGate:
    """M-4 conviction 게이트(prior-first): 신고가·MFE 충족해도 다축 conviction(ADD lean) 없으면 불타기 차단."""

    def test_gate_on_blocks_add_without_conviction(self):
        # 신고가·MFE 충족(price 110>high 105·mfe 1R)이나 conviction 축 부재 → forecast HOLD → ADD 차단.
        res = PositionManager(_params(pyramid_conviction_gated=True)).manage(
            _tp1_locked_pos(), _tick(110.0))
        assert res.action is not PositionAction.ADD

    def test_gate_on_allows_add_with_strong_conviction(self):
        # 신고가·MFE 충족 + 강 conviction(rvol surge·vwap 위·rsi 강 = ADD lean) → 불타기 발화.
        res = PositionManager(_params(pyramid_conviction_gated=True)).manage(
            _tp1_locked_pos(), _tick(110.0, **_ADD_AXES))
        assert res.action is PositionAction.ADD and res.reason == "pyramid_add"

    def test_gate_on_blocks_add_with_weak_conviction(self):
        # 축은 있으나 약함(HOLD lean) → 차단(신고가만으로 불타기 금지).
        res = PositionManager(_params(pyramid_conviction_gated=True)).manage(
            _tp1_locked_pos(), _tick(110.0, **_WEAK_AXES))
        assert res.action is not PositionAction.ADD

    def test_gate_off_is_old_mechanical_behavior(self):
        # 게이트 OFF = conviction 무관 신고가·MFE 만으로 발화(byte-identical 구거동).
        res = PositionManager(_params(pyramid_conviction_gated=False)).manage(
            _tp1_locked_pos(), _tick(110.0))
        assert res.action is PositionAction.ADD

    # ── A2 DART 호재 catalyst → conviction ────────────────────────────────────
    def test_catalyst_flips_borderline_conviction_to_add(self):
        # 3축 present·borderline(plain HOLD·score<add_thr)에 호재 severity → catalyst_bias 가 ADD 문턱을 넘김.
        gated = _params(pyramid_conviction_gated=True)
        plain = PositionManager(gated).manage(_tp1_locked_pos(), _tick(110.0, **_BORDERLINE_AXES))
        assert plain.action is not PositionAction.ADD  # 호재 없으면 HOLD(불타기 안 함)
        with_cat = PositionManager(gated).manage(
            _tp1_locked_pos(), _tick(110.0, positive_catalyst_severity=30.0, **_BORDERLINE_AXES))
        assert with_cat.action is PositionAction.ADD and with_cat.reason == "pyramid_add"

    def test_catalyst_prior_knobs_pass_through_to_decider(self):
        # A2 env 노출: w_catalyst=0(ManageParams 경유)이면 기본 0.4 가 만들던 borderline HOLD→ADD 플립이
        # 사라진다 = 3노브가 position_manager 의 ExitForecastParams 구성을 실제로 관통(파라미터 passthrough 핀).
        muted = _params(pyramid_conviction_gated=True, w_catalyst=0.0)
        res = PositionManager(muted).manage(
            _tp1_locked_pos(), _tick(110.0, positive_catalyst_severity=30.0, **_BORDERLINE_AXES))
        assert res.action is not PositionAction.ADD  # 기본(0.4)이면 ADD(위 flip 테스트) — 0 이면 불발

    def test_catalyst_cannot_add_without_two_axes(self):
        # 호재만 강해도 축<2 이면 ADD 불가(min_axes red line — 호재 단독 불타기 금지).
        res = PositionManager(_params(pyramid_conviction_gated=True)).manage(
            _tp1_locked_pos(), _tick(110.0, vwap=105.0, positive_catalyst_severity=30.0))  # 구조 축만(n=1)
        assert res.action is not PositionAction.ADD

    def test_catalyst_never_forces_exit(self):
        # 호재는 EXIT 를 만들지 않는다(≥0 클램프). 강 conviction+호재 = ADD, 절대 EXIT 아님.
        res = PositionManager(_params(pyramid_conviction_gated=True)).manage(
            _tp1_locked_pos(), _tick(110.0, positive_catalyst_severity=30.0, **_ADD_AXES))
        assert res.action in (PositionAction.ADD, PositionAction.HOLD, PositionAction.TRAIL,
                              PositionAction.TIGHTEN_SL)
        assert res.action is not PositionAction.FULL_EXIT

    def test_add_thr_tunable_stricter_blocks_strong(self):
        # add_thr 상향(2.0) = 엄격화 → 강 conviction(score 1.7)도 임계 미달로 차단(shadow-tune 노브).
        res = PositionManager(_params(pyramid_conviction_gated=True,
                                      pyramid_conviction_add_thr=2.0)).manage(
            _tp1_locked_pos(), _tick(110.0, **_ADD_AXES))
        assert res.action is not PositionAction.ADD
        # 기본 임계(1.2)선 같은 축이 발화(대조).
        res2 = PositionManager(_params(pyramid_conviction_gated=True)).manage(
            _tp1_locked_pos(), _tick(110.0, **_ADD_AXES))
        assert res2.action is PositionAction.ADD

    def test_forecast_computed_once_per_manage_tick(self, monkeypatch):
        # M-F1: conviction 게이트 ON + pyramid 도달 시에도 compute_exit_forecast 는 manage() 당 1회만
        # (구 이중 호출 제거·pyramid 가 재계산하지 않고 manage 가 넘긴 lean 재사용).
        import stockbot.position.position_manager as pm

        real = pm.compute_exit_forecast
        calls = {"n": 0}

        def _counting(*a, **k):
            calls["n"] += 1
            return real(*a, **k)

        monkeypatch.setattr(pm, "compute_exit_forecast", _counting)
        res = PositionManager(_params(pyramid_conviction_gated=True)).manage(
            _tp1_locked_pos(), _tick(110.0, **_ADD_AXES))
        assert res.action is PositionAction.ADD  # pyramid 경로에 실제 도달
        assert calls["n"] == 1  # 재호출 0 (구 코드였다면 2)


def test_add_fires_when_all_conditions_met():
    # price 110 > high_water 105(신고가) ∧ MFE=(110-100)/10=1.0R >= arm 1.0 ∧ count 0 < 3.
    res = PositionManager(_params()).manage(_tp1_locked_pos(), _tick(110.0))
    assert res.action is PositionAction.ADD
    assert res.reason == "pyramid_add"
    assert res.add_qty == 50  # floor(qty_initial 100 x 0.5)
    assert res.exit_qty == 0
    assert res.new_qty_open == 60  # deferred: qty 는 집행층이 leg 체결로 증가(이 틱 미변경)
    assert res.new_high_water == 110.0


def test_no_add_when_not_new_high():
    # price 105 == high_water(신고가 아님) -> 조건 ① 실패 -> HOLD.
    res = PositionManager(_params()).manage(_tp1_locked_pos(high_water_price=105.0), _tick(105.0))
    assert res.action is PositionAction.HOLD


def test_no_add_when_mfe_below_arm():
    # price 108 신고가지만 MFE=0.8R < arm 1.0 -> 조건 ② 실패 -> HOLD.
    res = PositionManager(_params()).manage(_tp1_locked_pos(high_water_price=105.0), _tick(108.0))
    assert res.action is PositionAction.HOLD


def test_no_add_when_max_adds_reached():
    # pyramid_count 3 == max 3 -> 조건 ③ 실패 -> HOLD(신고가·MFE 충족이어도). price 115 = 신고가·+1.5R
    # 이지만 TP2(120) 미도달이라 TP2 도 미발화 -> pyramid 만 후보이나 max 소진 -> HOLD.
    pos = _tp1_locked_pos(qty_open=210, qty_added_total=150, pyramid_count=3, last_add_qty=25)
    res = PositionManager(_params(pyramid_max_adds=3)).manage(pos, _tick(115.0))
    assert res.action is PositionAction.HOLD


def test_max_adds_zero_disables_pyramiding():
    res = PositionManager(_params(pyramid_max_adds=0)).manage(_tp1_locked_pos(), _tick(110.0))
    assert res.action is PositionAction.HOLD


def test_add_qty_uses_last_add_qty_after_first():
    # count 1, last_add 50 -> 다음 add = floor(50 x 0.5) = 25.
    pos = _tp1_locked_pos(qty_open=110, qty_added_total=50, pyramid_count=1, last_add_qty=50)
    res = PositionManager(_params()).manage(pos, _tick(112.0))
    assert res.action is PositionAction.ADD
    assert res.add_qty == 25


def test_add_qty_floors_to_at_least_one():
    # 직전 leg 1주 x 0.5 -> floor 0 -> max(1, 0) = 1(sub-1 order 방지).
    pos = _tp1_locked_pos(qty_open=1, qty_initial=1, high_water_price=105.0)
    res = PositionManager(_params()).manage(pos, _tick(110.0))
    assert res.action is PositionAction.ADD
    assert res.add_qty == 1


# --------------------------------------------------------------------------- #
# 1R 고정 수학 검증식 (E3 §2-2)
# --------------------------------------------------------------------------- #

def test_1r_fixed_math_worked_example():
    # 100@100 stop90 (total_1R=1000). RUNNER-free 구간에서 add 50@110 -> avg 103.33, 총리스크 <= 1000.
    # current_stop=90(신규 stop 이 이보다 높으므로 raise 적용). 검증식: new_qty x (new_avg - new_stop) <= 1R.
    pos = _tp1_locked_pos(qty_open=100, current_stop=90.0, high_water_price=105.0)
    res = PositionManager(_params()).manage(pos, _tick(110.0))
    add_qty = res.add_qty
    new_qty = 100 + add_qty
    new_avg = (100.0 * 100 + 110.0 * add_qty) / new_qty
    # E3 §2-2: new_stop = new_avg - total_1R/new_qty (raise-only clamped; current_stop 90 < 이므로 적용).
    expected_stop = new_avg - 1000.0 / new_qty
    assert math.isclose(res.new_stop_loss, expected_stop, rel_tol=1e-9)
    # 검증식: 총주식수 x (신규평단 - New Stop) <= 최초 1R (원화). 여기선 == 1R(정확 도달).
    assert new_qty * (new_avg - res.new_stop_loss) <= 1000.0 + 1e-6
    assert math.isclose(new_qty * (new_avg - res.new_stop_loss), 1000.0, rel_tol=1e-9)


def test_raise_only_preserved_when_current_stop_higher():
    # current_stop 100 이 총-1R 스탑(95.45)보다 높음 -> raise-only 로 100 유지 -> 총리스크 < 1R(더 타이트).
    pos = _tp1_locked_pos(qty_open=60, current_stop=100.0, high_water_price=105.0)
    res = PositionManager(_params()).manage(pos, _tick(110.0))
    assert res.action is PositionAction.ADD
    assert res.new_stop_loss == 100.0  # 절대 안 내려감
    new_qty = 60 + res.add_qty
    new_avg = (100.0 * 60 + 110.0 * res.add_qty) / new_qty
    assert new_qty * (new_avg - res.new_stop_loss) < 1000.0  # raise-only -> 더 안전


def test_pyramid_new_stop_helper_is_raise_only():
    # 순수 helper: candidate = new_avg - total_1R/new_qty = 103 - 6.667 = 96.33.
    # current_stop 90 < candidate -> candidate 채택. current_stop 99 > candidate -> raise_only 로 99 유지.
    assert pyramid_new_stop(103.0, 1000.0, 150, current_stop=90.0) == pytest.approx(103.0 - 1000.0 / 150)
    assert pyramid_new_stop(103.0, 1000.0, 150, current_stop=99.0) == 99.0  # 현 스탑이 더 높음 -> 유지


def test_no_add_when_stop_at_or_above_new_avg():
    # current_stop 이 신규 평단 이상 -> per_share_risk<=0 -> Position 계약 위반 -> no-ADD(honest HOLD).
    # RUNNER-free 격리 위해 TP1_LOCKED, current_stop 을 신규 평단 위로.
    pos = _tp1_locked_pos(qty_open=60, current_stop=109.9, high_water_price=105.0)
    res = PositionManager(_params()).manage(pos, _tick(110.0))
    # add 50@110 -> new_avg ~= 104.5 < current_stop 109.9 -> psr<=0 -> no-ADD.
    assert res.action is PositionAction.HOLD


# --------------------------------------------------------------------------- #
# precedence — stop/giveback/TP/trail 이 pyramid 선점
# --------------------------------------------------------------------------- #

def test_protective_stop_preempts_pyramid():
    res = PositionManager(_params()).manage(_pos(current_stop=99.0), _tick(99.0))
    assert res.action is PositionAction.FULL_EXIT and res.reason == "stop_hit"


def test_trail_preempts_pyramid_in_runner():
    # RUNNER 신고가 틱: trail(6)이 pyramid(6.5) 선점.
    # ⚠️ 전략 미상(strategy_id=None)으로 둔다 — 등록 셋업이면 그 spec 의 manage 오버라이드
    # (예 S04 trail_r=2.0)가 주입 파라미터를 덮어 이 **우선순위 격자** 검증이 사라진다.
    pos = _pos(qty_open=30, current_stop=95.0, high_water_price=105.0, state=PositionState.RUNNER,
               strategy_id=None)
    res = PositionManager(_params()).manage(pos, _tick(110.0))
    assert res.action is PositionAction.TRAIL


def test_tp1_preempts_pyramid():
    # INITIAL_RISK, price == tp1(110) = 신고가 -> TP1(4) 이 pyramid 선점.
    res = PositionManager(_params()).manage(_pos(high_water_price=105.0), _tick(110.0))
    assert res.action is PositionAction.PARTIAL_EXIT and res.reason == "tp1_partial_breakeven_stop"


# --------------------------------------------------------------------------- #
# giveback 상호작용 (ADD 후 high_water 유지·분모 축소 = 보수)
# --------------------------------------------------------------------------- #

def test_giveback_preempts_pyramid_at_same_tick():
    # 신고가 아니고 반납 -> giveback(3.4)이 먼저. (pyramid 는 신고가 필요라 애초 배타.)
    pos = _tp1_locked_pos(qty_open=60, current_stop=90.0, high_water_price=120.0)
    res = PositionManager(_params()).manage(pos, _tick(105.0))
    assert res.action is PositionAction.FULL_EXIT and res.reason == "giveback"


# --------------------------------------------------------------------------- #
# shadow 집행 (ShadowBook.consider_manage)
# --------------------------------------------------------------------------- #

_TS = "2026-06-26T01:00:00+00:00"
_NOW = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
_RUN_ID = "counterfactual-20260626010000-ab12"


def _cand(symbol: str = "005930") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=90000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=72000.0, scenario_stop=70000.0, scenario_target=90000.0,
    )


def _snap(price: float, symbol: str = "005930") -> PriceSnapshot:
    return PriceSnapshot(symbol=symbol, ts_iso=_TS, price=price)


def _book(tmp_path, **kw) -> ShadowBook:
    kw.setdefault("apply_slippage", False)  # 관측가 그대로 = 결정론
    kw.setdefault("manage_params", _params())
    return ShadowBook(tmp_path, run_id=_RUN_ID, **kw)


def _events(tmp_path) -> list[dict]:
    from stockbot.learning.exit_attribution import trade_event_partition_paths
    out: list[dict] = []
    for path in trade_event_partition_paths(tmp_path):
        out += [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    return out


def test_shadow_executes_pyramid_add(tmp_path):
    book = _book(tmp_path)
    # 진입 72000, stop 70000 -> R = 2000. TP1 74000, TP2 76000, tp1_fraction 0.4.
    assert book.consider_entry(_cand(), _snap(72000.0), would_trigger=True, now=_NOW) is True
    # tick 1: 74000 = TP1 -> 부분익절 + breakeven 상향 -> TP1_LOCKED. high_water 74000.
    book.consider_manage(_SYM, _snap(74000.0), now=_NOW)
    pos_tp1 = _shadow_pos(book, _SYM).position
    assert pos_tp1.state is PositionState.TP1_LOCKED
    q0 = pos_tp1.qty_open  # TP1 후 잔량
    pos0 = pos_tp1
    # tick 2: 75000 = 신고가(>74000)·MFE=(75000-72000)/2000=1.5R>=1.0·TP2(76000) 미도달 -> ADD.
    book.consider_manage(_SYM, _snap(75000.0), now=_NOW)
    pos1 = _shadow_pos(book, _SYM).position
    assert pos1.pyramid_count == 1
    assert pos1.qty_added_total == pos1.last_add_qty > 0
    assert pos1.qty_open == q0 + pos1.qty_added_total
    assert pos1.qty_initial == 50  # 원 진입 수량 동결(TP1 부분익절·add 에도 불변)
    assert pos1.total_1r_frozen == 50 * (72000.0 - 70000.0)  # 첫 add 시 원 진입 파생값 동결
    # 총-1R 불변: 신규 qty x (신규평단 - 신규스탑) <= 최초 1R.
    total_1r = pos1.total_1r_krw
    assert pos1.qty_open * (pos1.entry_price - pos1.current_stop) <= total_1r + 1e-6
    assert pos1.current_stop >= pos0.current_stop  # raise-only
    # add leg 이 FILL(불타기 1급 메타 is_pyramid)로 emit — M1 #12t: 구 ad-hoc "pyramid" 키 → "is_pyramid".
    fills = [e for e in _events(tmp_path)
             if e["event_type"] == "FILL" and e.get("payload", {}).get("is_pyramid") is True]
    assert len(fills) == 1
    assert fills[0]["payload"]["pyramid_count"] == 1


def test_shadow_pyramid_gross_cap_blocks_add(tmp_path):
    # gross exposure cap 을 극단으로 낮춰 add notional 이 초과 -> no-ADD(포지션 무변경). equity 기반 게이트는
    # nominal equity 필요 -> sizing_params 주입으로 활성(_entry_risk_gate_blocked). ATR sizer 진입경로를
    # 우회하려 이미-보유 포지션을 직접 book 에 주입하고 add 만 gate 로 차단됨을 격리한다.
    from stockbot.app.runtime.shadow_lifecycle import ShadowPosition
    from stockbot.shared.quant.risk_sizer import SizingParams
    book = ShadowBook(
        tmp_path, run_id=_RUN_ID, apply_slippage=False, manage_params=_params(),
        sizing_params=SizingParams(), max_gross_exposure_pct=0.0001,
    )
    pos = Position(
        run_id=_RUN_ID, symbol=_SYM, entry_price=72000.0, initial_stop=72000.0 - 2000.0,
        per_share_risk=2000.0, qty_initial=30, qty_open=30, current_stop=72000.0,
        high_water_price=74000.0, state=PositionState.TP1_LOCKED, strategy_id="S04_swing_breakout",
    )
    book.positions[make_position_key(_SYM, "S04_swing_breakout")] = ShadowPosition(
        position=pos, trade_id="t1", entry_decision_ts=_TS)
    book.consider_manage(_SYM, _snap(75000.0), now=_NOW)  # ADD 후보이나 gross cap(0.0001%) 초과
    pos1 = _shadow_pos(book, _SYM).position
    assert pos1.pyramid_count == 0  # cap 초과로 add 안 됨
    assert pos1.qty_open == 30


def test_shadow_pyramid_persist_roundtrip(tmp_path):
    book = _book(tmp_path)
    book.consider_entry(_cand(), _snap(72000.0), would_trigger=True, now=_NOW)
    book.consider_manage(_SYM, _snap(74000.0), now=_NOW)  # TP1 -> TP1_LOCKED
    book.consider_manage(_SYM, _snap(75000.0), now=_NOW)  # ADD
    pos1 = _shadow_pos(book, _SYM).position
    assert pos1.pyramid_count == 1
    # 재시작: 같은 log_dir 로 새 ShadowBook -> _restore 가 shadow_book.json 복원.
    book2 = _book(tmp_path)
    restored = _shadow_pos(book2, _SYM).position
    assert restored.pyramid_count == pos1.pyramid_count
    assert restored.qty_added_total == pos1.qty_added_total
    assert restored.last_add_qty == pos1.last_add_qty
    assert restored.total_1r_frozen == pos1.total_1r_frozen
    assert restored.qty_open == pos1.qty_open
    assert restored.entry_price == pos1.entry_price
    assert restored.current_stop == pos1.current_stop


def test_deserialize_old_book_without_pyramid_fields_graceful(tmp_path):
    # 구 파일(피라미딩 키 부재) -> 0/None 폴백 = 비피라미딩 포지션과 동일.
    d = {
        "run_id": _RUN, "symbol": _SYM, "entry_price": 100.0, "initial_stop": 90.0,
        "per_share_risk": 10.0, "qty_initial": 100, "qty_open": 100, "current_stop": 90.0,
        "high_water_price": 100.0, "state": "initial_risk", "strategy_id": "S04_swing_breakout",
    }
    pos = ShadowBook._deserialize_position(d)
    assert pos.qty_added_total == 0 and pos.pyramid_count == 0 and pos.last_add_qty == 0
    assert pos.total_1r_frozen is None


# --------------------------------------------------------------------------- #
# D-2: LLM 해석 불타기 veto (현행 manage 계약)
# --------------------------------------------------------------------------- #

class TestInterpretationAddVeto:
    def _add_ready(self):
        # 기존 통과 픽스처 재사용(_tp1_locked_pos + 110 신고가 + 강 conviction 축) = ADD 나와야 정상.
        return _tp1_locked_pos(), _tick(110.0, **_ADD_AXES)

    def test_caution_vetoes_add_only(self):
        pos, ctx = self._add_ready()
        import dataclasses
        ctx_veto = dataclasses.replace(ctx, interpretation_add_caution=True)
        pm = PositionManager(_params())
        base = pm.manage(pos, ctx)
        assert base.action is PositionAction.ADD  # 전제: veto 없으면 ADD
        vetoed = pm.manage(pos, ctx_veto)
        assert vetoed.action is not PositionAction.ADD  # veto = ADD 만 보류
        # 청산/스탑 경로 무접촉: 스탑 히트는 veto 무관 FULL_EXIT.
        stop_hit = pm.manage(pos, dataclasses.replace(
            _tick(89.0), interpretation_add_caution=True))
        assert stop_hit.action is PositionAction.FULL_EXIT

    def test_veto_disabled_restores_add(self):
        pos, ctx = self._add_ready()
        import dataclasses
        ctx_veto = dataclasses.replace(ctx, interpretation_add_caution=True)
        pm = PositionManager(_params(interpretation_add_veto_enabled=False))
        assert pm.manage(pos, ctx_veto).action is PositionAction.ADD

    def test_default_false_byte_identical(self):
        pos, ctx = self._add_ready()
        assert ctx.interpretation_add_caution is False  # 기본 = veto 없음
        assert PositionManager(_params()).manage(pos, ctx).action is PositionAction.ADD

    def test_params_bool_fail_loud(self):
        with pytest.raises(ValueError, match="interpretation_add_veto_enabled"):
            ManageParams(interpretation_add_veto_enabled=1)
