"""S3-a — 단일 최종배수 함수(STR-14) · 보유 상한(STR-16) · 피라미딩 leg 회수(STR-4 shadow).

`STRATEGY.md` §5-3(곱수 체인)·§7-1(보유 상한·피라미딩 arm 시 leg 회수) 의 코드 계약을 잠근다.
"""
from __future__ import annotations

import re
from datetime import UTC, datetime
from pathlib import Path
from types import SimpleNamespace

import pytest

from stockbot.app.runtime.shadow_lifecycle import DEFAULT_SHADOW_RISK_BUDGET_KRW, ShadowBook
from stockbot.position.models import (
    ManageContext,
    ManageParams,
    Position,
    PositionAction,
    PositionError,
    PositionState,
)
from stockbot.position.position_manager import PositionManager
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.quant.risk_sizer import (
    SizeMultInputs,
    SizeMultParams,
    final_size_multiplier,
    load_size_mult_params,
    plan_rr_ratio,
)
from stockbot.strategies.strategy_spec import resolve_strategy_id

_REPO_ROOT = Path(__file__).resolve().parents[2]
_RUNTIME = _REPO_ROOT / "stockbot"


# ======================================================================================
# STR-14 — 최종배수 단일 경로 잠금
# ======================================================================================
def test_sizing_multiplier_chain_lives_only_in_risk_sizer():
    """곱수 체인의 구현은 ``shared/quant/risk_sizer.py`` 한 파일에만 있다.

    드리프트 형상: 누군가 또 다른 모듈에서 ``grade x vol x regime`` 을 곱하면 진입 경로별 사이즈가
    갈린다(codex 계획 감사 S0). 기계 강제 = 체인의 특징 토큰(``regime_mult``/``overheat_mult`` 곱셈)
    이 다른 **런타임** 모듈에 없음을 검사. 구 구현(``entry/conviction.py`` 의 ContextMult 체인)은
    STR-3 정리에서 **삭제**됐다(아래 테스트가 부재를 박제).
    """
    owner = _RUNTIME / "shared/quant/risk_sizer.py"
    offenders: dict[str, list[str]] = {}
    for py in _RUNTIME.rglob("*.py"):
        if py == owner:
            continue
        hits = [
            line.strip()
            for line in py.read_text(encoding="utf-8").splitlines()
            # 곱수 체인의 곱셈 = regime_mult 또는 overheat_mult 가 `*` 로 다른 배수와 곱해지는 식.
            if re.search(r"(regime_mult|overheat_mult)\s*\*", line)
            or re.search(r"\*\s*(regime_mult|overheat_mult)", line)
        ]
        if hits:
            offenders[str(py.relative_to(_REPO_ROOT))] = hits
    assert not offenders, (
        "사이징 곱수 곱셈은 shared/quant/risk_sizer.final_size_multiplier 한 곳만(STR-14): "
        f"{offenders}"
    )


def test_legacy_context_multiplier_chain_is_deleted():
    """구 체인(``entry.conviction`` 의 ContextMultParams/ContextMultipliers/context_multipliers)은
    저장소 전역에서 삭제됐다 — 사이징 곱수 구현이 두 벌로 갈릴 자리 자체를 없앤다(STR-3/STR-14)."""
    import stockbot.entry.conviction as conviction

    for name in ("ContextMultParams", "ContextMultipliers", "context_multipliers",
                 "load_context_mult_params"):
        assert not hasattr(conviction, name), f"구 곱수 체인 잔존: {name}"
    leftovers: list[str] = []
    for py in _RUNTIME.rglob("*.py"):
        if "context_multipliers(" in py.read_text(encoding="utf-8"):
            leftovers.append(str(py.relative_to(_REPO_ROOT)))
    assert leftovers == [], f"context_multipliers 참조가 남았다: {leftovers}"


def test_final_size_multiplier_absent_axes_are_neutral():
    """부재 = 1.0(honest-absent). 부재를 벌점으로 날조하지 않는다."""
    mult, bd = final_size_multiplier(SizeMultInputs())
    assert mult == 1.0
    assert bd["rr_mult"] == bd["market_band_mult"] == bd["drawdown_mult"] == 1.0
    assert bd["streak_mult"] == bd["regime_mult"] == bd["overheat_mult"] == 1.0


