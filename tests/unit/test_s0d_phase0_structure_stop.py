"""S0D Phase0 — 손절 구조화 즉효 수리 회귀 가드 (P0-1~P0-4).

설계 SSOT = flow/13_strategies/S0D_dynamic_plan/plan/02_dynamic_trading_program.md §1.
감사 S1: initial stop = tier-ATR(22~44% 과대) → R 임계 미도달. Phase0 수리 =
  P0-1 전 전략 stop_source 배선 · P0-2 buffer SSOT 통일(STOP_BUFFER_ATR) ·
  P0-3 min-floor(STOP_MIN_ATR) · P0-4 손절폭 상한 skip(MAX_STOP_PCT_SWING·shared 판정식).
"""
from __future__ import annotations

import pytest

from stockbot.risk.portfolio_gates import stop_width_breached
from stockbot.scenario.trade_plan import (
    _K_STOP_ATR,
    _K_STOP_MIN_ATR,
    build_trade_plan,
)
from stockbot.shared.contracts.candidate_schema import KeyLevels
from stockbot.shared.quant.risk_sizer import (
    DEFAULT_STOP_BUFFER_ATR,
    DEFAULT_STOP_MIN_ATR,
    RiskSizer,
    SizingParams,
)
from stockbot.strategies.strategy_spec import (
    STRATEGY_REGISTRY,
    resolve_stop_source_level,
    resolve_strategy,
)

# ═══════════════════════════════════════════════════ P0-1 전 전략 stop_source 배선
# 분기표: 각 전략 → 지정 무효화 레벨 필드(breakout=resistance·pullback=support_zone_lo/support).
# STR-3(2026-09-15): 단타 4행(S01/S02/S03d/S05)은 그 셋업과 함께 삭제됐다.
_EXPECTED_STOP_SOURCE = {
    "S03s_pullback_swing": "support_zone_lo",
    "S04_swing_breakout": "resistance",
    "S06_trend_follow": "support",
    "S07_gap_fill": "support",
    "S08_event_continuation": "resistance",
    "S09_crr_dip_buy": "support_zone_lo",
    "S10_wyckoff_spring": "support_zone_lo",
}


@pytest.mark.parametrize("strategy_id,expected", sorted(_EXPECTED_STOP_SOURCE.items()))
def test_p0_1_every_strategy_has_stop_source(strategy_id, expected):
    """생존 7전략이 무효화 레벨 stop_source 를 선언(None 폴백 = tier-ATR 22~44% 과대 제거)."""
    spec = next(s for s in STRATEGY_REGISTRY if s.strategy_id == strategy_id)
    assert spec.stop_source == expected


def test_p0_1_no_strategy_left_on_atr_fallback():
    assert all(s.stop_source is not None for s in STRATEGY_REGISTRY)


def _spec_by_id(strategy_id):
    return next(s for s in STRATEGY_REGISTRY if s.strategy_id == strategy_id)


@pytest.mark.parametrize("strategy_id", sorted(_EXPECTED_STOP_SOURCE))
def test_p0_1_stop_source_resolves_from_key_levels(strategy_id):
    """지정 stop_source 필드가 후보 key_levels 에서 값으로 resolve 되는지(7전략 각각·감사 요구 ③)."""
    spec = _spec_by_id(strategy_id)
    kl = KeyLevels(**{spec.stop_source: 50_000.0})
    assert resolve_stop_source_level(spec, kl) == 50_000.0
    # 필드 부재 → None(honest → tier-ATR 폴백)
    assert resolve_stop_source_level(spec, KeyLevels()) is None


# ═══════════════════════════════════ S-U2 진입 TF 스탑 정합(plan_stop_placement)
# STR-3(2026-09-15): "단타(eod_flatten) x daily-scale stop_source → intraday_swing_low 우선"
# override 는 그 게이트(``eod_flatten``)와 함께 삭제됐다 — 남은 셋업은 전부 일봉 지평이라
# stop_source 가 곧 구조 레벨이다. 해당 4 테스트도 그 분기와 함께 삭제.


