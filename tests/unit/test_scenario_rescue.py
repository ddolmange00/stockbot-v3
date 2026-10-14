"""W7-1b: 장중 stop 재산출 rescue — 순수 함수.

계약:
- fixable gap(no_stop_level·stale_breakout·no_support_zone)만 rescue · deny 사유(rr_below_floor·
  evidence_conflict)는 절대 rescue 안 됨.
- 재산출 stop == build_trade_plan 직접 호출 stop(SSOT parity·이원화 0).
"""
from __future__ import annotations

from dataclasses import replace

import pytest

from stockbot.scenario.scenario_rescue import rescue_scenarioless_candidate
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)

# S03s_pullback_swing: 진입 앵커=paired.support(=100)·stop_source=support_zone_lo
# → flat support/zone 부재면 no_stop_level. STR-3(2026-09-15): 그 gap 을 fresh
# ``intraday_swing_low`` 로 되살리던 레버(S-U2 override)는 **단타 전용**이었고 단타 폐기와 함께
# 삭제됐다 — 스윙 셋업은 선언 구조가 없으면 좌표를 날조하지 않는다(honest-skip 유지). 그래서
# 아래 no_stop_level 픽스처는 paired 에 선언 존을 갖추고, rescue 는 fresh **가격**으로 성립한다.
_PULLBACK_PB = "SWING_PULLBACK_BUY"
# S04_swing_breakout: 진입 앵커=resistance(=100)·breakout → 눌린 price=유효/달아난 price=stale_breakout.
_BREAKOUT_PB = "SWING_BREAKOUT"


def _no_stop_cand(symbol="A", *, invalidation=(), gap_reason="no_support_zone"):
    """scenario-less 후보: paired 선언 존으로 entry/stop 이 나오나 스캔 시점엔 좌표 미산출."""
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=80.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=(_PULLBACK_PB,),
        key_levels=KeyLevels(),  # flat: 레벨 부재
        playbook_levels={_PULLBACK_PB: KeyLevels(   # paired: entry 앵커 + 선언 구조 스톱
            support=100.0, support_zone_hi=100.0, support_zone_lo=96.0, support_zone_count=2,
        )},
        activation_required=(), risk_flags=(), engine_votes=(),
        style="SWING", atr_at_scan=5.0,
        scenario_entry=100.0, scenario_stop=None, scenario_target=None,
        scenario_gap_reason=gap_reason,
        scan_strategy="SCREENER_X", entry_strategy="PULLBACK_WAIT",
        invalidation=tuple(invalidation),
    )


def _stale_breakout_cand(symbol="B"):
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=80.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=(_BREAKOUT_PB,),
        key_levels=KeyLevels(resistance=100.0, support=90.0),
        activation_required=(), risk_flags=(), engine_votes=(),
        style="SWING", atr_at_scan=5.0,
        scenario_entry=None, scenario_stop=None, scenario_target=None,
        scenario_gap_reason="stale_breakout",
        scan_strategy="SCREENER_Y", entry_strategy="BREAKOUT_WAIT",
    )


# ── ① fixable gap + fresh price → 좌표 재산출·entry 불변 ──────────────
def test_scenarioless_candidate_rescued_with_fresh_price():
    cand = _no_stop_cand()
    fixed = rescue_scenarioless_candidate(
        cand, intraday_swing_low=94.0, last_confirmed_price=101.0,
    )
    assert fixed is not None
    assert fixed.scenario_stop is not None and fixed.scenario_stop > 0.0
    assert fixed.scenario_entry == 100.0  # entry 불변(재산출 전후 동일 앵커)
    assert fixed.scenario_stop < fixed.scenario_entry


# ── ② fresh 가격 부재 → None(fresh 관측 없이 되살리지 않는다) ─────────────────────
def test_rescue_without_fresh_price_returns_none():
    cand = _no_stop_cand()
    assert rescue_scenarioless_candidate(
        cand, intraday_swing_low=94.0, last_confirmed_price=None,
    ) is None


# ── ③ stale_breakout: 눌린 price → 유효 / 여전히 달아난 price → None ─────────────────
def test_stale_breakout_pulled_back_price_rescued():
    cand = _stale_breakout_cand()
    fixed = rescue_scenarioless_candidate(
        cand, intraday_swing_low=None, last_confirmed_price=101.0,  # 진입 레벨 근처로 눌림
    )
    assert fixed is not None
    assert fixed.scenario_entry == 100.0
    assert fixed.scenario_stop is not None and 0.0 < fixed.scenario_stop < 100.0


def test_stale_breakout_still_stale_returns_none():
    cand = _stale_breakout_cand()
    assert rescue_scenarioless_candidate(
        cand, intraday_swing_low=None, last_confirmed_price=130.0,  # 여전히 한참 위 = stale
    ) is None


# ── ③b price 부재 = None(stale 판정 skip fail-open loophole 차단) ────────────────────
def test_missing_confirmed_price_returns_none():
    cand = _stale_breakout_cand()
    assert rescue_scenarioless_candidate(
        cand, intraday_swing_low=94.0, last_confirmed_price=None,
    ) is None


# ── ④ deny 사유(rr_below_floor·evidence_conflict)는 절대 rescue 안 됨 ─────────────────
@pytest.mark.parametrize("gap", ["rr_below_floor", "evidence_conflict", "no_primary_playbook"])
def test_deny_reasons_not_rescued(gap):
    cand = _no_stop_cand(gap_reason=gap)
    assert rescue_scenarioless_candidate(
        cand, intraday_swing_low=94.0, last_confirmed_price=101.0,
    ) is None


# ── ⑦ SSOT parity: 재산출 stop == build_trade_plan 직접 호출 stop(이원화 0) ──────────
def test_rescue_stop_equals_build_trade_plan_direct():
    from stockbot.scenario.trade_plan import build_trade_plan

    cand = _no_stop_cand()
    fixed = rescue_scenarioless_candidate(
        cand, intraday_swing_low=94.0, last_confirmed_price=101.0,
    )
    plan = build_trade_plan(
        _PULLBACK_PB,
        replace(cand.key_levels, intraday_swing_low=94.0),
        cand.playbook_levels.get(_PULLBACK_PB),
        cand.atr_at_scan,
        price=101.0,
        scan_strategy=cand.scan_strategy,
        preserve_entry_anchor=True,
    )
    assert fixed is not None and plan.plan_stop is not None
    assert fixed.scenario_stop == plan.plan_stop
    assert fixed.scenario_entry == plan.entry_anchor


# ── ⑧ invalidation 승계 보존 ──────────────────────────────────────────────────────
def test_invalidation_preserved():
    cand = _no_stop_cand(invalidation=("support_break_intraday",))
    fixed = rescue_scenarioless_candidate(
        cand, intraday_swing_low=94.0, last_confirmed_price=101.0,
    )
    assert fixed is not None
    assert fixed.invalidation == ("support_break_intraday",)


def test_entry_unreachable_never_rescued():
    """SH-3.1a: 도달성 게이트가 폐기한 좌표를 rescue 가 재날조하면 게이트 무효화 — allowlist 밖 고정."""
    from stockbot.scenario.scenario_rescue import RESCUE_FIXABLE_GAP_REASONS

    assert "entry_unreachable" not in RESCUE_FIXABLE_GAP_REASONS