def test_grade_axis_absent_is_neutral_but_corrupt_is_clamped_low():
    """부재(None) = 1.0 중립 · **불량**(NaN/0/음수) = 체인 하한 + 경고.

    구 코드는 둘을 같은 1.0 으로 강등해, 깨진 conviction 이 정상 B 등급과 구별 불가한 크기로
    발주됐다(원칙 D — 손상을 정상으로 강등 금지).
    """
    assert final_size_multiplier(SizeMultInputs(grade_mult=None))[1]["grade_mult"] == 1.0
    lo = SizeMultParams().chain_clamp_lo
    for bad in (float("nan"), 0.0, -1.0, float("inf")):
        mult, bd = final_size_multiplier(SizeMultInputs(grade_mult=bad))
        assert bd["grade_mult"] == lo, bad
        assert mult == lo, bad


def test_grade_axis_invalid_is_logged_not_silent(caplog):
    import logging

    with caplog.at_level(logging.WARNING):
        final_size_multiplier(SizeMultInputs(grade_mult=float("nan")))
    assert "size_mult_grade_invalid" in [r.getMessage() for r in caplog.records]


def test_final_size_multiplier_document_four_new_axes():
    """`STRATEGY.md` 가 선언만 하고 코드에 없던 4곱수(rr·market_band·dd·streak)가 실제로 곱해진다."""
    # §5-1 RR: [1.5, 3.0) = 0.5x · >= 3.0 = 중립.
    assert final_size_multiplier(SizeMultInputs(rr_ratio=2.0))[1]["rr_mult"] == 0.5
    assert final_size_multiplier(SizeMultInputs(rr_ratio=3.0))[1]["rr_mult"] == 1.0
    # < 1.5 는 RiskEngine 절대 floor 소관 — 여기서 이중 처벌하지 않는다.
    assert final_size_multiplier(SizeMultInputs(rr_ratio=1.2))[1]["rr_mult"] == 1.0
    # §1 KR:US 배분 밴드: 이탈(False)만 감쇠, 미상(None)은 중립.
    assert final_size_multiplier(SizeMultInputs(market_band_ok=False))[1]["market_band_mult"] == 0.5
    assert final_size_multiplier(SizeMultInputs(market_band_ok=True))[1]["market_band_mult"] == 1.0
    # §8 누적 DD 8% 초과 → 0.5x(차단 아님).
    # 경계는 ``portfolio_gates.cumulative_drawdown_breached``(``>=``)와 같다 — 정확히 8.00% 에서
    # 경고·회고 의제는 나는데 크기만 1.0× 로 남으면 §8 이 한 숫자로 말하는 규칙이 두 숫자가 된다.
    assert final_size_multiplier(SizeMultInputs(cumulative_drawdown_pct=8.0))[1]["drawdown_mult"] == 0.5
    assert final_size_multiplier(SizeMultInputs(cumulative_drawdown_pct=7.99))[1]["drawdown_mult"] == 1.0
    assert final_size_multiplier(SizeMultInputs(cumulative_drawdown_pct=8.1))[1]["drawdown_mult"] == 0.5
    # §8 5연패 → 0.5x.
    assert final_size_multiplier(SizeMultInputs(loss_streak=4))[1]["streak_mult"] == 1.0
    assert final_size_multiplier(SizeMultInputs(loss_streak=5))[1]["streak_mult"] == 0.5


