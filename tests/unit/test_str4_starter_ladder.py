"""STR-4 — 스타터(ENTER_SMALL) + 계획 사다리 1R 불변식 회귀.

커버:
  ① 스타터 라벨: 사이저가 ``capped_by=STARTER_CAPPED_BY`` 를 찍은 IMMEDIATE 진입은 ``ENTER_SMALL``
     (전량 진입 ``ENTER_NOW`` 와 원장에서 구분된다). 수량·가격·리스크는 라벨과 무관하게 불변.
  ② 스타터가 아닌 경로(전량 IMMEDIATE·PULLBACK_LIMIT·WATCH/QUEUE/REJECT/BLOCK)는 라벨 무변경.
  ③④ 스타터 + 사다리 1R 불변식·anti-martingale 은 Rust 정본 ``stock_strategy::swing_ladder`` 가
     소유한다(``rust/stock-strategy/tests/golden_swing_ladder.rs`` — 손계산 1R·구조 없음 거부·
     leg 가 stop 이하면 거부). Python 원본 ``entry/loose_entry.py`` 는 STR-25 정리에서 삭제됐다.
  ⑤ ``SizingResult`` 의 ``replace`` 조립이 ``STARTER_CAPPED_BY`` 각인을 보존한다.
"""
from __future__ import annotations

from dataclasses import replace

import pytest

from stockbot.entry.activation.models import ActivationResult, ActivationState
from stockbot.entry.conviction import ConvictionGrade
from stockbot.entry.entry_decider import STARTER_CAPPED_BY, EntryDecider, TriggerIntent
from stockbot.risk.models import RiskResult
from stockbot.shared.contracts.entry_decision_schema import EntryAction
from stockbot.shared.quant.risk_sizer import SizingResult


def _activated() -> ActivationResult:
    return ActivationResult(
        state=ActivationState.ACTIVATED, outcomes={}, unmet=(), rvol_band="CONFIRMED",
    )


def _sizing(*, capped_by: str | None) -> SizingResult:
    """1R 예산이 20주를 샀고(per-share risk 500) 그 중 스타터로 7주만 남긴 형상."""
    return SizingResult(
        qty=7,
        stop_loss=9_500.0,
        atr_mult_used=1.2,
        per_share_risk=500.0,
        risk_amount_krw=3_500.0,
        notional_krw=70_000.0,
        capped_by=capped_by,
        reason=None,
        stop_basis="structure",
    )


def _decide(trigger: TriggerIntent, *, capped_by: str | None, limit_price=None):
    return EntryDecider().decide(
        run_id="run", trading_date="2026-09-15", symbol="005930",
        activation=_activated(), trigger=trigger,
        risk=RiskResult.passed((), rr_checked=False),
        sizing=_sizing(capped_by=capped_by),
        entry_price=10_000.0, limit_price=limit_price,
        conviction=ConvictionGrade(grade="A", score=3, risk_multiplier=1.5, inputs={}),
        strategy_id="S04_swing_breakout",
    )


# ── ① 스타터 라벨 ───────────────────────────────────────────────────────────────
def test_starter_marked_sizing_yields_enter_small():
    d = _decide(TriggerIntent.IMMEDIATE, capped_by=STARTER_CAPPED_BY)
    assert d.action is EntryAction.ENTER_SMALL
    assert d.is_entering is True
    assert d.reason == "starter_tranche:A"
    # 라벨만 바뀐다 — 수량·스톱·리스크는 사이저 값 그대로.
    assert (d.qty, d.stop_loss, d.per_share_risk) == (7, 9_500.0, 500.0)
    assert d.risk_amount_krw == pytest.approx(3_500.0)


def test_full_size_immediate_stays_enter_now():
    d = _decide(TriggerIntent.IMMEDIATE, capped_by=None)
    assert d.action is EntryAction.ENTER_NOW
    assert d.reason == "graded_size:A"


def test_other_cap_reasons_are_not_starters():
    """명목·참여율 상한으로 줄어든 수량은 스타터가 아니다(축이 섞이면 원장이 거짓이 된다)."""
    for cap in ("max_position", "participation", "max_position+participation",
                "favorable_fill_rescale"):
        assert _decide(TriggerIntent.IMMEDIATE, capped_by=cap).action is EntryAction.ENTER_NOW


def test_pullback_limit_is_never_a_starter():
    """스타터는 '자리 도달 전 즉시'다 — 지정가 대기 체결은 본 진입 경로다."""
    d = _decide(TriggerIntent.PULLBACK_LIMIT, capped_by=STARTER_CAPPED_BY, limit_price=9_900.0)
    assert d.action is EntryAction.ENTER_LIMIT_PULLBACK


@pytest.mark.parametrize("trigger", [TriggerIntent.WATCH, TriggerIntent.QUEUE])
def test_waiting_intents_unaffected_by_starter_mark(trigger):
    d = _decide(trigger, capped_by=STARTER_CAPPED_BY, limit_price=9_900.0)
    assert d.action in (EntryAction.WATCH_TRIGGER, EntryAction.QUEUE_PULLBACK)
    assert d.qty == 0


def test_sizing_result_carries_capped_by_through_replace():
    """생산자가 쓰는 조립 방식(``replace(sizing, capped_by=...)``)이 실제로 각인을 보존한다."""
    marked = replace(_sizing(capped_by=None), capped_by=STARTER_CAPPED_BY)
    assert marked.capped_by == STARTER_CAPPED_BY