def test_p0_4_breakout_stop_below_entry():
    """P0-5 ④ breakout stop < entry (= resistance - buffer). S04 트레이더 경로."""
    spec = resolve_strategy("SWING_BREAKOUT")
    assert spec.stop_source == "resistance"
    kl = KeyLevels(resistance=80_000.0, prior_high=88_000.0)
    plan = build_trade_plan("SWING_BREAKOUT", kl, None, 2_000.0, spec=spec, prefer_stop_source=True)
    assert plan.entry_anchor == 80_000.0
    assert plan.plan_stop is not None and plan.plan_stop < plan.entry_anchor
    # breakout 은 entry==resistance(stop_source) → floor==entry → min-floor(1.0*ATR) 적용
    # (safety-audit S2·2026-07-15: 실행기 risk_sizer 가 항상 >=1.0ATR 이므로 build_trade_plan 도 정합).
    # stop = entry - 1.0*ATR(2000) = 78000 (구 0.4ATR[79200] = 스캐너-실행 파리티 파괴 → 수정).
    assert plan.plan_stop == 78_000.0


# ═══════════════════════════════════════════════ P0-2 buffer SSOT 통일 + byte-identity
def test_p0_2_buffer_ssot_drift_guard():
    """trade_plan._K_STOP_ATR == risk_sizer.DEFAULT_STOP_BUFFER_ATR (프로세스/의존 경계로 리터럴
    복제하되 여기서 두 곳 동일을 기계 강제 — 하나만 바뀌면 실패).

    STR-3(2026-09-15 단타 폐기): 사이저의 min-floor style split(DAY 0.5ATR)과 ``trade_plan`` 의
    DAY 미러 상수는 둘 다 삭제됐다 — 지평이 SWING/ACCUMULATE 뿐이라 하한은 1.0ATR 단일이다."""
    assert _K_STOP_ATR == DEFAULT_STOP_BUFFER_ATR == 0.4
    assert _K_STOP_MIN_ATR == DEFAULT_STOP_MIN_ATR == 1.0
    assert SizingParams().structure_buffer_atr == DEFAULT_STOP_BUFFER_ATR
    assert SizingParams().stop_min_atr == DEFAULT_STOP_MIN_ATR


def test_p0_2_scenario_stop_equals_executed_structure_stop():
    """P0-5 ⑤ 같은 입력이면 시나리오 stop == 실행 structure stop(라운딩만 downstream 차이).

    S03s_pullback_swing(stop_source=support_zone_lo). 시나리오(trade_plan 트레이더 경로)와 실행
    (risk_sizer.size_long structure_stop)이 같은 buffer(STOP_BUFFER_ATR)로 같은 stop 을 낸다 —
    sizer 는 tick 라운딩 안 하고 trade_plan 은 round_down 하므로 sizer stop 을 동일 라운딩하면
    byte-identical."""
    from stockbot.markets.kr.kr_tick import round_to_kr_tick

    spec = resolve_strategy("SWING_PULLBACK_BUY")
    zone_lo, entry, atr = 79_000.0, 81_000.0, 2_000.0
    kl = KeyLevels(support=entry, support_zone_lo=zone_lo, support_zone_hi=entry,
                   support_zone_count=2)

    plan = build_trade_plan("SWING_PULLBACK_BUY", kl, None, atr, spec=spec, prefer_stop_source=True)

    sizer = RiskSizer(SizingParams(max_position_pct=1000.0))
    sizing = sizer.size_long(
        entry_price=entry, atr=atr, account_equity=10_000_000.0, tier="mega",
        structure_stop=resolve_stop_source_level(spec, kl),
    )
    assert sizing.stop_basis == "structure"
    # 같은 formula: support_zone_lo(79000) - 0.4*2000 = 78200 (min-floor 미발동).
    assert sizing.stop_loss == 78_200.0
    assert plan.plan_stop == float(round_to_kr_tick(sizing.stop_loss, "down"))
    assert plan.plan_stop == 78_200.0  # 이미 tick-정렬 → 동일 값