def test_final_size_multiplier_regime_and_vol_axes():
    """STR-3 이관(구 ``entry.conviction.context_multipliers`` 테스트): 레짐·vol-targeting 축.

    레짐은 **이 함수 한 곳**에서만 곱해진다(등급 축과 이중계상 금지). BREAKOUT: bear 0.6 /
    sideways 0.8 / bull 1.0. 비-BREAKOUT: bear 0.8 / sideways 0.9. archetype 미상 = 1.0(정직 중립).
    """
    def _regime(archetype, state):
        return final_size_multiplier(
            SizeMultInputs(archetype=archetype, regime_state=state)
        )[1]["regime_mult"]

    assert _regime("BREAKOUT", "bear") == 0.6
    assert _regime("BREAKOUT", "sideways") == 0.8
    assert _regime("BREAKOUT", "bull") == 1.0
    assert _regime("PULLBACK", "bear") == 0.8
    assert _regime("PULLBACK", "sideways") == 0.9
    assert _regime(None, "bear") == 1.0          # 미등록 playbook = 감쇠 날조 금지

    def _vol(pct):
        return final_size_multiplier(
            SizeMultInputs(realized_vol_annual_pct=pct)
        )[1]["vol_mult"]

    assert _vol(24.0) == 0.5   # target 12 / realized 24 = 0.5(하한 클램프)
    assert _vol(6.0) == 1.5    # 2.0 → 상한 1.5
    assert _vol(None) == 1.0


def test_final_size_multiplier_overheat_axis():
    """STR-3 이관: RSI 과열 감쇠(<=start 1.0 · >=full floor · 사이 선형)."""
    def _oh(rsi):
        return final_size_multiplier(SizeMultInputs(rsi_14=rsi))[1]["overheat_mult"]

    assert _oh(None) == 1.0                    # 부재 = 중립
    assert _oh(65.0) == 1.0                    # start(70) 미만 = 중립
    assert _oh(70.0) == 1.0                    # 경계 = 중립
    assert _oh(85.0) == pytest.approx(0.6)     # full = floor
    assert _oh(95.0) == pytest.approx(0.6)     # full 초과 = floor(클램프)
    assert _oh(77.5) == pytest.approx(0.8)     # 중앙 = 1.0 - 0.5*(1-0.6)
    # 과열은 최종배수에 접힌다: A급 1.5 x overheat 0.6 = 0.9.
    mult, _bd = final_size_multiplier(SizeMultInputs(grade_mult=1.5, rsi_14=85.0))
    assert mult == pytest.approx(0.9)


def test_size_mult_params_soft_only_floors_are_enforced():
    """STR-3 이관: 레짐 감쇠 하한 0.5(하드 게이트化 금지) · 과열 floor (0,1] 검증."""
    with pytest.raises(ValueError):
        SizeMultParams(regime_mult_bear_breakout=0.3)
    with pytest.raises(ValueError):
        SizeMultParams(regime_mult_sideways_breakout=0.3)
    with pytest.raises(ValueError):
        SizeMultParams(rsi_overheat_start=85.0, rsi_overheat_full=70.0)
    with pytest.raises(ValueError):
        SizeMultParams(overheat_mult_floor=0.0)
    with pytest.raises(ValueError):
        SizeMultParams(overheat_mult_floor=1.5)


def test_final_size_multiplier_clamp_is_unchanged():
    """체인 clamp [0.25, 2.0] 현행 유지 — 곱수는 0 이 될 수 없다(하드 차단은 A계열 게이트만)."""
    low, bd_low = final_size_multiplier(
        SizeMultInputs(
            grade_mult=0.5, archetype="BREAKOUT", regime_state="bear", rsi_14=90.0,
            rr_ratio=2.0, market_band_ok=False, cumulative_drawdown_pct=20.0, loss_streak=9,
        )
    )
    assert low == 0.25 and bd_low["raw_multiplier"] < 0.25
    high, bd_high = final_size_multiplier(
        SizeMultInputs(grade_mult=1.5, realized_vol_annual_pct=6.0)  # vol_mult clamp 1.5 → 2.25
    )
    assert high == 2.0 and bd_high["raw_multiplier"] == pytest.approx(2.25)


def test_regime_damping_needs_a_known_archetype():
    """archetype 미상(미등록 playbook) = 감쇠 없음(감쇠 날조 금지 · 구 spec-None 거동 보존)."""
    assert final_size_multiplier(
        SizeMultInputs(archetype=None, regime_state="bear")
    )[1]["regime_mult"] == 1.0
    assert final_size_multiplier(
        SizeMultInputs(archetype="PULLBACK", regime_state="bear")
    )[1]["regime_mult"] == 0.8


