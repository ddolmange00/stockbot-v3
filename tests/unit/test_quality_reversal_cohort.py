"""Tests for VALUE_PULLBACK 3-tier measurement cohort (quality_reversal_cohort.py, S7a).

우량(FUND_QUALITY_STRONG ∧ disclosure 평가됨 ∧ ¬BLOCK) x 반전(REVERSAL_CANDLE_CONFIRMED) 3층:
VALUE_PULLBACK_COHORT / QUALITY_DIP_ONLY / REVERSAL_ONLY. 미평가(disclosure 미배선·fundamentals
미평가)는 어느 cohort에도 안 샘(deep-review 2026-06-11 MAJOR — 측정 무결성).
"""
from __future__ import annotations

from stockbot.strategies.ranking.quality_reversal_cohort import (
    TAG_QUALITY_DIP_ONLY,
    TAG_REVERSAL_ONLY,
    TAG_VALUE_PULLBACK_COHORT,
    compute_quality_reversal_cohort,
)
from stockbot.strategies.signals.enrich import (
    TAG_DISCLOSURE_BLOCK_RISK,
    TAG_DISCLOSURE_CLEAR,
    TAG_DISCLOSURE_WARN_RISK,
    TAG_FUND_QUALITY_STRONG,
    TAG_FUND_QUALITY_WEAK,
)
from stockbot.strategies.signals.specialists.reversal_confirmation import (
    TAG_NO_REVERSAL,
    TAG_REVERSAL_CONFIRMED,
)

_Q = TAG_FUND_QUALITY_STRONG
_CLEAR = TAG_DISCLOSURE_CLEAR
_REV = TAG_REVERSAL_CONFIRMED


def test_quality_clear_and_reversal_is_value_pullback_cohort():
    out = compute_quality_reversal_cohort([_Q, _CLEAR, _REV])
    assert out == [TAG_VALUE_PULLBACK_COHORT]


def test_quality_clear_and_no_reversal_is_quality_dip_only():
    out = compute_quality_reversal_cohort([_Q, _CLEAR, TAG_NO_REVERSAL])
    assert out == [TAG_QUALITY_DIP_ONLY]


def test_warn_disclosure_still_quality():
    # WARN(감자/유증)은 차단(block)이 아니므로 우량 유지(설계 §4.1: block만 disqualify)
    out = compute_quality_reversal_cohort([_Q, TAG_DISCLOSURE_WARN_RISK, _REV])
    assert out == [TAG_VALUE_PULLBACK_COHORT]


def test_weak_with_reversal_is_reversal_only():
    out = compute_quality_reversal_cohort([TAG_FUND_QUALITY_WEAK, _CLEAR, _REV])
    assert out == [TAG_REVERSAL_ONLY]


def test_block_disclosure_disqualifies_quality():
    # 차단공시 → 우량 박탈. STRONG이지만 block → quality 아님. WEAK 아니라 REVERSAL_ONLY도 아님 → 빈.
    out = compute_quality_reversal_cohort([_Q, TAG_DISCLOSURE_BLOCK_RISK, _REV])
    assert out == []


def test_disclosure_unwired_holds_quality_verdict():
    # ★MAJOR fix: disclosure 미배선(CLEAR/WARN/BLOCK 셋 다 없음)이면 'block 부재'가 vacuously true여도
    # 우량 판정 보류 — 차단공시 종목이 우량 cohort로 새는 누수 차단.
    out = compute_quality_reversal_cohort([_Q, _REV])  # disclosure 평가 안 됨
    assert out == []


def test_fundamentals_unmeasured_not_in_reversal_only():
    # fundamentals 미평가(STRONG/WEAK 둘 다 없음)는 control(REVERSAL_ONLY)에도 안 샘
    out = compute_quality_reversal_cohort([_CLEAR, _REV])  # 우량 평가 안 됨
    assert out == []


def test_no_reversal_signal_no_cohort():
    # S4 NOT_EVALUATED(반전 신호 자체 없음) → 분류 불가
    assert compute_quality_reversal_cohort([_Q, _CLEAR]) == []
    assert compute_quality_reversal_cohort([]) == []


def test_at_most_one_cohort_and_precedence():
    # 상호배타 — 최대 1개. STRONG+CLEAR+REV는 VALUE_PULLBACK_COHORT(quality 우선, WEAK 부재)
    out = compute_quality_reversal_cohort([_Q, _CLEAR, _REV, TAG_NO_REVERSAL, "FOO"])
    assert out == [TAG_VALUE_PULLBACK_COHORT]


def test_vote_constants_match_sources():
    assert TAG_FUND_QUALITY_STRONG == "FUND_QUALITY_STRONG"
    assert TAG_FUND_QUALITY_WEAK == "FUND_QUALITY_WEAK"
    assert TAG_DISCLOSURE_BLOCK_RISK == "DISCLOSURE_BLOCK_RISK"
    assert TAG_DISCLOSURE_CLEAR == "DISCLOSURE_CLEAR"
    assert TAG_REVERSAL_CONFIRMED == "REVERSAL_CANDLE_CONFIRMED"
    assert TAG_NO_REVERSAL == "NO_REVERSAL_CANDLE"
