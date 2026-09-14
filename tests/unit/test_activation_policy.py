"""Baseline activation 정책 테스트 (SCAN-7).

핵심 불변식: ①universal(spread_ok)만 항상 — 시장추세(kospi_trend_ok)는 게이트 아님(소프트 가중치 분리) ②참여도 thesis archetype만
rvol_confirm ③mean-reversion(pullback/oversold→SWING_PULLBACK_BUY/gapdown→EVENT_GAP_FILL)은
rvol_confirm 미요구 ④모든 정책 조건은 candidate_schema 화이트리스트 ⑤기존 조건 순서보존 병합.
순수(외부의존 0).
"""
from __future__ import annotations

from stockbot.entry.activation.activation_policy import (
    DEFAULT_ACTIVATION_POLICY,
    baseline_conditions,
    merge_activation_conditions,
)
from stockbot.shared.contracts.candidate_schema import ACTIVATION_CONDITIONS


def test_all_policy_conditions_are_whitelisted():
    """정책이 emit하는 모든 조건은 ACTIVATION_CONDITIONS에 있어야(writer quarantine 방지)."""
    pol = DEFAULT_ACTIVATION_POLICY
    emitted = set(pol.universal)
    for conds in pol.by_candidate_type.values():
        emitted.update(conds)
    for conds in pol.by_playbook.values():
        emitted.update(conds)
    unknown = emitted - ACTIVATION_CONDITIONS
    assert not unknown, f"정책에 화이트리스트 밖 조건: {unknown}"


def test_universal_is_spread_ok_only_regime_not_a_gate():
    # 2026-06-13: 시장추세(kospi_trend_ok)는 universal hard 게이트에서 제거 — 미시구조
    # GARBAGE 필터(spread_ok)만 universal. 레짐은 trader-side 소프트 가중치+코호트로 분리.
    conds = baseline_conditions([], [])
    assert "spread_ok" in conds                  # 미시구조 GARBAGE 필터(유일 universal)
    assert "kospi_trend_ok" not in conds         # 시장 추세는 게이트 아님(전역 차단 제거)


def test_momentum_type_requires_rvol_confirm():
    # 패턴 미검출이어도 INTRADAY_MOMENTUM type이면 rvol_confirm 요구(갭 해소).
    conds = baseline_conditions(["INTRADAY_MOMENTUM"], [])
    assert "rvol_confirm" in conds
    assert "spread_ok" in conds
    assert "kospi_trend_ok" not in conds         # 레짐은 게이트 아님


def test_swing_breakout_requires_rvol_and_level():
    conds = baseline_conditions(["SWING_BREAKOUT"], ["SWING_BREAKOUT"])
    assert "rvol_confirm" in conds
    assert "level_respect" in conds


def test_mean_reversion_does_not_require_rvol_confirm():
    # 평균회귀 archetype은 거래량 surge가 thesis 아님 → rvol_confirm 미요구(좋은 후보 보존).
    pullback = baseline_conditions(["SWING_PULLBACK"], ["SWING_PULLBACK_BUY"])
    assert "rvol_confirm" not in pullback
    assert "level_respect" in pullback
    # gapdown reclaim(EVENT_GAP_FILL)도 baseline은 rvol_confirm 미요구.
    gapfill = baseline_conditions(["GAP_FOLLOW"], ["EVENT_GAP_FILL"])
    assert "rvol_confirm" not in gapfill


def test_unknown_archetype_gets_universal_only():
    conds = baseline_conditions(["__nonexistent__"], ["__nope__"])
    assert set(conds) == {"spread_ok"}   # universal = spread_ok only (regime는 게이트 아님)


def test_merge_preserves_existing_order_and_dedups():
    # 디텍터가 emit한 producer-specific 조건이 앞, baseline이 뒤, 중복 제거.
    merged = merge_activation_conditions(
        ["rvol_confirm", "level_respect"],   # 디텍터 emit(예: VCP)
        ["SWING_BREAKOUT"],
        ["SWING_BREAKOUT"],
    )
    assert merged[0] == "rvol_confirm"
    assert merged[1] == "level_respect"
    assert merged.count("rvol_confirm") == 1   # dedup
    assert "spread_ok" in merged
    assert "kospi_trend_ok" not in merged   # 레짐은 게이트 아님(전역 차단 제거)


def test_signal_gating_disabled_by_default_backcompat():
    # available_levels=None(기본) → 게이팅 비활성 = 기존 동작. orb_hold/catalyst_confirm 포함.
    orb = baseline_conditions(["INTRADAY_ORB"], ["INTRADAY_ORB"])
    assert "orb_hold" in orb
    ev = baseline_conditions(["EVENT_DRIVEN"], [])
    assert "catalyst_confirm" in ev


def test_orb_hold_dropped_when_orb_high_absent():
    # 진단(2026-06-29): premarket 후보는 orb_high 부재 → orb_hold 영구 NA hard-block.
    # 신호가용성 게이팅: orb_high 없으면 orb_hold를 required에서 제외(영구 차단 방지).
    conds = baseline_conditions(
        ["INTRADAY_ORB"], ["INTRADAY_ORB"], available_levels=frozenset({"support", "resistance"})
    )
    assert "orb_hold" not in conds
    assert "rvol_confirm" in conds   # 라이브 신호 트리거는 유지(진입 시점 평가)
    assert "spread_ok" in conds      # 안전 게이트는 무관·항상 유지


def test_orb_hold_kept_when_orb_high_present():
    # 장중 ORB 형성 후보(orb_high 있음) → orb_hold 정상 required(게이트 작동).
    conds = baseline_conditions(
        ["INTRADAY_ORB"], ["INTRADAY_ORB"], available_levels=frozenset({"orb_high", "resistance"})
    )
    assert "orb_hold" in conds


def test_catalyst_confirm_dropped_when_signal_absent():
    # catalyst_age_sec 인프라 부재(dead gate) → 게이팅 시 제외. EVENT 후보가 영구 차단되지 않음.
    conds = baseline_conditions(
        ["EVENT_DRIVEN"], ["EVENT_CONTINUATION"], available_levels=frozenset({"support", "resistance"})
    )
    assert "catalyst_confirm" not in conds
    assert "rvol_confirm" in conds   # EVENT_CONTINUATION 의 다른 트리거는 유지


def test_merge_gates_existing_signal_dependent_conditions():
    # existing(디텍터 emit)에 orb_hold 가 있어도 orb_high 없으면 제외(일관 게이팅).
    merged = merge_activation_conditions(
        ["orb_hold", "level_respect"],
        ["SWING_BREAKOUT"],
        ["SWING_BREAKOUT"],
        available_levels=frozenset({"support", "resistance"}),
    )
    assert "orb_hold" not in merged
    assert "level_respect" in merged   # 신호-비의존 조건은 유지


def test_producer_specific_rvol_confirm_preserved():
    # SWING_TREND_FOLLOW baseline엔 rvol_confirm 없음(일반 추세추종 보존). volume_money_surge 같은
    # producer가 직접 emit한 rvol_confirm은 merge의 existing으로 들어와 보존됨(pocket_pivot은
    # 2026-06-11 vote-only 전환 후 더는 activation을 emit하지 않음 — adapters.py 참조).
    baseline = baseline_conditions(["SWING_TREND"], ["SWING_TREND_FOLLOW"])
    assert "rvol_confirm" not in baseline
    merged = merge_activation_conditions(["rvol_confirm"], ["SWING_TREND"], ["SWING_TREND_FOLLOW"])
    assert "rvol_confirm" in merged   # producer-specific 보존