def test_plan_rr_ratio_refuses_to_fabricate():
    assert plan_rr_ratio(100.0, 90.0, 130.0) == pytest.approx(3.0)
    assert plan_rr_ratio(None, 90.0, 130.0) is None      # 좌표 결손
    assert plan_rr_ratio(100.0, 100.0, 130.0) is None    # 리스크 0
    assert plan_rr_ratio(100.0, 90.0, 95.0) is None      # 목표가 진입 아래


def test_load_size_mult_params_reads_the_legacy_env_keys_plus_four_new():
    class _S:
        def __init__(self, d):
            self._d = d

        def get_float(self, key, default):
            return float(self._d.get(key, default))

        def get_int(self, key, default):
            return int(self._d.get(key, default))

    p = load_size_mult_params(_S({
        "VOL_TARGET_ANNUAL_PCT": 10.0,       # 구 키(운영 env 무변경)
        "REGIME_MULT_BEAR_OTHER": 0.7,
        "RR_SIZE_MULT": 0.4,
        "MARKET_BAND_SIZE_MULT": 0.6,
        "DRAWDOWN_SIZE_MULT_TRIGGER_PCT": 5.0,
        "LOSS_STREAK_SIZE_MULT_TRIGGER": 3,
    }))
    assert p.vol_target_annual_pct == 10.0 and p.regime_mult_bear_other == 0.7
    assert p.rr_mult_band == 0.4 and p.market_band_mult == 0.6
    assert p.drawdown_trigger_pct == 5.0 and p.loss_streak_trigger == 3


def test_soft_multiplier_bounds_are_boot_fail_loud():
    with pytest.raises(ValueError, match="rr_mult_band"):
        SizeMultParams(rr_mult_band=1.5)       # > 1 = 벌점이 증액(모순)
    with pytest.raises(ValueError, match="market_band_mult"):
        SizeMultParams(market_band_mult=0.0)   # 0 = 하드 차단(A계열 소관)
    with pytest.raises(ValueError, match="loss_streak_trigger"):
        SizeMultParams(loss_streak_trigger=0)


# ======================================================================================
# STR-16 — SWING 60거래일 보유 상한 hard exit
# ======================================================================================
def _pos(**kw) -> Position:
    base = {
        "run_id": "r", "symbol": "005930", "entry_price": 100.0, "initial_stop": 90.0,
        "per_share_risk": 10.0, "qty_initial": 10, "qty_open": 10, "current_stop": 90.0,
        "high_water_price": 100.0, "state": PositionState.INITIAL_RISK,
        "strategy_id": "S04_swing_breakout", "style_at_entry": "SWING",
        "entry_trading_date": "2026-06-01",
    }
    base.update(kw)
    return Position(**base)


@pytest.mark.parametrize(
    ("held", "action", "reason"),
    [
        (59, PositionAction.HOLD, "hold"),                       # 상한 前 = 보유 유지
        (60, PositionAction.FULL_EXIT, "holding_limit"),          # 상한 도달 = 전량 청산
        (None, PositionAction.HOLD, "hold"),                      # 미상 = 미발화(honest-absent)
    ],
)
def test_swing_holding_limit_fires_only_at_the_trading_day_cap(held, action, reason):
    result = PositionManager(ManageParams()).manage(
        _pos(), ManageContext(last_price=101.0, trading_days_held=held)
    )
    assert (result.action, result.reason) == (action, reason)


def test_accumulate_horizon_is_not_cut_by_the_swing_holding_limit():
    """ACCUMULATE(모아가기)의 상한은 §7-2 의 12개월 강제 재심사다 — 60거래일로 잘라선 안 된다."""
    result = PositionManager(ManageParams()).manage(
        _pos(style_at_entry="ACCUMULATE"), ManageContext(last_price=101.0, trading_days_held=400)
    )
    assert result.action is PositionAction.HOLD


