"""Baseline activation 정책 테스트 (SCAN-7).

핵심 불변식: ①universal = spread_ok만(kospi_trend_ok 제거 — 2026-06-12 하락장 VALUE_PULLBACK 해소)
②SWING_TREND만 kospi_trend_ok 요구 ③참여도 thesis archetype만 rvol_confirm ④mean-reversion
(pullback/oversold→SWING_PULLBACK_BUY/gapdown→EVENT_GAP_FILL)은 rvol_confirm 미요구
⑤모든 정책 조건은 candidate_schema 화이트리스트 ⑥기존 조건 순서보존 병합.
순수(외부의존 0).
"""
from __future__ import annotations

from common.contracts.candidate_schema import ACTIVATION_CONDITIONS
from v3_discord.scanner.activation_policy import (
    DEFAULT_ACTIVATION_POLICY,
    baseline_conditions,
    merge_activation_conditions,
)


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


def test_universal_is_spread_ok_only():
    """universal = spread_ok만. kospi_trend_ok는 SWING_TREND 타입에만."""
    conds = baseline_conditions([], [])
    assert "spread_ok" in conds
    assert "kospi_trend_ok" not in conds  # 하락장 VALUE_PULLBACK 허용 — 타입별 위임


def test_swing_trend_requires_kospi_regime():
    """SWING_TREND는 KOSPI 대세가 thesis → kospi_trend_ok 요구."""
    conds = baseline_conditions(["SWING_TREND"], [])
    assert "kospi_trend_ok" in conds


def test_swing_pullback_no_kospi_gate():
    """SWING_PULLBACK(지지선 매수)은 하락장에서도 유효 → kospi_trend_ok 미요구."""
    conds = baseline_conditions(["SWING_PULLBACK"], ["SWING_PULLBACK_BUY"])
    assert "kospi_trend_ok" not in conds
    assert "level_respect" in conds


def test_momentum_type_requires_rvol_confirm():
    # 패턴 미검출이어도 INTRADAY_MOMENTUM type이면 rvol_confirm 요구(갭 해소).
    conds = baseline_conditions(["INTRADAY_MOMENTUM"], [])
    assert "rvol_confirm" in conds
    assert "spread_ok" in conds
    assert "kospi_trend_ok" not in conds  # 분봉 확인으로 자립


def test_swing_breakout_requires_rvol_and_level():
    conds = baseline_conditions(["SWING_BREAKOUT"], ["SWING_BREAKOUT"])
    assert "rvol_confirm" in conds
    assert "level_respect" in conds
    assert "kospi_trend_ok" not in conds  # 개별 레벨 돌파로 자립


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
    assert set(conds) == {"spread_ok"}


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
    assert "kospi_trend_ok" not in merged  # SWING_BREAKOUT은 개별 레벨로 자립


def test_producer_specific_rvol_confirm_preserved():
    # SWING_TREND_FOLLOW baseline엔 rvol_confirm 없음(일반 추세추종 보존). volume_money_surge 같은
    # producer가 직접 emit한 rvol_confirm은 merge의 existing으로 들어와 보존됨(pocket_pivot은
    # 2026-06-11 vote-only 전환 후 더는 activation을 emit하지 않음 — adapters.py 참조).
    baseline = baseline_conditions(["SWING_TREND"], ["SWING_TREND_FOLLOW"])
    assert "rvol_confirm" not in baseline
    assert "kospi_trend_ok" in baseline  # SWING_TREND는 KOSPI regime 요구
    merged = merge_activation_conditions(["rvol_confirm"], ["SWING_TREND"], ["SWING_TREND_FOLLOW"])
    assert "rvol_confirm" in merged   # producer-specific 보존