# ═══════════════════════════════════════════════════════════ P0-3 min-floor
def test_p0_3_min_floor_widens_too_tight_structure_stop():
    """구조 스톱이 진입가 초근접 → (entry-stop) < STOP_MIN_ATR*ATR → stop = entry - 1.0*ATR."""
    sizer = RiskSizer(SizingParams(max_position_pct=1000.0))
    # entry=10000·atr=300·structure_stop=9990 → buffer stop 9870(dist 130 < 300) → floor 9700.
    s = sizer.size_long(entry_price=10_000.0, atr=300.0, account_equity=10_000_000.0,
                        tier="mega", structure_stop=9_990.0)
    assert s.stop_loss == 9_700.0
    assert s.stop_basis == "structure+floor"
    assert (10_000.0 - s.stop_loss) == DEFAULT_STOP_MIN_ATR * 300.0


def test_p0_3_min_floor_not_applied_when_structure_deep_enough():
    """구조 스톱이 이미 min-floor 보다 깊으면 floor 미발동(structure basis 유지)."""
    sizer = RiskSizer(SizingParams(max_position_pct=1000.0))
    # structure_stop=9000 → buffer 8880(dist 1120 >> 300) → floor(entry-300=9700) 위 → 미발동.
    s = sizer.size_long(entry_price=10_000.0, atr=300.0, account_equity=10_000_000.0,
                        tier="mega", structure_stop=9_000.0)
    assert s.stop_loss == 8_880.0
    assert s.stop_basis == "structure"


def test_p0_3_min_floor_only_structure_path_not_tier():
    """tier-ATR 경로(structure_stop 미지정)는 floor 미적용(배수 1.0~2.5 라 불요)."""
    sizer = RiskSizer(SizingParams(max_position_pct=1000.0))
    s = sizer.size_long(entry_price=10_000.0, atr=300.0, account_equity=10_000_000.0, tier="mega")
    assert s.stop_basis == "atr_tier"  # 1.0*300 = 9700, floor 로직 미개입


# STR-3(2026-09-15): DAY(3%) vs SWING(8%) 상한 이원화는 ``RiskParams.max_stop_pct_day`` 와 함께
# 삭제됐다 — 상한은 SWING 단일이라 그 비교 테스트도 사라진다(위 swing cap 테스트가 유일 축).


def test_p0_4_shared_pure_function_branch_table():
    """shared 판정식(portfolio_gates.stop_width_breached) 직접 — order_loop·shadow 공통 소스.

    STR-3(2026-09-15): sleeve 분기(DAY 3% vs SWING 8%)가 삭제돼 상한은 호출부가 넘기는 단일 값이다.
    """
    # 초과: 10% > 8%
    assert stop_width_breached(10_000.0, 9_000.0, cap_frac=0.08)
    # 미초과: 5% < 8%
    assert not stop_width_breached(10_000.0, 9_500.0, cap_frac=0.08)
    # 판정 불가 no-op: entry<=0 · stop None · stop>=entry · stop<=0
    assert not stop_width_breached(0.0, 9_000.0, cap_frac=0.08)
    assert not stop_width_breached(10_000.0, None, cap_frac=0.08)
    assert not stop_width_breached(10_000.0, 10_500.0, cap_frac=0.08)
    assert not stop_width_breached(10_000.0, -5.0, cap_frac=0.08)


# ═══════════════════════════════════════════════ P0-4 env 검증 fail-loud


@pytest.mark.parametrize("bad", [-0.1, 0.0, float("nan"), float("inf")])
def test_p0_3_stop_min_atr_validation_fail_loud(bad):
    """STOP_MIN_ATR > 0 — 0/음수/비유한 = boot fail-loud."""
    with pytest.raises(ValueError, match="stop_min_atr"):
        SizingParams(stop_min_atr=bad)