def test_holding_limit_zero_disables_the_branch():
    """0 = 기능 off."""
    result = PositionManager(ManageParams(holding_limit_trading_days=0)).manage(
        _pos(strategy_id=None), ManageContext(last_price=101.0, trading_days_held=999)
    )
    assert result.action is PositionAction.HOLD


def test_strategy_spec_overrides_only_the_fields_it_declares():
    """선언 축: spec 이 **선언한** 필드만 주입값을 이긴다. 미선언 필드는 주입값(env 조립)이 산다.

    구 형상은 ``spec.manage`` 가 ManageParams 인스턴스여서 소비부가 기본값 대조로 선언 여부를
    추론했다 — ①기본값과 같은 값을 명시 선언한 전략은 env 가 조용히 이겼고(S04 ``tp1_r=1.0``)
    ②그 전에는 spec 을 통째로 반환해 미선언 env 노브가 전부 침묵 무효였다.
    """
    pm = PositionManager(ManageParams(tp1_r=1.5, holding_limit_trading_days=0))
    resolved = pm._params_for(_pos())          # strategy_id = S04_swing_breakout
    # S04 가 선언한 tp1_r=1.0 은 기본값과 같지만 **선언**이므로 env 주입(1.5)을 이긴다.
    assert "tp1_r" in resolve_strategy_id("S04_swing_breakout").manage
    assert resolved.tp1_r == 1.0
    # S04 는 holding_limit_trading_days 를 선언하지 않는다 → env 주입(0)이 그대로 산다.
    assert "holding_limit_trading_days" not in resolve_strategy_id("S04_swing_breakout").manage
    assert resolved.holding_limit_trading_days == 0
    assert pm.manage(
        _pos(), ManageContext(last_price=101.0, trading_days_held=999)
    ).action is PositionAction.HOLD


def test_holding_limit_has_its_own_exit_reason_not_time_stop():
    """보유 상한은 time-stop 과 **다른 코호트 축**이다(``position/time_stop.py`` 선언과 정합).

    time-stop = "한 번도 안 움직였다"(정체 ∧ MFE 미달 조건부) · 보유 상한 = "SWING 지평이 만료됐다"
    (무조건 달력 상한). 한 어휘로 접으면 둘의 net-R 을 나눠 볼 수 없다.
    """
    from stockbot.execution.us_shadow_book import _MANAGE_FULL_EXIT_REASONS
    from stockbot.learning.exit_attribution.exit_reason_map import map_exit_reason
    from stockbot.shared.contracts.trade_journal import ExitReason, ExitTier

    cls = map_exit_reason("holding_limit", 90.0, 90.0)
    assert (cls.exit_reason, cls.exit_tier) == (ExitReason.HOLDING_LIMIT, ExitTier.FINAL)
    assert map_exit_reason("time_stop", 90.0, 90.0).exit_reason is ExitReason.TIME_STOP
    # US 집행 어댑터도 같은 어휘(레인별 사유 분기 금지).
    assert _MANAGE_FULL_EXIT_REASONS["holding_limit"][0] is ExitReason.HOLDING_LIMIT


def test_protective_stop_still_preempts_the_holding_limit():
    """보유 상한은 P0 청산안전(스톱) 아래다 — 같은 틱에 둘 다 성립하면 스톱 사유로 귀속한다."""
    result = PositionManager(ManageParams()).manage(
        _pos(), ManageContext(last_price=89.0, trading_days_held=120)
    )
    assert (result.action, result.reason) == (PositionAction.FULL_EXIT, "stop_hit")


def test_holding_limit_rejection_is_recorded_when_not_reached():
    """미선택 분기도 원장에 남는다(무성 보류 금지)."""
    result = PositionManager(ManageParams()).manage(
        _pos(), ManageContext(last_price=101.0, trading_days_held=10)
    )
    keys = {a.decision_key: a for a in result.reviewed_alternatives}
    assert keys["holding_limit"].rejection_reason == "holding_limit_not_reached"
    assert keys["holding_limit"].facts["trading_days_held"] == 10


def test_holding_limit_calendar_unknown_is_recorded_and_warned_once(caplog):
    """캘린더 미상 = 미발화지만 **무성 skip 은 아니다** — 원장 reject + 상태 변화 시 1회 warning.

    구 거동은 ``trading_days_held is None`` 이면 분기 조건에서 조용히 빠져, 이 상한이 영원히 안
    도는 상태(진입 거래일 미스탬프·XKRX 부재)를 원장에서 읽을 방법이 없었다.
    """
    import logging

    pm = PositionManager(ManageParams())
    with caplog.at_level(logging.WARNING):
        result = pm.manage(_pos(), ManageContext(last_price=101.0, trading_days_held=None))
    keys = {a.decision_key: a for a in result.reviewed_alternatives}
    assert keys["holding_limit"].rejection_reason == "holding_limit_calendar_unknown"
    assert keys["holding_limit"].facts["trading_days_held"] is None
    assert keys["holding_limit"].facts["entry_trading_date"] == "2026-06-01"
    warns = [r.getMessage() for r in caplog.records]
    assert warns.count("holding_limit_calendar_unknown") == 1
    # 같은 포지션 반복 틱은 도배하지 않는다.
    caplog.clear()
    with caplog.at_level(logging.WARNING):
        pm.manage(_pos(), ManageContext(last_price=101.0, trading_days_held=None))
    assert "holding_limit_calendar_unknown" not in [r.getMessage() for r in caplog.records]
    # 미상이 풀리면 상태도 풀린다(다음 미상에서 다시 1회 경고).
    pm.manage(_pos(), ManageContext(last_price=101.0, trading_days_held=10))
    with caplog.at_level(logging.WARNING):
        pm.manage(_pos(), ManageContext(last_price=101.0, trading_days_held=None))
    assert "holding_limit_calendar_unknown" in [r.getMessage() for r in caplog.records]


def test_entry_trading_date_survives_position_round_trip(tmp_path):
    from stockbot.position.position_store import RuntimeState, RuntimeStateStore

    store = RuntimeStateStore(tmp_path)
    store.save(RuntimeState(
        positions={"005930|S04_swing_breakout": _pos()}, declared_external=frozenset()
    ))
    restored = next(iter(store.load().positions.values()))
    assert restored.entry_trading_date == "2026-06-01"


def test_trading_days_held_resolver_is_honest_about_unknowns():
    from stockbot.position.time_stop import resolve_trading_days_held

    assert resolve_trading_days_held("2026-09-01", "2026-09-15") == 10  # XKRX 거래일
    assert resolve_trading_days_held(None, "2026-09-15") is None        # 진입 거래일 미스탬프
    assert resolve_trading_days_held("2026-09-01", None) is None        # 오늘 거래일 미상
    assert resolve_trading_days_held("2026-09-15", "2026-09-01") is None  # 시계 역행 = 결함


# ======================================================================================
# STR-4 — 피라미딩 커밋 前 미체결 사다리 leg 전량 회수 (shadow)
# ======================================================================================
_NOW = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)


def _shadow_candidate() -> CandidateItem:
    return CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=(), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=72000.0, scenario_stop=70000.0, scenario_target=80000.0,
    )


def _shadow_snapshot(price: float = 72000.0) -> PriceSnapshot:
    return PriceSnapshot(symbol="005930", ts_iso=_NOW.isoformat(), price=price)


def test_shadow_pyramid_add_reaps_unfilled_ladder_legs_first(tmp_path):
    """피라미딩이 커밋되는 순간 그 포지션의 미체결 사다리 leg·resting limit 은 0이어야 한다.

    근거(`STRATEGY.md` §7-1): 하단 rung 잔여 리스크와 상단 추가 리스크가 동시에 커밋되면 계획 총
    리스크가 1R 을 넘는다 — 계획 리스크는 포지션당 단일 원장으로 예약한다.
    """
    book = ShadowBook(tmp_path, run_id="counterfactual-20260626010000-ab12",
                      risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW)
    assert book.consider_entry(_shadow_candidate(), _shadow_snapshot(), would_trigger=True, now=_NOW)
    key = next(iter(book.positions))
    # 미체결 사다리 leg(plans) + resting limit(pending_limits) 이 동시에 살아 있는 상태를 만든다.
    book.plans[key] = SimpleNamespace(plan=SimpleNamespace(pending_legs=lambda: ()))
    book.pending_limits[key] = SimpleNamespace(limit_price=70000.0, qty=1)

    book._apply_pyramid_add(key, 1, price=73000.0, now=_NOW)

    assert key not in book.plans, "피라미딩 커밋 후 미체결 사다리 leg 가 남았다(총 리스크 > 1R)"
    assert key not in book.pending_limits, "피라미딩 커밋 후 resting limit 이 남았다"
    assert book.positions[key].position.pyramid_count == 1  # add 는 실제로 적용됐다


def test_shadow_pyramid_add_rejected_by_gate_does_not_reap_the_plan(tmp_path):
    """게이트에 막힌 add 는 계획을 취소하지 않는다(무근거 계획 파괴 금지)."""
    book = ShadowBook(tmp_path, run_id="counterfactual-20260626010000-ab12",
                      risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW)
    assert book.consider_entry(_shadow_candidate(), _shadow_snapshot(), would_trigger=True, now=_NOW)
    key = next(iter(book.positions))
    book.plans[key] = SimpleNamespace(plan=SimpleNamespace(pending_legs=lambda: ()))
    # 평단이 현 스톱 아래로 내려가는 add = Position 계약(psr > 0) 위반 → skip. 회수도 일어나지 않는다.
    book._apply_pyramid_add(key, 50, price=1.0, now=_NOW)
    assert key in book.plans
    assert book.positions[key].position.pyramid_count == 0


def test_shadow_pyramid_commit_failure_leaves_no_ghost_fill_and_keeps_the_plan(tmp_path, monkeypatch):
    """포지션 커밋(replace)이 실패하면 FILL 도 없고 계획 회수도 없다(원자성).

    구 순서(회수 → FILL emit → replace)에서는 replace 가 PositionError 를 내면 원장에 유령 FILL 이
    박히고 사다리 계획은 사라진 채 포지션만 옛 상태로 남았다 — 코호트 R 분모가 실체 없는 수량을
    본다.
    """
    from stockbot.app.runtime import shadow_lifecycle as _sl

    book = ShadowBook(tmp_path, run_id="counterfactual-20260626010000-ab12",
                      risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW)
    assert book.consider_entry(_shadow_candidate(), _shadow_snapshot(), would_trigger=True, now=_NOW)
    key = next(iter(book.positions))
    plan = SimpleNamespace(plan=SimpleNamespace(pending_legs=lambda: ()))
    limit = SimpleNamespace(limit_price=70000.0, qty=1)
    book.plans[key] = plan
    book.pending_limits[key] = limit
    before = book.positions[key].position

    emitted: list[object] = []
    monkeypatch.setattr(book, "_emit", emitted.append)

    def _boom(*_a, **_k):
        raise PositionError("contract violation")

    monkeypatch.setattr(_sl, "replace", _boom)
    book._apply_pyramid_add(key, 1, price=73000.0, now=_NOW)

    assert emitted == []                       # 유령 FILL/STOP_MOVED 없음
    assert book.plans[key] is plan              # 계획 보존
    assert book.pending_limits[key] is limit
    assert book.positions[key].position is before  # 포지션 무변


# ======================================================================================
# 적응형 관리 입력 — 관리 틱이 ManageContext 축을 실제로 채우는가 (대표님 강조)
# ======================================================================================
#: R6 §4-4 "ManageContext 14축 생산자" 표의 caller-computed 축 전수.
#: 이 집합이 줄어들면(= 어떤 축이 None 으로 굳으면) 관리 판정이 "시장 상황·공시 변화"를 못 본다.
_CALLER_COMPUTED_AXES = (
    "rvol", "rsi", "regime_state", "vwap", "day_high", "day_low",
    "pattern_snapshot", "live_swing_low", "positive_catalyst_severity", "sector_strength",
    "news_velocity_surge", "news_catalyst_age_sec",
    "interpretation_catalyst_severity", "interpretation_add_caution",
    "bars_held", "trading_days_held", "anticipatory_below_streak",
)


def _pattern_snapshot():
    """일봉 패턴 축의 최소 실형상(패턴 0건 = 재시나리오 inert · 축은 '주입됨'으로 관측된다)."""
    from stockbot.position.pattern_reeval import PatternReevalSnapshot

    return PatternReevalSnapshot(
        hits=(), primary=None, bearish_risk=False, primary_support=None,
        primary_resistance=None, primary_target=None,
        n_bullish_evaluated=0, n_bullish_alive=0,
    )


def test_manage_tick_forwards_every_caller_computed_axis(tmp_path, monkeypatch):
    """관리 틱이 받은 전 축이 ``ManageContext`` 에 실제로 실린다(None 으로 굳는 축 0).

    결정면을 넓히는 축(rvol·rsi·vwap·day_high/low·레짐·패턴·스윙저·촉매·섹터·공시·해석)이
    decider 까지 배선돼야 "시장 상황이나 공시가 수집되면서 변화를 준다"가 성립한다. 배선이 끊기면
    decider 는 정직하게 미발화하므로(None-계약) **조용히** 둔감해진다 — 그래서 기계로 잠근다.
    """
    captured: dict[str, ManageContext] = {}
    real_manage = PositionManager.manage

    def _spy(self, position, ctx):
        captured["ctx"] = ctx
        return real_manage(self, position, ctx)

    monkeypatch.setattr(PositionManager, "manage", _spy)

    book = ShadowBook(tmp_path, run_id="counterfactual-20260626010000-ab12",
                      risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW)
    assert book.consider_entry(_shadow_candidate(), _shadow_snapshot(), would_trigger=True, now=_NOW)
    key = next(iter(book.positions))
    snap = PriceSnapshot(
        symbol="005930", ts_iso=_NOW.isoformat(), price=72500.0,
        vwap=72100.0, day_high=72800.0, day_low=71500.0,
    )
    book.consider_manage_key(
        key, snap, now=_NOW,
        rvol=2.4, rsi=61.0, regime_state="bull",
        pattern_snapshot=_pattern_snapshot(), live_swing_low=71400.0,
        positive_catalyst_severity=20.0, sector_strength=0.6,
        news_velocity_surge=True, news_catalyst_age_sec=1800.0,
        interpretation_catalyst_severity=0.4, interpretation_add_caution=True,
    )
    ctx = captured["ctx"]
    # bars_held 는 이 틱 관측으로 0(진입일), trading_days_held 는 진입 거래일 스탬프 기준 0.
    inert = [
        axis for axis in _CALLER_COMPUTED_AXES
        if axis not in ("anticipatory_below_streak",) and getattr(ctx, axis) is None
    ]
    assert inert == [], f"관리 틱에서 None 으로 들어간 축: {inert}"
    assert ctx.rvol == 2.4 and ctx.rsi == 61.0 and ctx.regime_state == "bull"
    assert ctx.vwap == 72100.0 and ctx.day_high == 72800.0 and ctx.day_low == 71500.0
    assert ctx.live_swing_low == 71400.0 and ctx.sector_strength == 0.6
    assert ctx.positive_catalyst_severity == 20.0 and ctx.news_velocity_surge is True
    assert ctx.interpretation_catalyst_severity == 0.4 and ctx.interpretation_add_caution is True
    assert ctx.bars_held == 0 and ctx.trading_days_held == 0


def test_entry_trading_date_is_stamped_by_the_shadow_open(tmp_path):
    """STR-16 기준점: 반사실 진입도 진입 거래일을 각인한다(재기동 후 보유 지평 유지)."""
    book = ShadowBook(tmp_path, run_id="counterfactual-20260626010000-ab12",
                      risk_budget_krw=DEFAULT_SHADOW_RISK_BUDGET_KRW)
    assert book.consider_entry(_shadow_candidate(), _shadow_snapshot(), would_trigger=True, now=_NOW)
    pos = next(iter(book.positions.values())).position
    assert pos.entry_trading_date == "2026-06-26"  # _NOW = 2026-06-26 10:00 KST
